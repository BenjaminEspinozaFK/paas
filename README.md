# paas

Plataforma de despliegue (PaaS) **multi-tenant y simple** sobre Kubernetes, escrita en **Rust** con interfaz en **SvelteKit**.

> Conecta tu repositorio (o una imagen) y la plataforma se encarga del resto: build, red, dominio, base de datos, reinicios y estado. Cada `git push` se despliega solo.

> **Estado:** Fases 0–3 completas. Deploy desde Git con builds en el cluster, bases de datos administradas, rutas, diagnóstico, invitaciones por link y login con OIDC.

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
- **Build**: construye la imagen de una App desde Git (ver [Deploy desde Git](#deploy-desde-git)).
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
make setup      # cluster kind + Traefik, CRDs, registry interno, Postgres y la UI (una sola vez)
make operator   # terminal 1
make api        # terminal 2 → abre http://127.0.0.1:8090
```

La primera vez, la UI pide crear la **cuenta de administrador**.

Para trabajar en la UI con recarga en caliente: `make client-dev` (en http://localhost:5173, que reenvía `/api` a `make api`).

Ejecuta `make` para ver todos los comandos. Antes de subir cambios: `make lint test audit`.

## Deploy desde Git

Una App puede usar una **imagen fija** o un **repositorio Git** (`spec.source`: repo, rama, carpeta y Dockerfile).

```
commit nuevo en la rama ──► Build (CRD) ──► Job de BuildKit (paas-builds) ──► registry interno ──► App.spec.image ──► rollout
```

- **Cómo se detectan los commits nuevos** (si la App tiene autodeploy):
  - **Webhook de GitHub**: `POST /api/v1/webhooks/github`, verificado con HMAC-SHA256 (`PAAS_GITHUB_WEBHOOK_SECRET`). Es instantáneo, pero necesita una URL pública.
  - **Revisión periódica**: el operator mira la rama cada `PAAS_GIT_POLL_SECONDS` (60 s por defecto). Funciona sin URL pública, ideal en local.
  - **Botón "Desplegar ahora"** en la UI.
- **Cómo se construye**: BuildKit sin root, en un namespace propio (`paas-builds`), clona el commit exacto y publica en el registry con una etiqueta única por build. Si el build falla, la App **sigue corriendo con la imagen anterior**. Se conservan los últimos 10 builds por App, con sus logs (los logs viven 6 h).
- **Repos privados**: con una **GitHub App**. Créala en *GitHub → Settings → Developer settings → GitHub Apps* con permiso **Contents: Read-only**, el evento **Push** y el webhook apuntando a `https://<tu-panel>/api/v1/webhooks/github`. Instálala en tus repos y configura `PAAS_GITHUB_APP_ID`, `PAAS_GITHUB_PRIVATE_KEY_PATH` y `PAAS_GITHUB_WEBHOOK_SECRET`. paas pide tokens de 1 hora y BuildKit los recibe como *secreto de build* (nunca quedan en el Job ni en la imagen).
- **Registry interno**: `make registry` lo despliega en `paas-system` y configura el containerd del nodo kind para descargar de él. En producción, apunta `PAAS_REGISTRY` a tu registry (Harbor, ghcr…).

## Login con OIDC e invitaciones

- **OIDC** (Google, Microsoft, Keycloak, Authentik, Dex…): Authorization Code + PKCE, `state` atado a una cookie y verificación completa del `id_token` (firma RS256 con el JWKS del proveedor, emisor, audiencia, vencimiento y `nonce`). Las cuentas nuevas solo se crean si el correo es de un dominio de `PAAS_OIDC_ALLOWED_DOMAINS` (p. ej. `uct.cl`) o si la persona llega con una invitación.
  - Para probarlo en local: `make dex` (un proveedor OIDC de prueba con `maria@uct.cl` y `pedro@gmail.com`, contraseña `clave-de-prueba`) y `make api-oidc` en vez de `make api`.
- **Invitaciones por link**: un admin de la organización crea un link con rol, vencimiento (1–30 días) y usos máximos. Quien lo abre se une con su cuenta, la crea en ese momento o entra con OIDC. Del token solo se guarda su hash: el link se muestra **una sola vez**. No hay registro abierto.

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
- **Webhooks** verificados con HMAC-SHA256 en tiempo constante; sin secreto configurado, el endpoint no existe.
- **Repos Git solo de hosts permitidos** (`PAAS_GIT_ALLOWED_HOSTS`): la plataforma hace peticiones a la URL del repo, y limitar los hosts evita usarla para sondear servicios internos del cluster (SSRF). Las URLs con credenciales se rechazan.
- **Builds aislados** del proyecto: corren en `paas-builds` (que no acepta conexiones entrantes), con BuildKit sin root, máximo 30 minutos. Los tokens de GitHub viajan como secreto de build.
- **OIDC** verificado de punta a punta (ver arriba). Invitaciones con tokens de 256 bits guardados como hash y consumo atómico de usos.
- **Dependencias auditadas**: `make audit` (RustSec + npm). Las excepciones están justificadas en [`server/.cargo/audit.toml`](server/.cargo/audit.toml).

**Pendiente antes de producción:**

- Límite de intentos de login (rate limiting) para frenar ataques de fuerza bruta.
- La configuración inicial (`/auth/setup`) la puede hacer quien llegue primero a una instalación nueva: hay que completarla apenas se instale (o protegerla con un token).
- Cuotas de CPU y memoria por proyecto (`ResourceQuota`/`LimitRange`): hoy una app podría consumir los recursos del nodo.
- Servir el panel en un dominio distinto al de las apps (p. ej. `panel.ejemplo.com` vs `*.apps-ejemplo.com`), con HTTPS y `PAAS_SECURE_COOKIES=true`.
- Cifrado de Secrets en reposo en etcd (configuración del cluster, no de paas).
- **Registry sin autenticación**: cualquier pod del cluster puede descargar las imágenes de cualquier proyecto. Si una imagen tuviera secretos dentro, otro proyecto podría leerlos. Falta autenticación por proyecto (p. ej. Harbor con un robot por proyecto).
- **Builds compartidos**: los builds de todos los proyectos corren en el mismo namespace y BuildKit necesita seccomp/AppArmor sin confinar. Conviene nodos dedicados a builds o microVMs (Kata/Firecracker) para aislarlos mejor.
- Limpieza de imágenes viejas en el registry (garbage collection).
- Migrar TLS de `ring` a `aws-lc-rs` (intercambio de claves post-cuántico).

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
| `GET …/apps/{app}/builds` · `POST …/apps/{app}/deploy` | Historial de builds y "Desplegar ahora" |
| `GET …/apps/{app}/builds/{build}/logs` | **SSE**: logs de un build (sigue el build en curso) |
| `POST /webhooks/github` | Webhook `push` de GitHub (firma HMAC, sin sesión) |
| `GET /auth/oidc/login` · `GET /auth/oidc/callback` | Login con OIDC (redirecciones del navegador) |
| `GET`/`POST /orgs/{org}/invites` · `DELETE …/invites/{id}` | Links de invitación (admin) |
| `GET /invites/{token}` · `POST …/accept` · `POST …/register` | Ver, aceptar o crear cuenta con una invitación (públicos) |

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
| `PAAS_REGISTRY` | `registry.paas-system.svc.cluster.local:5000` | Registry de las imágenes construidas (API y operator) |
| `PAAS_REGISTRY_INSECURE` | `true` | El registry habla HTTP (solo desarrollo) (operator) |
| `PAAS_BUILDS_NAMESPACE` | `paas-builds` | Namespace de los Jobs de build |
| `PAAS_BUILDKIT_IMAGE` | `moby/buildkit:v0.35.1-rootless` | Imagen de BuildKit (operator) |
| `PAAS_GIT_POLL_SECONDS` | `60` | Revisión de ramas con autodeploy; `0` = solo webhook (operator) |
| `PAAS_GIT_ALLOWED_HOSTS` | `github.com,gitlab.com,bitbucket.org,codeberg.org` | Servidores Git permitidos (API) |
| `PAAS_GITHUB_APP_ID` / `PAAS_GITHUB_PRIVATE_KEY_PATH` | — | GitHub App para repos privados (API y operator) |
| `PAAS_GITHUB_WEBHOOK_SECRET` | — | Activa y verifica el webhook de GitHub (API) |
| `PAAS_OIDC_ISSUER` / `_CLIENT_ID` / `_CLIENT_SECRET` | — | Activa el login con OIDC (API) |
| `PAAS_OIDC_REDIRECT_URL` | `http://127.0.0.1:8090/api/v1/auth/oidc/callback` | URL de vuelta registrada en el proveedor |
| `PAAS_OIDC_NAME` | `SSO` | Texto del botón ("Entrar con …") |
| `PAAS_OIDC_ALLOWED_DOMAINS` | — | Dominios de correo que pueden crear cuenta con OIDC sin invitación |

## Estructura

```
paas/
├── server/                     Rust (workspace Cargo)
│   ├── core/                   paas-core: CRDs (App, Database, Build), conexión segura al cluster,
│   │                           git (ramas por HTTPS) y github (tokens de la GitHub App)
│   ├── operator/               paas-operator: controlador de Kubernetes
│   │   └── src/                controller · resources (App) · database · builds · builder (Job de
│   │                           BuildKit) · diagnose · status
│   └── api/                    paas-api: API HTTP + sirve el client
│       ├── migrations/         esquema de Postgres (sqlx)
│       └── src/
│           ├── main.rs         arranque
│           ├── routes.rs       mapa de URLs
│           ├── http/           handlers: petición → servicio → respuesta (+ SSE)
│           ├── services/       casos de uso: reglas de negocio y permisos
│           │                   (apps, builds + webhook, databases, invites, oidc…)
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
│       └── routes/             login · invite · orgs · proyectos · apps · admin/users
├── deploy/                     CRDs generados, kind + Traefik, system/ (registry y namespace de
│                               builds), dev/ (Postgres y Dex de desarrollo)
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
- [x] **Fase 3**
  - [x] **A. Deploy desde Git**: registry interno, builds con BuildKit en el cluster, "Desplegar ahora", logs de build, autodeploy por webhook o revisión periódica, repos privados con GitHub App
  - [x] **B. Invitaciones por link** con rol, vencimiento y usos
  - [x] **C. Login con OIDC** (PKCE, verificación del id_token, dominios permitidos)
- [ ] **Fase 4**: cuotas por proyecto, límite de intentos de login, expiración de proyectos, auto-apagado, Helm chart de instalación
