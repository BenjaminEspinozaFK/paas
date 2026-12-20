//! Login con OpenID Connect (Authorization Code + PKCE).
//!
//! ```text
//! /auth/oidc/login ──► proveedor (Google, Keycloak, Dex…) ──► /auth/oidc/callback
//!   guarda state+nonce+PKCE      el usuario se identifica       verifica todo y abre sesión
//! ```
//!
//! Protecciones: `state` atado a una cookie del navegador (evita login CSRF),
//! PKCE (evita usar un `code` robado), `nonce` (evita reutilizar un id_token),
//! y el id_token se verifica de verdad: firma RS256 con las claves públicas
//! del proveedor (JWKS), emisor, audiencia y vencimiento.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::sync::RwLock;

use crate::config::OidcConfig;
use crate::domain::User;
use crate::error::{AppError, AppResult};
use crate::repositories::users;
use crate::services::auth::{self, Session, hash_token, new_token};
use crate::services::invites;
use crate::state::AppState;

/// Margen para diferencias de reloj con el proveedor.
const CLOCK_SKEW_SECONDS: i64 = 60;
/// Las cuentas creadas por OIDC no tienen contraseña: este valor no es un
/// hash válido, así que el login con contraseña siempre falla para ellas.
const NO_PASSWORD: &str = "!oidc";

#[derive(Clone, Deserialize)]
struct Discovery {
    issuer: String,
    authorization_endpoint: String,
    token_endpoint: String,
    jwks_uri: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Jwk {
    #[serde(default)]
    pub kid: Option<String>,
    pub kty: String,
    #[serde(default)]
    pub n: Option<String>,
    #[serde(default)]
    pub e: Option<String>,
}

#[derive(Deserialize)]
struct Jwks {
    keys: Vec<Jwk>,
}

/// Datos de la persona según el proveedor (ya verificados).
#[derive(Debug, Deserialize, PartialEq)]
pub struct Claims {
    pub iss: String,
    /// Identificador estable de la persona en el proveedor.
    #[serde(default)]
    pub sub: String,
    pub aud: serde_json::Value,
    pub exp: i64,
    #[serde(default)]
    pub nonce: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub email_verified: Option<bool>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub preferred_username: Option<String>,
}

/// Cliente OIDC con la configuración del proveedor en caché.
pub struct OidcClient {
    pub config: OidcConfig,
    discovery: RwLock<Option<Discovery>>,
    keys: RwLock<Vec<Jwk>>,
}

impl OidcClient {
    pub fn new(config: OidcConfig) -> Self {
        Self {
            config,
            discovery: RwLock::new(None),
            keys: RwLock::new(Vec::new()),
        }
    }

    /// `/.well-known/openid-configuration`, una vez (y de nuevo si falló).
    async fn discovery(&self, http: &reqwest::Client) -> AppResult<Discovery> {
        if let Some(d) = self.discovery.read().await.clone() {
            return Ok(d);
        }
        let url = format!("{}/.well-known/openid-configuration", self.config.issuer);
        let d: Discovery = fetch_json(http, &url).await?;
        if d.issuer.trim_end_matches('/') != self.config.issuer {
            return Err(internal(format!(
                "OIDC issuer mismatch: configured {}, provider says {}",
                self.config.issuer, d.issuer
            )));
        }
        *self.discovery.write().await = Some(d.clone());
        Ok(d)
    }

    /// Claves públicas del proveedor. Se recargan si aparece un `kid` nuevo
    /// (los proveedores rotan sus claves).
    async fn keys(&self, http: &reqwest::Client, kid: Option<&str>) -> AppResult<Vec<Jwk>> {
        let cached = self.keys.read().await.clone();
        let known = kid.is_none_or(|kid| cached.iter().any(|k| k.kid.as_deref() == Some(kid)));
        if !cached.is_empty() && known {
            return Ok(cached);
        }
        let jwks: Jwks = fetch_json(http, &self.discovery(http).await?.jwks_uri).await?;
        *self.keys.write().await = jwks.keys.clone();
        Ok(jwks.keys)
    }
}

fn internal(message: String) -> AppError {
    AppError::Internal(anyhow::anyhow!(message))
}

async fn fetch_json<T: serde::de::DeserializeOwned>(
    http: &reqwest::Client,
    url: &str,
) -> AppResult<T> {
    http.get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| internal(format!("OIDC request to {url} failed: {e}")))?
        .json()
        .await
        .map_err(|e| internal(format!("OIDC response from {url} is invalid: {e}")))
}

/// `code_challenge` de PKCE (método S256).
pub fn pkce_challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Solo rutas relativas de la UI (evita redirigir a otro sitio: "open redirect").
pub fn safe_next(next: Option<&str>) -> String {
    match next {
        // Solo caracteres visibles: los navegadores borran tabulaciones y saltos
        // de línea, y "/<tab>/sitio.com" terminaría siendo "//sitio.com".
        Some(n)
            if n.starts_with('/')
                && !n.starts_with("//")
                && !n.contains('\\')
                && n.chars().all(|c| c.is_ascii_graphic()) =>
        {
            n.to_string()
        }
        _ => "/".to_string(),
    }
}

/// Verifica un id_token (JWT RS256) y devuelve sus datos.
pub fn verify_id_token(
    token: &str,
    keys: &[Jwk],
    issuer: &str,
    client_id: &str,
    nonce: &str,
    now: i64,
) -> Result<Claims, String> {
    let mut parts = token.split('.');
    let (Some(header), Some(payload), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err("malformed token".into());
    };
    let decode = |s: &str| {
        URL_SAFE_NO_PAD
            .decode(s)
            .map_err(|_| "invalid base64".to_string())
    };

    #[derive(Deserialize)]
    struct Header {
        alg: String,
        #[serde(default)]
        kid: Option<String>,
    }
    let header: Header =
        serde_json::from_slice(&decode(header)?).map_err(|_| "invalid header".to_string())?;
    // Solo RS256: nunca "none" ni algoritmos que el atacante pueda elegir.
    if header.alg != "RS256" {
        return Err(format!("unsupported algorithm {}", header.alg));
    }
    let key = keys
        .iter()
        .filter(|k| k.kty == "RSA")
        .find(|k| header.kid.is_none() || k.kid == header.kid)
        .ok_or("signing key not found")?;
    let (Some(n), Some(e)) = (&key.n, &key.e) else {
        return Err("invalid signing key".into());
    };
    let public = RsaPublicKeyComponents {
        n: decode(n)?,
        e: decode(e)?,
    };
    let signed = &token[..token.len() - signature.len() - 1];
    public
        .verify(
            &RSA_PKCS1_2048_8192_SHA256,
            signed.as_bytes(),
            &decode(signature)?,
        )
        .map_err(|_| "invalid signature".to_string())?;

    let claims: Claims =
        serde_json::from_slice(&decode(payload)?).map_err(|_| "invalid claims".to_string())?;
    if claims.iss.trim_end_matches('/') != issuer {
        return Err("wrong issuer".into());
    }
    let audience_ok = match &claims.aud {
        serde_json::Value::String(aud) => aud == client_id,
        serde_json::Value::Array(auds) => auds.iter().any(|a| a == client_id),
        _ => false,
    };
    if !audience_ok {
        return Err("token is for another client".into());
    }
    if claims.exp + CLOCK_SKEW_SECONDS < now {
        return Err("token expired".into());
    }
    if claims.nonce.as_deref() != Some(nonce) {
        return Err("nonce mismatch".into());
    }
    Ok(claims)
}

/// Paso 1: URL del proveedor a la que enviar al navegador, y el `state` para
/// guardar en una cookie.
pub async fn start(
    state: &AppState,
    oidc: &OidcClient,
    invite: Option<String>,
    next: Option<String>,
) -> AppResult<(String, String)> {
    let discovery = oidc.discovery(&state.http).await?;
    let login_state = new_token();
    let verifier = new_token();
    let nonce = new_token();
    sqlx::query(
        "INSERT INTO oidc_logins (state_hash, code_verifier, nonce, invite, next) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(hash_token(&login_state))
    .bind(&verifier)
    .bind(&nonce)
    .bind(invite)
    .bind(next)
    .execute(&state.db)
    .await?;

    let mut url = reqwest::Url::parse(&discovery.authorization_endpoint)
        .map_err(|e| internal(format!("invalid authorization endpoint: {e}")))?;
    url.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &oidc.config.client_id)
        .append_pair("redirect_uri", &oidc.config.redirect_url)
        .append_pair("scope", "openid email profile")
        .append_pair("state", &login_state)
        .append_pair("nonce", &nonce)
        .append_pair("code_challenge", &pkce_challenge(&verifier))
        .append_pair("code_challenge_method", "S256");
    Ok((url.to_string(), login_state))
}

/// Cómo terminó el login: la sesión y a qué ruta de la UI volver.
pub struct Finished {
    pub session: Session,
    pub redirect: String,
}

#[derive(sqlx::FromRow)]
struct PendingLogin {
    code_verifier: String,
    nonce: String,
    invite: Option<String>,
    next: Option<String>,
}

/// Paso 2: vuelta del proveedor. Verifica todo, encuentra o crea la cuenta y
/// abre sesión.
pub async fn finish(
    state: &AppState,
    oidc: &OidcClient,
    code: &str,
    login_state: &str,
    cookie_state: Option<&str>,
) -> AppResult<Finished> {
    // El `state` debe coincidir con la cookie de este navegador.
    if cookie_state != Some(login_state) {
        return Err(AppError::BadRequest("login session mismatch".into()));
    }
    // Se usa una sola vez y vence a los 10 minutos.
    let pending: PendingLogin = sqlx::query_as(
        "DELETE FROM oidc_logins WHERE state_hash = $1 AND created_at > now() - interval '10 minutes'
         RETURNING code_verifier, nonce, invite, next",
    )
    .bind(hash_token(login_state))
    .fetch_optional(&state.db)
    .await?
    .ok_or_else(|| AppError::BadRequest("login expired, try again".into()))?;
    sqlx::query("DELETE FROM oidc_logins WHERE created_at <= now() - interval '10 minutes'")
        .execute(&state.db)
        .await?;

    #[derive(Deserialize)]
    struct TokenResponse {
        id_token: String,
    }
    let discovery = oidc.discovery(&state.http).await?;
    let tokens: TokenResponse = state
        .http
        .post(&discovery.token_endpoint)
        .basic_auth(&oidc.config.client_id, Some(&oidc.config.client_secret))
        .form(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", oidc.config.redirect_url.as_str()),
            ("code_verifier", pending.code_verifier.as_str()),
        ])
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| AppError::BadRequest(format!("the provider rejected the login: {e}")))?
        .json()
        .await
        .map_err(|e| internal(format!("invalid token response: {e}")))?;

    let kid = token_kid(&tokens.id_token);
    let keys = oidc.keys(&state.http, kid.as_deref()).await?;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let claims = verify_id_token(
        &tokens.id_token,
        &keys,
        &oidc.config.issuer,
        &oidc.config.client_id,
        &pending.nonce,
        now,
    )
    .map_err(|e| AppError::BadRequest(format!("invalid id_token: {e}")))?;

    let email = verified_email(&claims)?;
    let name = claims
        .name
        .clone()
        .or(claims.preferred_username.clone())
        .unwrap_or_else(|| email.split('@').next().unwrap_or_default().to_string());
    let subject = format!("{}#{}", claims.iss, claims.sub);

    let user = find_or_create_user(
        state,
        oidc,
        &subject,
        &email,
        &name,
        pending.invite.is_some(),
    )
    .await?;
    let mut redirect = safe_next(pending.next.as_deref());
    if let Some(invite) = pending.invite {
        let org = invites::accept(state, &user, &invite).await?;
        redirect = format!("/orgs/{org}");
    }
    Ok(Finished {
        session: auth::start_session(state, user).await?,
        redirect,
    })
}

fn token_kid(token: &str) -> Option<String> {
    let header = URL_SAFE_NO_PAD.decode(token.split('.').next()?).ok()?;
    serde_json::from_slice::<serde_json::Value>(&header)
        .ok()?
        .get("kid")?
        .as_str()
        .map(String::from)
}

/// El correo de quien entra, solo si el proveedor confirma que lo verificó.
/// Si no lo confirma, cualquiera podría escribir el correo de otra persona (por
/// ejemplo el del administrador) y entrar a su cuenta.
fn verified_email(claims: &Claims) -> AppResult<String> {
    if claims.sub.is_empty() {
        return Err(AppError::BadRequest(
            "the provider did not identify the user".into(),
        ));
    }
    let email = claims
        .email
        .as_deref()
        .map(str::to_lowercase)
        .ok_or_else(|| AppError::BadRequest("the provider did not share an email".into()))?;
    if claims.email_verified != Some(true) {
        return Err(AppError::BadRequest(
            "the provider did not verify the email".into(),
        ));
    }
    Ok(email)
}

/// Cuenta de quien entra:
/// 1. la unida a esta identidad del proveedor;
/// 2. si no hay, la que tenga ese correo, y se une a esta identidad (si ya
///    estaba unida a otra, se rechaza);
/// 3. si no hay, una nueva, solo con invitación o con un dominio permitido.
async fn find_or_create_user(
    state: &AppState,
    oidc: &OidcClient,
    subject: &str,
    email: &str,
    name: &str,
    has_invite: bool,
) -> AppResult<User> {
    if let Some(user) = users::find_by_oidc_subject(&state.db, subject).await? {
        return Ok(user);
    }
    if let Some((user, linked)) = users::find_for_oidc(&state.db, email).await? {
        if linked.is_some() {
            // Otra identidad del proveedor ya es dueña de esta cuenta.
            return Err(AppError::Forbidden);
        }
        users::set_oidc_subject(&state.db, user.id, subject).await?;
        return Ok(user);
    }
    let domain = email.rsplit('@').next().unwrap_or_default();
    let allowed = oidc.config.allowed_domains.iter().any(|d| d == domain);
    if !has_invite && !allowed {
        return Err(AppError::Forbidden);
    }
    let mut tx = state.db.begin().await?;
    let created = users::insert(&mut *tx, email, name, NO_PASSWORD, false).await?;
    users::set_oidc_subject(&mut *tx, created.id, subject).await?;
    tx.commit().await?;
    Ok(User {
        id: created.id,
        email: created.email,
        name: created.name,
        is_admin: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::rand::SystemRandom;
    use ring::signature::{KeyPair, RSA_PKCS1_SHA256, RsaKeyPair};

    const ISSUER: &str = "https://login.example.com";
    const NOW: i64 = 1_800_000_000;

    /// Clave RSA de prueba, generada en memoria al correr los tests (una vez).
    /// No se guarda ninguna clave privada en el repositorio.
    fn key() -> RsaKeyPair {
        use rsa::pkcs8::EncodePrivateKey;
        static DER: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        let der = DER.get_or_init(|| {
            rsa::RsaPrivateKey::new(&mut rand_core_06::OsRng, 2048)
                .expect("generate RSA key")
                .to_pkcs8_der()
                .expect("encode key")
                .as_bytes()
                .to_vec()
        });
        RsaKeyPair::from_pkcs8(der).unwrap()
    }

    fn jwk(key: &RsaKeyPair, kid: &str) -> Jwk {
        let public = key.public_key();
        let components: RsaPublicKeyComponents<Vec<u8>> = public.into();
        Jwk {
            kid: Some(kid.into()),
            kty: "RSA".into(),
            n: Some(URL_SAFE_NO_PAD.encode(&components.n)),
            e: Some(URL_SAFE_NO_PAD.encode(&components.e)),
        }
    }

    fn token(key: &RsaKeyPair, header: serde_json::Value, claims: serde_json::Value) -> String {
        let h = URL_SAFE_NO_PAD.encode(header.to_string());
        let c = URL_SAFE_NO_PAD.encode(claims.to_string());
        let input = format!("{h}.{c}");
        let mut sig = vec![0; key.public().modulus_len()];
        key.sign(
            &RSA_PKCS1_SHA256,
            &SystemRandom::new(),
            input.as_bytes(),
            &mut sig,
        )
        .unwrap();
        format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig))
    }

    fn claims() -> serde_json::Value {
        serde_json::json!({
            "iss": ISSUER, "aud": "paas", "exp": NOW + 300, "nonce": "n1",
            "email": "Maria@UCT.cl", "email_verified": true, "name": "María"
        })
    }

    fn header() -> serde_json::Value {
        serde_json::json!({ "alg": "RS256", "kid": "k1" })
    }

    #[test]
    fn accepts_a_valid_id_token() {
        let k = key();
        let t = token(&k, header(), claims());
        let c = verify_id_token(&t, &[jwk(&k, "k1")], ISSUER, "paas", "n1", NOW).unwrap();
        assert_eq!(c.email.as_deref(), Some("Maria@UCT.cl"));
        assert_eq!(c.name.as_deref(), Some("María"));
    }

    #[test]
    fn rejects_tampered_or_misdirected_tokens() {
        let k = key();
        let keys = [jwk(&k, "k1")];
        let check = |t: &str, nonce: &str| verify_id_token(t, &keys, ISSUER, "paas", nonce, NOW);

        // Cambiar el contenido invalida la firma.
        let good = token(&k, header(), claims());
        let mut parts: Vec<&str> = good.split('.').collect();
        let forged = URL_SAFE_NO_PAD.encode(claims().to_string().replace("Maria", "Admin"));
        parts[1] = &forged;
        assert_eq!(
            check(&parts.join("."), "n1").unwrap_err(),
            "invalid signature"
        );

        let with = |field: &str, value: serde_json::Value| {
            let mut c = claims();
            c[field] = value;
            token(&k, header(), c)
        };
        assert_eq!(
            check(&with("iss", "https://evil.example".into()), "n1").unwrap_err(),
            "wrong issuer"
        );
        assert_eq!(
            check(&with("aud", "otra-app".into()), "n1").unwrap_err(),
            "token is for another client"
        );
        assert_eq!(
            check(&with("exp", (NOW - 3600).into()), "n1").unwrap_err(),
            "token expired"
        );
        assert_eq!(check(&good, "otro-nonce").unwrap_err(), "nonce mismatch");
        // Audiencia como lista también vale.
        assert!(check(&with("aud", serde_json::json!(["x", "paas"])), "n1").is_ok());
    }

    #[test]
    fn rejects_alg_none_and_unknown_keys() {
        let k = key();
        let keys = [jwk(&k, "k1")];
        let none = token(&k, serde_json::json!({ "alg": "none" }), claims());
        assert!(
            verify_id_token(&none, &keys, ISSUER, "paas", "n1", NOW)
                .unwrap_err()
                .contains("unsupported")
        );
        let other_kid = token(
            &k,
            serde_json::json!({ "alg": "RS256", "kid": "k2" }),
            claims(),
        );
        assert_eq!(
            verify_id_token(&other_kid, &keys, ISSUER, "paas", "n1", NOW).unwrap_err(),
            "signing key not found"
        );
    }

    #[test]
    fn pkce_matches_rfc7636_example() {
        // Ejemplo del RFC 7636, apéndice B.
        assert_eq!(
            pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn only_verified_emails_get_in() {
        let claims = |verified: Option<bool>, sub: &str| Claims {
            iss: ISSUER.into(),
            sub: sub.into(),
            aud: serde_json::json!("paas"),
            exp: NOW,
            nonce: None,
            email: Some("Admin@Example.com".into()),
            email_verified: verified,
            name: None,
            preferred_username: None,
        };
        assert_eq!(
            verified_email(&claims(Some(true), "123")).unwrap(),
            "admin@example.com"
        );
        // Sin el dato de verificación no basta: así se tomaría una cuenta ajena.
        assert!(verified_email(&claims(None, "123")).is_err());
        assert!(verified_email(&claims(Some(false), "123")).is_err());
        assert!(verified_email(&claims(Some(true), "")).is_err());
    }

    #[test]
    fn next_must_be_a_local_path() {
        assert_eq!(safe_next(Some("/orgs/acme")), "/orgs/acme");
        for bad in [
            "https://evil.com",
            "//evil.com",
            "/\\evil.com",
            "orgs",
            // Los navegadores borran tabulaciones y saltos: quedaría "//evil.com".
            "/\t/evil.com",
            "/\n/evil.com",
            "/ /evil.com",
        ] {
            assert_eq!(safe_next(Some(bad)), "/", "{bad}");
        }
        assert_eq!(safe_next(None), "/");
    }
}
