# paas

[![CI](https://github.com/BenjaminEspinozaFK/paas/actions/workflows/ci.yml/badge.svg?branch=develop)](https://github.com/BenjaminEspinozaFK/paas/actions/workflows/ci.yml) [![Licencia: Apache-2.0](https://img.shields.io/badge/licencia-Apache--2.0-blue.svg)](LICENSE)

Plataforma de despliegue (PaaS) **multi-tenant y simple** sobre Kubernetes, escrita en **Rust** con interfaz en **SvelteKit**.

> Conecta tu repositorio (o una imagen) y la plataforma se encarga del resto: build, red, dominio, base de datos, reinicios y estado. Cada `git push` se despliega solo.

> **Estado:** Fases 0–4 completas. Deploy desde Git con builds en el cluster, bases de datos administradas, rutas, diagnóstico, invitaciones por link, login con OIDC, cuotas, expiración, auto-apagado y Helm chart.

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
- **Cuotas**: cada proyecto tiene un `ResourceQuota` (CPU, memoria, disco y réplicas) y un `LimitRange` que da límites por defecto a cada contenedor. El panel muestra el uso con barras; un admin de la plataforma puede ajustar la cuota de un proyecto. Si una app no cabe, el diagnóstico lo dice (`QuotaExceeded`).
- **Expiración**: una organización o un proyecto pueden tener **fecha de término** (p. ej. el fin de un semestre). Al vencer, sus apps y bases se **suspenden** (0 réplicas) **sin borrar nada**; el proyecto se puede ver y eliminar, pero no modificar. Si se extiende la fecha, todo vuelve a encenderse solo.
- **Auto-apagado**: una app con *dormir sin visitas* se apaga tras `PAAS_AUTO_SLEEP_MINUTES` sin tráfico y **despierta con la primera visita** (ver [Auto-apagado](#auto-apagado)).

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

## Instalación con Helm

Toda la plataforma (API con el panel, operator, Postgres, registry y namespace de builds) se instala con el chart [`deploy/helm/paas`](deploy/helm/paas). Una sola imagen ([`Dockerfile`](Dockerfile)) trae ambos binarios y la UI; corre sin root, con sistema de archivos de solo lectura y sin shell (distroless).

**En el cluster kind local** (en vez de `make operator` + `make api`):

```bash
make deploy     # construye la imagen, la carga en kind e instala el chart → http://paas.localhost:8080
```

Para volver a desarrollar con `make operator` + `make api`, ejecuta `make registry`: deja solo el registry y los builds en el cluster (nunca dos operators a la vez). Cada modo usa su propio Postgres (el del chart y el de `make db`).

**En un cluster real** (Traefik como Ingress, con `providers.kubernetesIngress.allowExternalNameServices=true` y `metrics.prometheus.service.enabled=true` para el auto-apagado):

```bash
helm install paas oci://ghcr.io/benjaminespinozafk/charts/paas --version 0.1.0 \
  -n paas-system --create-namespace \
  --set platform.baseDomain=apps.ejemplo.com \
  --set api.ingress.enabled=true --set api.ingress.host=panel.ejemplo.com
```

Lo configurable está en [`values.yaml`](deploy/helm/paas/values.yaml): dominio, Ingress del panel, Postgres propio o externo (`database.existingSecret`), registry propio o externo (`registry.host`), GitHub App y cualquier variable de la [tabla de configuración](#configuración) en `api.env` / `operator.env`. Los secretos (cliente OIDC, webhook) van en un Secret aparte (`api.envFromSecret`).

**Permisos mínimos** ([`rbac.yaml`](deploy/helm/paas/templates/rbac.yaml)): la API y el operator tienen cada uno su ServiceAccount con solo los verbos que usan. Ninguno puede **listar** Secrets (solo leer los que conoce por nombre); los Jobs de build solo se crean en el namespace de builds, y las métricas del Ingress solo se leen en el suyo.

**Registry interno**: los nodos descargan las imágenes construidas de `<release>-registry.<namespace>.svc.cluster.local:5000`, un nombre que el runtime de contenedores del nodo no resuelve solo. En kind, `make registry`/`make deploy` le fijan una IP (`registry.clusterIP`) y configuran el containerd del nodo. En producción conviene un registry externo con TLS (`registry.enabled=false`, `registry.host=…`). El registry solo acepta conexiones de los builds; si tu CNI aplica las NetworkPolicies también al tráfico que viene de los nodos (desde ahí descargan las imágenes), agrega la red de los nodos en `registry.pullFrom`.

## Desarrollo y versiones

- **CI**: cada PR y cada push a `main`/`develop` corre en GitHub Actions el formato, clippy y los tests de Rust, el chequeo y el build del panel, la auditoría de dependencias, el chart de Helm y el build de la imagen ([`ci.yml`](.github/workflows/ci.yml)). Dependabot propone las actualizaciones de dependencias cada semana.
- **Publicar una versión**:
  1. Sube la versión en `server/Cargo.toml` (`[workspace.package]`) y en `deploy/helm/paas/Chart.yaml` (`version` y `appVersion`), con el mismo número.
  2. Mergea a `main` y crea el tag: `git tag v0.2.0 && git push origin v0.2.0`.
  3. [`release.yml`](.github/workflows/release.yml) revisa que las versiones coincidan, publica la imagen `ghcr.io/benjaminespinozafk/paas:<versión>`, el chart `oci://ghcr.io/benjaminespinozafk/charts/paas` y la página de la versión con sus notas.
- La primera vez que se publica, GitHub crea los paquetes como **privados**: hazlos públicos en *GitHub → Packages → paas (y charts/paas) → Package settings → Change visibility*, o el cluster no podrá descargarlos.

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
- **Registry interno**: `make registry` lo instala (con el chart, sin API ni operator) en `paas-system` y configura el containerd del nodo kind para descargar de él. En producción, apunta `PAAS_REGISTRY` a tu registry (Harbor, ghcr…).

## Auto-apagado

Para apps que se usan de vez en cuando (proyectos de curso, demos): no gastan recursos mientras nadie las visita.

```
sin visitas por N minutos ──► operator anota paas.dev/sleeping ──► Deployment a 0 réplicas
                                                                  Ingress ──► despertador (API)
visita ──► despertador quita la anotación y muestra "Despertando…" ──► réplicas listas ──► Ingress ──► app
```

- **Visitas**: el operator lee cada minuto `traefik_service_requests_total` de las métricas de Traefik (por el proxy de la API de Kubernetes).
- **Despertar**: mientras una app con auto-apagado no tiene réplicas listas, su Ingress apunta a un Service `ExternalName` (`paas-waker`) que lleva al puerto 8091 de la API. Esa página la despierta (junto con las apps a las que envía sus rutas) y se recarga sola hasta que responde. También hay un botón **Despertar** en el panel.
- Solo despiertan las visitas por su URL pública: una llamada interna (de otra app del proyecto) no la despierta.
- Necesita que la API corra **dentro del cluster** (`make deploy` o el chart); con `make api` en local está desactivado.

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
- **Límite de intentos**: 10 logins fallidos por correo cada 15 min y 50 fallidos por IP cada 10 min; el registro con invitación y la configuración inicial, 50 fallidos por IP cada 10 min. Responden `429` con `Retry-After`. Por IP solo cuentan los fallos: en una sala de clases muchas personas comparten la misma IP y no deben bloquearse por entrar bien. Detrás de un proxy (`PAAS_TRUST_PROXY=true`, automático con el Ingress del chart) se usa la IP que agrega el proxy, no la que escribe el cliente.
- **Cuotas por proyecto**: una app no puede acaparar los recursos del cluster, y todo contenedor tiene límites (el `LimitRange` los pone si la app no los define).
- **Instalación con permisos mínimos** (RBAC del chart) y contenedores de la plataforma sin root y de solo lectura.
- **Webhooks** verificados con HMAC-SHA256 en tiempo constante; sin secreto configurado, el endpoint no existe.
- **Repos Git solo de hosts permitidos** (`PAAS_GIT_ALLOWED_HOSTS`): la plataforma hace peticiones a la URL del repo, y limitar los hosts evita usarla para sondear servicios internos del cluster (SSRF). Las URLs con credenciales se rechazan.
- **Builds aislados** del proyecto: corren en `paas-builds` (que no acepta conexiones entrantes), con BuildKit sin root, máximo 30 minutos. Los tokens de GitHub viajan como secreto de build.
- **OIDC** verificado de punta a punta (ver arriba). Solo se aceptan correos que el proveedor marca como verificados, y cada cuenta queda unida a una identidad del proveedor (emisor + `sub`): otra identidad con el mismo correo no puede tomarla. Invitaciones con tokens de 256 bits guardados como hash y consumo atómico de usos.
- **CSRF y clickjacking**: las acciones (POST, PUT, PATCH, DELETE) enviadas desde otra página se rechazan (`Sec-Fetch-Site` / `Origin`), y el panel no se puede mostrar dentro de un `<iframe>` (`X-Frame-Options`, `frame-ancestors`). También envía `nosniff` y `Referrer-Policy`.
- **Imágenes internas por proyecto**: una app solo puede usar imágenes del registry interno de su propio proyecto.
- **Reglas de red de la plataforma** (chart): el registry solo acepta conexiones de los builds, el Postgres de la plataforma solo de la API, y la API solo del controlador de Ingress. Desde un proyecto no se alcanza ninguno (probado en kind).
- **Topes**: además de CPU, memoria, disco y réplicas, cada proyecto tiene un máximo de apps, bases, builds, Services, Secrets y volúmenes; y como mucho 4 builds corren a la vez en toda la plataforma (`builds.maxParallel`).
- **Token de GitHub mínimo**: cada build pide un token válido solo para su repositorio y solo para leer código.
- **Nombres reservados**: una organización no puede llamarse `kube`, `paas`, `traefik`, `cert`… (su namespace chocaría con uno del sistema), y la API solo borra namespaces creados por la plataforma.
- **Apps sin token de Kubernetes**: los pods de apps, bases y builds no montan el token de su cuenta de servicio.
- **Dependencias auditadas**: `make audit` (RustSec + npm). Las excepciones están justificadas en [`server/.cargo/audit.toml`](server/.cargo/audit.toml).

**Pendiente antes de producción:**

- La configuración inicial (`/auth/setup`) la puede hacer quien llegue primero a una instalación nueva: hay que completarla apenas se instale (o protegerla con un token).
- Servir el panel en un dominio distinto al de las apps (p. ej. `panel.ejemplo.com` vs `*.apps-ejemplo.com`), con HTTPS y `PAAS_SECURE_COOKIES=true`.
- Cifrado de Secrets en reposo en etcd (configuración del cluster, no de paas).
- **Registry sin autenticación**: las reglas de red impiden llegar a él desde los proyectos, pero un build (cualquier `RUN` de un Dockerfile) sí puede publicar o sobrescribir imágenes de otros proyectos. Falta que las apps usen la imagen por su huella (`@sha256:…`) en vez de por etiqueta, y autenticación por proyecto (p. ej. Harbor con un robot por proyecto).
- **GitHub App compartida**: cualquier usuario puede construir un repo privado de una cuenta donde la GitHub App esté instalada. Falta que el admin de la plataforma asocie cuentas de GitHub a cada organización.
- **Builds compartidos**: los builds de todos los proyectos corren en el mismo namespace y BuildKit necesita seccomp/AppArmor sin confinar. Conviene nodos dedicados a builds o microVMs (Kata/Firecracker) para aislarlos mejor.
- Limpieza de imágenes viejas en el registry (garbage collection).
- Migrar TLS de `ring` a `aws-lc-rs` (intercambio de claves post-cuántico).
- El límite de intentos vive en memoria de cada réplica de la API: con varias réplicas, el límite efectivo se multiplica.
- La API necesita borrar namespaces (al borrar un proyecto) y leer Secrets por nombre en todo el cluster; el código solo lo hace en los namespaces de sus proyectos, pero el permiso es de cluster porque cada proyecto es un namespace nuevo.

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
| `POST …/apps/{app}/wake` | Despierta una app dormida |
| `GET …/projects/{p}/usage` | Uso de recursos frente a la cuota |
| `PUT …/projects/{p}/quota` | Cuota a medida (admin de plataforma; `null` = la de la plataforma) |
| `PUT /orgs/{org}/expiration` · `PUT …/projects/{p}/expiration` | Fecha de término (`{ "expiresAt": RFC 3339 \| null }`; owner / admin) |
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
| `PAAS_REGISTRY` | `paas-registry.paas-system.svc.cluster.local:5000` | Registry de las imágenes construidas (API y operator) |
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
| `PAAS_PROJECT_CPU` / `_MEMORY` / `_STORAGE` / `_PODS` | `4` / `4Gi` / `10Gi` / `20` | Cuota por defecto de cada proyecto (API) |
| `PAAS_TRUST_PROXY` | `false` | Tomar la IP del cliente de `X-Forwarded-For` (solo detrás de un proxy propio) (API) |
| `PAAS_WAKER_ADDR` | `127.0.0.1:8091` | Dirección del despertador de apps dormidas (API) |
| `PAAS_WAKER` | — | `host:puerto` del despertador visto desde el Ingress; sin él no hay auto-apagado (operator) |
| `PAAS_INGRESS_METRICS` | `traefik-metrics:9100` | Service de métricas del Ingress, en `PAAS_INGRESS_NAMESPACE` (operator) |
| `PAAS_AUTO_SLEEP_MINUTES` | `30` | Minutos sin visitas antes de dormir una app (operator) |

## Estructura

```
paas/
├── server/                     Rust (workspace Cargo)
│   ├── core/                   paas-core: CRDs (App, Database, Build), conexión segura al cluster,
│   │                           git (ramas por HTTPS) y github (tokens de la GitHub App)
│   ├── operator/               paas-operator: controlador de Kubernetes
│   │   └── src/                controller · resources (App) · database · builds · builder (Job de
│   │                           BuildKit) · diagnose · status · sleep (auto-apagado)
│   └── api/                    paas-api: API HTTP + sirve el client
│       ├── migrations/         esquema de Postgres (sqlx)
│       └── src/
│           ├── main.rs         arranque
│           ├── routes.rs       mapa de URLs
│           ├── http/           handlers: petición → servicio → respuesta (+ SSE)
│           ├── services/       casos de uso: reglas de negocio y permisos
│           │                   (apps, builds + webhook, databases, invites, oidc, expiration,
│           │                   waker…)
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
├── deploy/
│   ├── helm/paas/              chart de instalación (CRDs generados en crds/)
│   ├── kind/                   cluster local, Traefik y valores del chart para kind
│   └── dev/                    Postgres y Dex de desarrollo
├── Dockerfile                  imagen de la plataforma (API + UI + operator)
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
- [x] **Fase 4**
  - [x] **A. Cuotas** por proyecto con uso visible y ajuste por admin
  - [x] **B. Límite de intentos** en login, registro y configuración inicial
  - [x] **C. Expiración** de organizaciones y proyectos (suspender sin borrar)
  - [x] **D. Auto-apagado** sin visitas y despertar con la primera
  - [x] **E. Helm chart** con imagen única y RBAC mínimo
