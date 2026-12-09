# paas

Plataforma de despliegue (PaaS) **multi-tenant y simple** sobre Kubernetes, escrita en **Rust** con interfaz en **SvelteKit**.

> Describe tu app (imagen, puerto, réplicas) y la plataforma se encarga del resto: red, dominio, reinicios y estado.

> **Estado:** Fase 1. Login, organizaciones, proyectos, roles e interfaz web con estado y logs en vivo.

## Cómo funciona

```
 Navegador (SvelteKit SPA)
        │  REST + SSE (cookie de sesión)
        ▼
 paas-api (axum) ──── Postgres (usuarios, organizaciones, miembros, proyectos)
        │
        │  crea Namespaces y Apps (kube-rs)
        ▼
 App (CRD paas.dev/v1alpha1)  ◄── watch ──  paas-operator (kube-rs)
                                                  │  server-side apply
                                   ┌──────────────┼──────────────┐
                                   ▼              ▼              ▼
                              Deployment       Service        Ingress ──► http://<app>-<org>-<proyecto>.localhost:8080
```

- **Organización**: la unidad de multi-tenancy (una empresa, un equipo, un curso…).
- **Proyecto**: un **namespace** de Kubernetes aislado (`<org>-<proyecto>`), con Pod Security `baseline`.
- **Database**: Postgres administrado. El operator crea un StatefulSet con **volumen persistente**, un Service en el 5432 y un Secret con contraseña aleatoria. Una App se conecta con `spec.database` y recibe `DATABASE_URL`, `PGHOST`, `PGPORT`, `PGUSER`, `PGPASSWORD` y `PGDATABASE`.
- **Rutas**: una App puede enviar parte de su dominio a otra (`/api` → `server`), opcionalmente quitando el prefijo (Middleware de Traefik). Así el frontend llama a `/api` sin fijar la URL del backend.
- **App**: recurso propio de Kubernetes. El operator crea y mantiene su Deployment, Service e Ingress; si alguien los edita a mano, los repara. También **diagnostica** sus réplicas ([`diagnose.rs`](server/operator/src/diagnose.rs)) y publica el problema en `status.issue`.

### Roles (por organización)

| Rol | Puede |
|---|---|
| **Lector** (`viewer`) | Ver proyectos, apps y logs |
| **Desarrollador** (`developer`) | + crear, modificar, escalar y borrar apps |
| **Administrador** (`admin`) | + crear y borrar proyectos, gestionar miembros |
| **Propietario** (`owner`) | + nombrar otros propietarios |

Los **administradores de la plataforma** (`isAdmin`) actúan como propietarios en todas las organizaciones y gestionan usuarios.

## Requisitos

Rust ≥ 1.95 (vía rustup), Node 22 + pnpm, Docker, [kind](https://kind.sigs.k8s.io/), kubectl y helm.

## Inicio rápido

```bash
make setup      # cluster kind + Traefik, CRD, Postgres y compila la UI (una sola vez)
make operator   # terminal 1
make api        # terminal 2 → abre http://127.0.0.1:8090
```

La primera vez, la UI pide crear la **cuenta de administrador**.

Para trabajar en la UI con recarga en caliente: `make client-dev` (en http://localhost:5173, que reenvía `/api` a `make api`).

Ejecuta `make` para ver todos los comandos. Antes de subir cambios: `make lint test audit`.

## Seguridad en desarrollo

Este proyecto **nunca usa tu `~/.kube/config` por accidente**:

1. `make cluster` guarda las credenciales del cluster local en `.kube/paas.yaml`, que está ignorado por git.
2. `.cargo/config.toml` (en la raíz, para que aplique tanto desde la raíz como desde `server/`) fuerza `KUBECONFIG=.kube/paas.yaml` en todo `cargo run` y `cargo test`.
3. **Protección en el código** ([`paas_core::cluster`](server/core/src/cluster.rs)): fuera de un pod, el operator y la API **se niegan a conectarse a un cluster que no sea local** (127.0.0.1 / localhost), aunque se ejecuten los binarios directamente. Para un cluster remoto hay que pedirlo explícitamente con `PAAS_ALLOW_REMOTE_CLUSTER=true`.

## Seguridad

**Protegido hoy:**

- **Aislamiento de red entre proyectos**: el operator crea en cada namespace la NetworkPolicy `paas-isolation`. Las apps solo reciben tráfico de su propio proyecto y del controlador de ingress (la URL pública). Una app de otra organización no puede llamar a tus servicios internos ni a tu base de datos.
- **Dominios únicos**: el dominio lo genera siempre la plataforma (un usuario no puede elegirlo), y la API rechaza nombres que coincidirían con el de otro proyecto (p. ej. `web-acme` + `shop` vs. `web` + `acme-shop`).
- **Permisos por rol** verificados en `services/`, nunca solo en la UI. Quien no es miembro de una organización recibe 404, así no puede saber si existe.
- **Variables secretas**: su valor se guarda en un `Secret` de Kubernetes (`<app>-env`), no en el recurso `App`, y **nunca vuelve al navegador**: se puede reemplazar, no leer. Las credenciales de las bases también viven en Secrets y no se escriben en ningún Deployment.
- **Variables de entorno ocultas para lectores**: el rol `viewer` ve los nombres, pero no los valores, tampoco en el stream en vivo.
- **Sesiones**: cookie `HttpOnly` y `SameSite=Lax`, sin `Domain` (las apps en subdominios no la reciben). Solo se guarda el SHA-256 del token. Las contraseñas usan argon2id. El login tarda lo mismo exista o no el correo, así no se puede averiguar qué cuentas existen.
- **Pod Security `baseline`** en cada namespace (sin contenedores privilegiados ni acceso al host).
- **SQL siempre parametrizado** y nombres validados antes de llegar a Kubernetes.
- **Dependencias auditadas**: `make audit` (RustSec + npm). Las excepciones están justificadas en [`server/.cargo/audit.toml`](server/.cargo/audit.toml).

**Pendiente antes de producción:**

- Límite de intentos de login (rate limiting) para frenar ataques de fuerza bruta.
- La configuración inicial (`/auth/setup`) la puede hacer quien llegue primero a una instalación nueva: hay que completarla apenas se instale (o protegerla con un token).
- Cuotas de CPU y memoria por proyecto (`ResourceQuota`/`LimitRange`): hoy una app podría consumir los recursos del nodo.
- Servir el panel en un dominio distinto al de las apps (p. ej. `panel.ejemplo.com` vs `*.apps-ejemplo.com`), con HTTPS y `PAAS_SECURE_COOKIES=true`.
- Cifrado de Secrets en reposo en etcd (configuración del cluster, no de paas).

## API

Todas las rutas van bajo `/api/v1`. Los errores siguen el formato `{ "error": "<código>", "message": "...", "field"?: "..." }`.

| Método y ruta | Descripción |
|---|---|
| `GET /auth/status` | Sesión actual y si falta la configuración inicial |
| `POST /auth/setup` · `/auth/login` · `/auth/logout` | Primer admin, login y logout |
| `GET`/`POST /users` | Usuarios (solo admin de plataforma) |
| `GET`/`POST /orgs` · `GET /orgs/{org}` | Organizaciones |
| `GET`/`PUT /orgs/{org}/members` · `DELETE …/members/{userId}` | Miembros y roles |
| `GET`/`POST /orgs/{org}/projects` · `GET`/`DELETE …/projects/{p}` | Proyectos (namespaces) |
| `GET`/`POST …/projects/{p}/apps` · `GET`/`PATCH`/`DELETE …/apps/{app}` | Apps |
| `GET …/projects/{p}/events` | **SSE**: estado en vivo de las apps y bases de datos |
| `GET …/apps/{app}/logs` | **SSE**: logs en vivo de todas las réplicas; se suman solas las réplicas nuevas y muestra el último intento de un contenedor caído |
| `POST …/apps/{app}/restart` | Reinicia las réplicas una a una |
| `GET`/`POST …/projects/{p}/databases` · `DELETE …/databases/{db}` | Bases de datos (no se puede borrar una con apps conectadas) |
| `GET …/databases/{db}/credentials` | Credenciales (rol `developer` o superior) |

## Configuración

| Variable | Por defecto | Uso |
|---|---|---|
| `DATABASE_URL` | `postgres://paas:paas@127.0.0.1:5433/paas` | Postgres de la API |
| `PAAS_API_ADDR` | `127.0.0.1:8090` | Dirección de la API |
| `PAAS_WEB_DIR` | `client/build` | UI compilada a servir (relativa a donde se ejecuta) |
| `PAAS_SECURE_COOKIES` | `false` | `true` detrás de HTTPS |
| `PAAS_SESSION_HOURS` | `168` | Duración de la sesión |
| `PAAS_BASE_DOMAIN` | `localhost` | Dominio base de las URLs generadas (operator) |
| `PAAS_INGRESS_CLASS` | *(por defecto)* | IngressClass (operator) |
| `PAAS_URL_SCHEME` / `PAAS_PUBLIC_PORT` | `http` / `8080` en dev | URL mostrada en el status (operator) |
| `PAAS_INGRESS_CONTROLLER` | `traefik` | Con `traefik`, las rutas pueden quitar el prefijo; con otro controlador se publican sin quitarlo (operator) |
| `PAAS_INGRESS_NAMESPACE` | `traefik` | Namespace del controlador de ingress, el único autorizado a entrar a los proyectos (operator) |
| `PAAS_ALLOW_REMOTE_CLUSTER` | `false` | Permite conectarse a un cluster no local |

## Estructura

```
paas/
├── server/                     Rust (workspace Cargo)
│   ├── core/                   paas-core: CRD App, etiquetas, conexión segura al cluster
│   ├── operator/               paas-operator: controlador de Kubernetes
│   │   └── src/                controller · resources (App) · database · diagnose · status
│   └── api/                    paas-api: API HTTP + sirve el client
│       ├── migrations/         esquema de Postgres (sqlx)
│       └── src/
│           ├── main.rs         arranque
│           ├── routes.rs       mapa de URLs
│           ├── http/           handlers: petición → servicio → respuesta (+ SSE)
│           ├── services/       casos de uso: reglas de negocio y permisos
│           ├── repositories/   SQL (Postgres)
│           ├── cluster/        Kubernetes (namespaces, Apps, watch, logs)
│           ├── domain/         modelos, roles y validaciones
│           └── error.rs        AppError (lo traduce http/error.rs)
├── client/                     SvelteKit 3 + Svelte 5 + Tailwind 4 (SPA)
│   └── src/
│       ├── lib/
│       │   ├── api/            cliente HTTP y tipos de la API
│       │   ├── i18n/           es.ts · en.ts · index.svelte.ts
│       │   ├── stores/         sesión y datos en vivo (SSE)
│       │   ├── utils/          slugify, .env, colores
│       │   └── components/     StatusBadge, Modal, EnvEditor…
│       └── routes/             login · orgs · proyectos · apps · admin/users
├── deploy/                     CRDs generados (App, Database), kind + Traefik, Postgres de desarrollo
├── examples/                   Apps de ejemplo en YAML
└── Makefile                    punto de entrada para todo
```

### Capas del backend

Las dependencias van **solo hacia abajo**: un handler nunca escribe SQL y un repositorio nunca revisa permisos.

```
routes → http → services → repositories (Postgres)
                         → cluster      (Kubernetes)
                              ↓
                           domain
```

| Capa | Responsabilidad | Ejemplo |
|---|---|---|
| `http` | Leer la petición (ruta, JSON, cookie) y armar la respuesta | `http/apps.rs::create` |
| `services` | Reglas de negocio y **permisos** (quién puede qué) | `services/apps.rs::create` exige rol `developer` |
| `repositories` | Consultas SQL | `repositories/projects.rs::insert` |
| `cluster` | Llamadas a Kubernetes | `cluster/namespaces.rs::create` |
| `domain` | Modelos y validaciones puras, sin I/O | `domain/validate.rs::slug` |

Para agregar una funcionalidad nueva: modelo en `domain` → acceso a datos en `repositories`/`cluster` → regla en `services` → handler en `http` → ruta en `routes.rs` → tipos en `client/src/lib/api/types.ts`.

## Hoja de ruta

- [x] **Fase 0**: CRD `App` + operator (Deployment, Service, Ingress, status)
- [x] **Fase 1**: usuarios y sesiones, organizaciones, roles, proyectos (namespaces), UI SvelteKit con estado y logs en vivo, i18n es/en
- [x] **Fase 2**
  - [x] **A. Diagnóstico**: el operator reconoce imagen inexistente, app que se cae, puerto equivocado, falta de memoria, falta de recursos y error de configuración, y la UI los explica con una pista para resolverlos; botón Reiniciar; logs que siguen a las réplicas nuevas
  - [x] **B. Datos**: bases de datos Postgres con un clic y volumen persistente, conectadas a la app sin escribir `DATABASE_URL`; variables secretas
  - [x] **C. Rutas**: `/api` → backend en el mismo dominio, con opción de quitar el prefijo
- [ ] **Fase 3**: GitHub App → build dentro del cluster (BuildKit) → registry interno → autodeploy con `git push`; login con OIDC e invitaciones por link
- [ ] **Fase 4**: cuotas por proyecto, límite de intentos de login, expiración de proyectos, auto-apagado, Helm chart de instalación
