//! Lectura de repositorios Git por HTTPS, sin necesitar el binario `git`.
//!
//! Solo se usa el "ref advertisement" del protocolo smart-HTTP
//! (`GET <repo>/info/refs?service=git-upload-pack`): basta para saber en qué
//! commit está una rama. Funciona con cualquier servidor Git (GitHub, GitLab,
//! Gitea…). Para repos privados se envía un token como contraseña.

use std::time::Duration;

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum GitError {
    #[error("invalid repository URL: {0}")]
    InvalidUrl(String),
    #[error("repository not found or not accessible")]
    NotFound,
    #[error("branch {0} not found")]
    BranchNotFound(String),
    #[error("git server error: {0}")]
    Http(String),
}

/// Cliente HTTP con tiempos de espera razonables para hablar con Git/GitHub.
pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("paas")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .expect("reqwest client")
}

/// Forma canónica de la URL de un repo: `https://host/owner/repo`, sin `.git`,
/// sin barra final y con el host en minúsculas. Rechaza credenciales en la URL
/// (los tokens nunca deben escribirse ahí) y esquemas distintos de HTTPS.
pub fn normalize_repo_url(url: &str) -> Result<String, GitError> {
    let invalid = || GitError::InvalidUrl(url.to_string());
    let rest = url.trim().strip_prefix("https://").ok_or_else(invalid)?;
    let (host, path) = rest.split_once('/').ok_or_else(invalid)?;
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let valid_host = !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b));
    let valid_path = path.split('/').count() >= 2
        && path.split('/').all(|seg| !seg.is_empty() && seg != "..")
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b));
    if !valid_host || !valid_path {
        return Err(invalid());
    }
    Ok(format!("https://{}/{}", host.to_ascii_lowercase(), path))
}

/// `(owner, repo)` si la URL (ya normalizada) es de github.com.
pub fn github_repo(url: &str) -> Option<(String, String)> {
    let path = url.strip_prefix("https://github.com/")?;
    let (owner, repo) = path.split_once('/')?;
    (!repo.contains('/')).then(|| (owner.to_string(), repo.to_string()))
}

/// Commit (40 caracteres hex) en la punta de `branch`.
pub async fn resolve_branch(
    client: &reqwest::Client,
    repo: &str,
    branch: &str,
    token: Option<&str>,
) -> Result<String, GitError> {
    let url = format!("{repo}.git/info/refs?service=git-upload-pack");
    let mut request = client.get(&url);
    if let Some(token) = token {
        request = request.basic_auth("x-access-token", Some(token));
    }
    let response = request
        .send()
        .await
        .map_err(|e| GitError::Http(e.to_string()))?;
    match response.status().as_u16() {
        200 => {}
        401 | 403 | 404 => return Err(GitError::NotFound),
        code => return Err(GitError::Http(format!("HTTP {code}"))),
    }
    let body = response
        .bytes()
        .await
        .map_err(|e| GitError::Http(e.to_string()))?;
    find_branch(&body, branch).ok_or_else(|| GitError::BranchNotFound(branch.to_string()))
}

/// Busca `refs/heads/<branch>` en un ref advertisement (formato pkt-line).
pub fn find_branch(body: &[u8], branch: &str) -> Option<String> {
    let wanted = format!("refs/heads/{branch}");
    let mut rest = body;
    while rest.len() >= 4 {
        let len = usize::from_str_radix(std::str::from_utf8(&rest[..4]).ok()?, 16).ok()?;
        if len == 0 {
            // "flush-pkt": separador, sin contenido.
            rest = &rest[4..];
            continue;
        }
        if len < 4 || len > rest.len() {
            return None;
        }
        let line = std::str::from_utf8(&rest[4..len]).ok()?;
        rest = &rest[len..];
        // La primera línea de refs trae capacidades tras un byte nulo.
        let line = line.split('\0').next()?.trim_end();
        if let Some((sha, name)) = line.split_once(' ')
            && name == wanted
            && sha.len() == 40
            && sha.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(sha.to_string());
        }
    }
    None
}

/// Mensaje (primera línea) y autor de un commit de GitHub, si se pueden obtener.
pub async fn github_commit_info(
    client: &reqwest::Client,
    owner: &str,
    repo: &str,
    sha: &str,
    token: Option<&str>,
) -> Option<(String, String)> {
    #[derive(serde::Deserialize)]
    struct Person {
        name: String,
    }
    #[derive(serde::Deserialize)]
    struct Commit {
        message: String,
        author: Person,
    }
    #[derive(serde::Deserialize)]
    struct Response {
        commit: Commit,
    }
    let mut request = client
        .get(format!(
            "https://api.github.com/repos/{owner}/{repo}/commits/{sha}"
        ))
        .header("Accept", "application/vnd.github+json");
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    let response: Response = request
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    let message = response
        .commit
        .message
        .lines()
        .next()
        .unwrap_or_default()
        .to_string();
    Some((message, response.commit.author.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_repo_urls() {
        for url in [
            "https://github.com/Acme/Web",
            "https://github.com/Acme/Web.git",
            "https://GitHub.com/Acme/Web/",
        ] {
            assert_eq!(
                normalize_repo_url(url).unwrap(),
                "https://github.com/Acme/Web"
            );
        }
        assert_eq!(
            normalize_repo_url("https://gitlab.example.com:8443/group/sub/repo").unwrap(),
            "https://gitlab.example.com:8443/group/sub/repo"
        );
    }

    #[test]
    fn rejects_unsafe_repo_urls() {
        for url in [
            "http://github.com/a/b",
            "git@github.com:a/b.git",
            "https://user:token@github.com/a/b",
            "https://github.com/a",
            "https://github.com/a/../b",
            "https://github.com/a/b?x=1",
            "file:///etc/passwd",
        ] {
            assert!(normalize_repo_url(url).is_err(), "{url} should be rejected");
        }
    }

    #[test]
    fn detects_github_repos() {
        assert_eq!(
            github_repo("https://github.com/acme/web"),
            Some(("acme".into(), "web".into()))
        );
        assert_eq!(github_repo("https://gitlab.com/acme/web"), None);
    }

    fn pkt(line: &str) -> String {
        format!("{:04x}{line}", line.len() + 4)
    }

    #[test]
    fn finds_branch_in_ref_advertisement() {
        let main = "a".repeat(40);
        let dev = "b".repeat(40);
        let body = format!(
            "{}0000{}{}{}0000",
            pkt("# service=git-upload-pack\n"),
            pkt(&format!("{main} HEAD\0multi_ack side-band-64k\n")),
            pkt(&format!("{main} refs/heads/main\n")),
            pkt(&format!("{dev} refs/heads/dev\n")),
        );
        assert_eq!(find_branch(body.as_bytes(), "main"), Some(main));
        assert_eq!(find_branch(body.as_bytes(), "dev"), Some(dev));
        assert_eq!(find_branch(body.as_bytes(), "nope"), None);
        assert_eq!(find_branch(b"garbage", "main"), None);
    }
}
