//! Integración con una GitHub App: tokens de corta duración para leer repos
//! privados (los usa BuildKit para clonar y la API para ver la rama).
//!
//! Flujo de GitHub: la App firma un JWT con su clave privada (RS256), con él
//! busca la "instalación" que tiene acceso al repo y pide un token de
//! instalación (válido 1 hora, solo para los repos donde está instalada).
//! El JWT se firma con `ring` (el mismo backend criptográfico del resto).

use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::rand::SystemRandom;
use ring::signature::{RSA_PKCS1_SHA256, RsaKeyPair};

const API: &str = "https://api.github.com";

pub struct GitHubApp {
    app_id: String,
    key: RsaKeyPair,
}

impl std::fmt::Debug for GitHubApp {
    // Nunca imprimir la clave privada.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GitHubApp")
            .field("app_id", &self.app_id)
            .finish_non_exhaustive()
    }
}

impl GitHubApp {
    /// Carga la clave privada en PEM tal como la descarga GitHub (PKCS#1)
    /// o convertida a PKCS#8.
    pub fn from_pem(app_id: &str, pem: &str) -> Result<Self, String> {
        let body: String = pem.lines().filter(|l| !l.starts_with("-----")).collect();
        let der = STANDARD
            .decode(body.trim())
            .map_err(|e| format!("invalid PEM: {e}"))?;
        let key = if pem.contains("BEGIN RSA PRIVATE KEY") {
            RsaKeyPair::from_der(&der)
        } else {
            RsaKeyPair::from_pkcs8(&der)
        }
        .map_err(|e| format!("invalid RSA private key: {e}"))?;
        Ok(Self {
            app_id: app_id.to_string(),
            key,
        })
    }

    /// JWT de la App (válido 9 minutos; se adelanta 60 s por desfases de reloj).
    pub fn jwt(&self) -> Result<String, String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_secs();
        self.jwt_at(now)
    }

    fn jwt_at(&self, now: u64) -> Result<String, String> {
        let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
        let claims = URL_SAFE_NO_PAD.encode(
            serde_json::json!({ "iat": now - 60, "exp": now + 540, "iss": self.app_id })
                .to_string(),
        );
        let signing_input = format!("{header}.{claims}");
        let mut signature = vec![0; self.key.public().modulus_len()];
        self.key
            .sign(
                &RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                signing_input.as_bytes(),
                &mut signature,
            )
            .map_err(|_| "could not sign JWT".to_string())?;
        Ok(format!(
            "{signing_input}.{}",
            URL_SAFE_NO_PAD.encode(signature)
        ))
    }

    /// Token de instalación con acceso al repo `owner/repo`.
    pub async fn installation_token(
        &self,
        client: &reqwest::Client,
        owner: &str,
        repo: &str,
    ) -> Result<String, String> {
        #[derive(serde::Deserialize)]
        struct Installation {
            id: u64,
        }
        #[derive(serde::Deserialize)]
        struct Token {
            token: String,
        }
        let jwt = self.jwt()?;
        let call = |req: reqwest::RequestBuilder| {
            req.bearer_auth(&jwt)
                .header("Accept", "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
        };
        let installation: Installation =
            call(client.get(format!("{API}/repos/{owner}/{repo}/installation")))
                .send()
                .await
                .map_err(|e| e.to_string())?
                .error_for_status()
                .map_err(|_| format!("the GitHub App is not installed on {owner}/{repo}"))?
                .json()
                .await
                .map_err(|e| e.to_string())?;
        // Token solo para este repositorio y solo para leer su código: la
        // instalación puede cubrir otros repos (de otras personas) que este
        // build no tiene por qué ver.
        let token: Token = call(client.post(format!(
            "{API}/app/installations/{}/access_tokens",
            installation.id
        )))
        .json(&serde_json::json!({
            "repositories": [repo],
            "permissions": { "contents": "read" },
        }))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
        Ok(token.token)
    }
}

/// Carga la GitHub App desde `PAAS_GITHUB_APP_ID` y `PAAS_GITHUB_PRIVATE_KEY_PATH`.
/// `Ok(None)` si no está configurada (solo se podrán usar repos públicos).
pub fn from_env() -> Result<Option<GitHubApp>, String> {
    let (Ok(app_id), Ok(path)) = (
        std::env::var("PAAS_GITHUB_APP_ID"),
        std::env::var("PAAS_GITHUB_PRIVATE_KEY_PATH"),
    ) else {
        return Ok(None);
    };
    let pem = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    GitHubApp::from_pem(&app_id, &pem).map(Some)
}

/// Token para leer un repo, si hace falta y se puede obtener: solo para repos
/// de github.com y con la GitHub App configurada. Si no, se intenta sin token
/// (repos públicos).
pub async fn token_for_repo(
    app: Option<&GitHubApp>,
    client: &reqwest::Client,
    repo_url: &str,
) -> Result<Option<String>, String> {
    let (Some(app), Some((owner, repo))) = (app, crate::git::github_repo(repo_url)) else {
        return Ok(None);
    };
    app.installation_token(client, &owner, &repo)
        .await
        .map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};

    /// Clave RSA de prueba, generada en memoria al correr los tests (una vez).
    /// No se guarda ninguna clave privada en el repositorio.
    fn test_key() -> &'static str {
        use rsa::pkcs8::{EncodePrivateKey, LineEnding};
        static KEY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        KEY.get_or_init(|| {
            rsa::RsaPrivateKey::new(&mut rand_core_06::OsRng, 2048)
                .expect("generate RSA key")
                .to_pkcs8_pem(LineEnding::LF)
                .expect("encode key")
                .to_string()
        })
    }

    #[test]
    fn signs_a_verifiable_jwt_with_github_claims() {
        let app = GitHubApp::from_pem("12345", test_key()).unwrap();
        let jwt = app.jwt_at(1_000_000).unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);

        let claims: serde_json::Value =
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1]).unwrap()).unwrap();
        assert_eq!(claims["iss"], "12345");
        assert_eq!(claims["iat"], 999_940);
        assert_eq!(claims["exp"], 1_000_540);

        // La firma se verifica con la clave pública.
        let public = UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, app.key.public().as_ref());
        let signature = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
        public
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &signature)
            .expect("valid signature");
    }

    #[test]
    fn rejects_invalid_keys_without_leaking_them() {
        assert!(
            GitHubApp::from_pem(
                "1",
                "-----BEGIN PRIVATE KEY-----\nnope\n-----END PRIVATE KEY-----"
            )
            .is_err()
        );
        let app = GitHubApp::from_pem("7", test_key()).unwrap();
        assert!(!format!("{app:?}").contains("BEGIN"));
    }
}
