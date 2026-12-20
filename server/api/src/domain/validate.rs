//! Reglas de validación de nombres e identificadores.

use std::collections::HashSet;

use paas_core::{EnvVar, GitSource, POSTGRES_VERSIONS, Route};

use super::QuotaOverride;

use crate::error::{AppError, AppResult};

/// Identificador apto para Kubernetes (DNS-1035): minúsculas, dígitos y
/// guiones, empieza con letra y no termina en guion.
pub fn slug(field: &'static str, value: &str, max_len: usize) -> AppResult<()> {
    let bytes = value.as_bytes();
    let valid = (2..=max_len).contains(&value.len())
        && bytes[0].is_ascii_lowercase()
        && !value.ends_with('-')
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-');
    if valid {
        Ok(())
    } else {
        Err(AppError::validation(
            field,
            format!(
                "must be 2-{max_len} characters: lowercase letters, digits and '-', starting with a letter"
            ),
        ))
    }
}

/// Nombre legible (organizaciones, proyectos, personas).
pub fn display_name(field: &'static str, value: &str) -> AppResult<()> {
    if (1..=80).contains(&value.trim().chars().count()) {
        Ok(())
    } else {
        Err(AppError::validation(field, "must be 1-80 characters"))
    }
}

pub fn email(value: &str) -> AppResult<()> {
    let ok = value.len() <= 254
        && value
            .split_once('@')
            .is_some_and(|(user, domain)| !user.is_empty() && domain.contains('.'));
    if ok {
        Ok(())
    } else {
        Err(AppError::validation("email", "invalid email"))
    }
}

pub fn password(value: &str) -> AppResult<()> {
    if value.chars().count() >= 8 {
        Ok(())
    } else {
        Err(AppError::validation(
            "password",
            "must be at least 8 characters",
        ))
    }
}

/// Nombre de variable de entorno: letras, dígitos y `_`, sin empezar con dígito.
pub fn env_name(value: &str) -> AppResult<()> {
    let valid = !value.is_empty()
        && value.len() <= 128
        && !value.as_bytes()[0].is_ascii_digit()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if valid {
        Ok(())
    } else {
        Err(AppError::validation(
            "env",
            format!("invalid variable name: {value}"),
        ))
    }
}

/// Valida la parte configurable de una App. `image` es `None` cuando la App se
/// construye desde Git (la imagen la pone la plataforma).
/// Una imagen del registry interno solo puede ser del propio proyecto: ahí
/// están las imágenes construidas de todos, y sin esta regla un proyecto podría
/// ejecutar (y así leer) el código de otro.
/// Prefijos de namespaces de sistemas conocidos. El namespace de un proyecto es
/// `<org>-<proyecto>`: una organización con uno de estos nombres podría crear
/// `kube-system`, `paas-builds` o `cert-manager` antes que su dueño real.
const RESERVED_ORGS: &[&str] = &[
    "kube",
    "paas",
    "traefik",
    "ingress",
    "cert",
    "cattle",
    "fleet",
    "local",
    "longhorn",
    "metallb",
    "calico",
    "tigera",
    "cilium",
    "istio",
    "linkerd",
    "flux",
    "gatekeeper",
    "default",
];

pub fn org_slug(slug: &str) -> AppResult<()> {
    self::slug("slug", slug, 30)?;
    if RESERVED_ORGS.contains(&slug) || slug.starts_with("kube") {
        return Err(AppError::validation("slug", "this name is reserved"));
    }
    Ok(())
}

pub fn internal_image(image: &str, registry: &str, namespace: &str) -> AppResult<()> {
    let host_of = |reference: &str| {
        let host = reference.split('/').next().unwrap_or_default();
        host.split(':')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let image = image.trim();
    let Some((host, path)) = image.split_once('/') else {
        return Ok(()); // "nginx", "redis:7": de Docker Hub
    };
    if host_of(host) != host_of(registry) {
        return Ok(());
    }
    if path
        .to_ascii_lowercase()
        .starts_with(&format!("{namespace}/"))
    {
        Ok(())
    } else {
        Err(AppError::validation(
            "image",
            "images from the platform registry can only come from this project",
        ))
    }
}

pub fn app_spec(image: Option<&str>, port: i32, replicas: i32, env: &[EnvVar]) -> AppResult<()> {
    if let Some(image) = image
        && (image.trim().is_empty() || image.contains(char::is_whitespace))
    {
        return Err(AppError::validation("image", "invalid image reference"));
    }
    if !(1..=65535).contains(&port) {
        return Err(AppError::validation("port", "must be between 1 and 65535"));
    }
    if !(0..=20).contains(&replicas) {
        return Err(AppError::validation("replicas", "must be between 0 and 20"));
    }
    env.iter().try_for_each(|var| env_name(&var.name))?;
    let mut seen = HashSet::new();
    if let Some(dup) = env.iter().find(|var| !seen.insert(var.name.as_str())) {
        return Err(AppError::validation(
            "env",
            format!("duplicated variable: {}", dup.name),
        ));
    }
    Ok(())
}

/// Versión de Postgres ofrecida por la plataforma.
pub fn postgres_version(version: &str) -> AppResult<()> {
    if POSTGRES_VERSIONS.contains(&version) {
        Ok(())
    } else {
        Err(AppError::validation(
            "version",
            format!("must be one of {}", POSTGRES_VERSIONS.join(", ")),
        ))
    }
}

/// Tamaño de volumen entre 1Gi y 20Gi (p. ej. `5Gi`).
pub fn storage(value: &str) -> AppResult<()> {
    let ok = value
        .strip_suffix("Gi")
        .and_then(|n| n.parse::<u32>().ok())
        .is_some_and(|n| (1..=20).contains(&n));
    if ok {
        Ok(())
    } else {
        Err(AppError::validation(
            "storage",
            "must be between 1Gi and 20Gi",
        ))
    }
}

/// Ruta relativa dentro de un repo (carpeta o Dockerfile): sin `..` ni rutas absolutas.
fn repo_path(field: &'static str, value: &str) -> AppResult<()> {
    let valid = !value.is_empty()
        && value.len() <= 200
        && !value.starts_with('/')
        && value.split('/').all(|seg| seg != "..")
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b));
    if valid {
        Ok(())
    } else {
        Err(AppError::validation(
            field,
            format!("invalid path {value:?}"),
        ))
    }
}

/// Valida y normaliza el repositorio Git de una App.
pub fn git_source(source: GitSource) -> AppResult<GitSource> {
    let repo = paas_core::git::normalize_repo_url(&source.repo).map_err(|_| {
        AppError::validation(
            "repo",
            "use an HTTPS URL like https://github.com/user/repo (no credentials)",
        )
    })?;
    let branch = source.branch.trim();
    let valid_branch = !branch.is_empty()
        && branch.len() <= 100
        && !branch.starts_with(['-', '/'])
        && !branch.contains("..")
        && branch
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b));
    if !valid_branch {
        return Err(AppError::validation("branch", "invalid branch name"));
    }
    repo_path("context", &source.context)?;
    repo_path("dockerfile", &source.dockerfile)?;
    Ok(GitSource {
        repo,
        branch: branch.to_string(),
        ..source
    })
}

/// Cantidad de Kubernetes: un número (con decimales) y un sufijo permitido.
fn quantity(field: &'static str, value: &str, suffixes: &[&str]) -> AppResult<()> {
    let number = suffixes
        .iter()
        .find_map(|s| value.strip_suffix(s))
        .unwrap_or(value);
    // Solo dígitos y un punto: `f64` aceptaría también "inf" o "1e3".
    let valid = !number.is_empty()
        && number.len() <= 10
        && number.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && number.parse::<f64>().is_ok_and(|n| n > 0.0)
        && (number != value || suffixes.contains(&""));
    if valid {
        Ok(())
    } else {
        Err(AppError::validation(
            field,
            format!("invalid amount {value:?}"),
        ))
    }
}

/// Cuota de un proyecto (los campos `None` usan el valor por defecto).
pub fn quota(q: &QuotaOverride) -> AppResult<()> {
    if let Some(cpu) = &q.quota_cpu {
        quantity("cpu", cpu, &["m", ""])?;
    }
    if let Some(memory) = &q.quota_memory {
        quantity("memory", memory, &["Mi", "Gi"])?;
    }
    if let Some(storage) = &q.quota_storage {
        quantity("storage", storage, &["Gi"])?;
    }
    if q.quota_pods.is_some_and(|p| !(1..=500).contains(&p)) {
        return Err(AppError::validation("pods", "must be between 1 and 500"));
    }
    Ok(())
}

/// Máximo de rutas por App.
pub const MAX_ROUTES: usize = 10;

/// Valida las rutas de una App (sin revisar que las Apps de destino existan).
pub fn routes(app: &str, routes: &[Route]) -> AppResult<()> {
    if routes.len() > MAX_ROUTES {
        return Err(AppError::validation(
            "routes",
            format!("at most {MAX_ROUTES} routes"),
        ));
    }
    let mut seen = HashSet::new();
    for route in routes {
        let path = route.path.as_str();
        let valid_path = path.len() >= 2
            && path.len() <= 64
            && path.starts_with('/')
            && !path.ends_with('/')
            && !path.contains("//")
            && path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/-_.".contains(&b));
        if !valid_path {
            return Err(AppError::validation(
                "routes",
                format!("invalid path {path:?}: use something like /api"),
            ));
        }
        if !seen.insert(path) {
            return Err(AppError::validation(
                "routes",
                format!("duplicated path {path}"),
            ));
        }
        if route.app == app {
            return Err(AppError::validation(
                "routes",
                "a route must point to another app",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert!(slug("s", "acme", 30).is_ok());
        assert!(slug("s", "my-app-2", 30).is_ok());
        for bad in ["a", "Acme", "2app", "app-", "app_x", "app.x", ""] {
            assert!(slug("s", bad, 30).is_err(), "{bad} should be invalid");
        }
        assert!(slug("s", &"a".repeat(31), 30).is_err());
    }

    #[test]
    fn env_names() {
        assert!(env_name("DATABASE_URL").is_ok());
        assert!(env_name("_X1").is_ok());
        assert!(env_name("1X").is_err());
        assert!(env_name("MY-VAR").is_err());
    }

    #[test]
    fn emails() {
        assert!(email("ana@example.com").is_ok());
        assert!(email("ana@localhost").is_err());
        assert!(email("@example.com").is_err());
    }

    #[test]
    fn app_specs() {
        assert!(app_spec(Some("nginx:1.27"), 80, 1, &[]).is_ok());
        assert!(app_spec(Some(""), 80, 1, &[]).is_err());
        assert!(app_spec(Some("bad image"), 80, 1, &[]).is_err());
        assert!(app_spec(Some("nginx"), 0, 1, &[]).is_err());
        assert!(app_spec(Some("nginx"), 80, 21, &[]).is_err());
        let bad_env = [EnvVar {
            name: "1BAD".into(),
            value: String::new(),
            secret: false,
        }];
        assert!(app_spec(Some("nginx"), 80, 1, &bad_env).is_err());
    }

    fn route(path: &str, app: &str) -> Route {
        Route {
            path: path.into(),
            app: app.into(),
            strip_prefix: false,
        }
    }

    #[test]
    fn route_rules() {
        assert!(
            routes(
                "web",
                &[route("/api", "server"), route("/v1/static", "cdn")]
            )
            .is_ok()
        );
        for bad in ["/", "api", "/api/", "/a//b", "/api?x=1", "/ api"] {
            assert!(
                routes("web", &[route(bad, "server")]).is_err(),
                "{bad} should be invalid"
            );
        }
        assert!(
            routes("web", &[route("/api", "web")]).is_err(),
            "self route"
        );
        assert!(
            routes("web", &[route("/api", "a"), route("/api", "b")]).is_err(),
            "duplicated"
        );
    }

    #[test]
    fn database_options() {
        assert!(postgres_version("17").is_ok());
        assert!(postgres_version("9").is_err());
        assert!(storage("1Gi").is_ok());
        assert!(storage("20Gi").is_ok());
        for bad in ["0Gi", "21Gi", "500Mi", "1G", "abc"] {
            assert!(storage(bad).is_err(), "{bad} should be invalid");
        }
    }

    #[test]
    fn duplicated_env_names_are_rejected() {
        let var = |n: &str| EnvVar {
            name: n.into(),
            value: String::new(),
            secret: false,
        };
        assert!(app_spec(Some("nginx"), 80, 1, &[var("A"), var("B")]).is_ok());
        assert!(app_spec(Some("nginx"), 80, 1, &[var("A"), var("A")]).is_err());
    }

    fn src(repo: &str, branch: &str, context: &str, dockerfile: &str) -> GitSource {
        GitSource {
            repo: repo.into(),
            branch: branch.into(),
            context: context.into(),
            dockerfile: dockerfile.into(),
            auto_deploy: true,
        }
    }

    #[test]
    fn git_source_is_normalized() {
        let s = git_source(src(
            "https://github.com/Acme/Shop.git",
            "main",
            "server",
            "Dockerfile",
        ))
        .unwrap();
        // Host en minúsculas y sin ".git"; el resto del path se conserva.
        assert_eq!(s.repo, "https://github.com/Acme/Shop");
        assert!(
            git_source(src(
                "https://github.com/a/b",
                "feature/x-1",
                ".",
                "docker/Dockerfile.prod"
            ))
            .is_ok()
        );
    }

    #[test]
    fn git_source_rejects_unsafe_values() {
        assert!(git_source(src("http://github.com/a/b", "main", ".", "Dockerfile")).is_err());
        assert!(git_source(src("https://u:t@github.com/a/b", "main", ".", "Dockerfile")).is_err());
        for branch in ["", "-x", "a..b", "a b", "/main"] {
            assert!(
                git_source(src("https://github.com/a/b", branch, ".", "Dockerfile")).is_err(),
                "{branch}"
            );
        }
        for path in ["../etc", "/abs", "a/../../b", "a b"] {
            assert!(
                git_source(src("https://github.com/a/b", "main", path, "Dockerfile")).is_err(),
                "{path}"
            );
            assert!(
                git_source(src("https://github.com/a/b", "main", ".", path)).is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn quota_amounts() {
        let q = |cpu: &str, mem: &str, sto: &str, pods: i32| QuotaOverride {
            quota_cpu: Some(cpu.into()),
            quota_memory: Some(mem.into()),
            quota_storage: Some(sto.into()),
            quota_pods: Some(pods),
        };
        assert!(quota(&q("4", "4Gi", "10Gi", 20)).is_ok());
        assert!(quota(&q("1500m", "512Mi", "1Gi", 1)).is_ok());
        assert!(quota(&QuotaOverride::default()).is_ok());
        assert!(quota(&q("abc", "4Gi", "10Gi", 20)).is_err());
        assert!(quota(&q("4", "4G", "10Gi", 20)).is_err());
        assert!(quota(&q("4", "4Gi", "10", 20)).is_err());
        assert!(quota(&q("4", "4Gi", "10Gi", 0)).is_err());
        assert!(quota(&q("-1", "4Gi", "10Gi", 5)).is_err());
        assert!(quota(&q("0.5", "1.5Gi", "10Gi", 5)).is_ok());
        assert!(quota(&q("inf", "4Gi", "10Gi", 5)).is_err());
        assert!(quota(&q("1e3", "4Gi", "10Gi", 5)).is_err());
    }

    #[test]
    fn internal_images_belong_to_their_project() {
        let reg = "paas-registry.paas-system.svc.cluster.local:5000";
        let ok = |image: &str| internal_image(image, reg, "team-a").is_ok();
        assert!(ok("nginx:1.27"));
        assert!(ok("ghcr.io/acme/web:1.0"));
        assert!(ok(&format!("{reg}/team-a/web:web-1234567-abcd")));
        assert!(
            !ok(&format!("{reg}/team-b/web:web-1234567-abcd")),
            "otro proyecto"
        );
        assert!(!ok(&format!("{reg}//team-b/web:1")));
        assert!(!ok(
            "PAAS-REGISTRY.paas-system.svc.cluster.local:5000/team-b/web:1"
        ));
        assert!(
            !ok("paas-registry.paas-system.svc.cluster.local/team-b/web:1"),
            "sin puerto"
        );
        assert!(!ok(&format!("{reg}/team-a-x/web:1")), "prefijo parecido");
    }

    #[test]
    fn system_names_are_reserved_for_organizations() {
        for bad in ["kube", "kubernetes", "paas", "traefik", "cert", "default"] {
            assert!(org_slug(bad).is_err(), "{bad}");
        }
        for ok in ["acme", "uct-taller", "paasito"] {
            assert!(org_slug(ok).is_ok(), "{ok}");
        }
    }
}
