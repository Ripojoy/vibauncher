//! Ely.by authentication (Yggdrasil) and authlib-injector management.
//!
//! Login is performed against `https://authserver.ely.by` with a login/email and
//! password (never stored). In-game skins are provided by launching the game
//! with `-javaagent:<authlib-injector.jar>=ely.by`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::auth::{self, AuthOutcome};
use crate::models::{LaunchSession, Session};

pub const ELY_AUTH_FILE_NAME: &str = "ely-auth.json";
pub const ELY_PROVIDER: &str = "elyby";

const AUTH_URL: &str = "https://authserver.ely.by/auth/authenticate";
const REFRESH_URL: &str = "https://authserver.ely.by/auth/refresh";
const INVALIDATE_URL: &str = "https://authserver.ely.by/auth/invalidate";

/// Pinned authlib-injector build 56 / 1.2.8 (from artifact/latest.json).
pub const INJECTOR_SHA256: &str =
    "9c7f4343e6c82034958ffb48c14a2cb0c85928be7283103ce17da00c6d5a7b10";
pub const INJECTOR_FILE_NAME: &str = "authlib-injector-1.2.8.jar";
const INJECTOR_URL: &str =
    "https://authlib-injector.yushi.moe/artifact/56/authlib-injector-1.2.8.jar";
const INJECTOR_MIRROR_URL: &str =
    "https://bmclapi2.bangbang93.com/mirrors/authlib-injector/artifact/56/authlib-injector-1.2.8.jar";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredEly {
    pub client_token: String,
    pub access_token: String,
    pub uuid: String,
    pub username: String,
    #[serde(default)]
    pub saved_at: Option<String>,
}

impl StoredEly {
    /// Expiry of the JWT access token in unix ms (0 when it cannot be parsed).
    pub fn expires_at_ms(&self) -> u64 {
        jwt_exp_ms(&self.access_token).unwrap_or(0)
    }
}

/// Result of a login attempt, mapped to a status string for the UI.
#[derive(Debug)]
pub enum ElyLoginOutcome {
    Success(AuthOutcome),
    TwoFactorRequired,
    InvalidTwoFactor,
    InvalidCredentials(String),
    NetworkError(String),
    Error(String),
}

/// Result of refreshing a stored Ely.by session.
#[derive(Debug)]
pub enum RefreshOutcome {
    Success(AuthOutcome),
    /// Token was rejected by Ely.by — the user has to log in again.
    Rejected(String),
    /// Network/server problem: the existing token may still be usable.
    Transient(String),
    /// No saved Ely.by session at all.
    Missing,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ElyAuthResponse {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    client_token: Option<String>,
    #[serde(default)]
    selected_profile: Option<ElyProfile>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_message: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct ElyProfile {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ElyFailure {
    TwoFactorRequired,
    InvalidTwoFactor,
    InvalidCredentials,
    Server(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RefreshFailure {
    Rejected(String),
    Transient(String),
}

pub fn ely_auth_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(ELY_AUTH_FILE_NAME)
}

pub fn load_saved(data_dir: &Path) -> Option<StoredEly> {
    let raw = fs::read_to_string(ely_auth_file_path(data_dir)).ok()?;
    let parsed: StoredEly = serde_json::from_str(&raw).ok()?;
    if parsed.access_token.trim().is_empty()
        || parsed.client_token.trim().is_empty()
        || parsed.uuid.trim().is_empty()
        || parsed.username.trim().is_empty()
    {
        return None;
    }
    Some(parsed)
}

pub fn has_saved(data_dir: &Path) -> bool {
    load_saved(data_dir).is_some()
}

pub fn save_stored(data_dir: &Path, stored: &StoredEly) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Не удалось создать папку данных {}: {e}", data_dir.display()))?;
    let json = serde_json::to_string_pretty(stored)
        .map_err(|e| format!("Ошибка сериализации данных входа: {e}"))?;
    let path = ely_auth_file_path(data_dir);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("Не удалось сохранить сессию Ely.by: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("Не удалось сохранить сессию Ely.by: {e}"))?;
    Ok(())
}

fn save_outcome(data_dir: &Path, outcome: &AuthOutcome) -> Result<(), String> {
    let stored = StoredEly {
        client_token: outcome.launch.client_id.clone(),
        access_token: outcome.launch.access_token.clone(),
        uuid: outcome.launch.uuid.clone(),
        username: outcome.launch.username.clone(),
        saved_at: Some(format!("{}", auth::now_ms() / 1000)),
    };
    save_stored(data_dir, &stored)
}

/// Removes the saved Ely.by session file only.
pub fn clear_auth(data_dir: &Path) {
    let _ = fs::remove_file(ely_auth_file_path(data_dir));
}

static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(0);

fn new_client_token() -> String {
    use md5::{Digest as _, Md5};
    let seed = format!(
        "{}-{}-{}",
        auth::now_ms(),
        std::process::id(),
        TOKEN_COUNTER.fetch_add(1, Ordering::SeqCst)
    );
    let digest = Md5::digest(seed.as_bytes());
    let h = hex::encode(digest);
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// Extracts the `exp` claim (seconds -> unix ms) from a JWT. The signature is
/// not verified here; the token is opaque and only checked by Ely.by.
pub fn jwt_exp_ms(token: &str) -> Option<u64> {
    let payload = token.split('.').nth(1)?;
    let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let bytes = engine
        .decode(payload)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload))
        .ok()?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let exp = value.get("exp")?.as_u64()?;
    Some(exp.saturating_mul(1000))
}

fn network_message(err: &reqwest::Error) -> String {
    format!("Не удалось связаться с Ely.by. Проверьте подключение к интернету. ({err})")
}

fn is_two_factor_message(message: &str) -> bool {
    let m = message.to_lowercase();
    m.contains("two factor")
        || m.contains("two-factor")
        || m.contains("twofactor")
        || m.contains("2fa")
        || m.contains("двухфактор")
}

fn is_invalid_credentials_message(message: &str) -> bool {
    let m = message.to_lowercase();
    m.contains("invalid credentials") || m.contains("invalid email or password")
}

fn classify_failure(status: u16, message: &str, error_code: Option<&str>, used_2fa: bool) -> ElyFailure {
    if is_two_factor_message(message) {
        return if used_2fa {
            ElyFailure::InvalidTwoFactor
        } else {
            ElyFailure::TwoFactorRequired
        };
    }
    if is_invalid_credentials_message(message) {
        return if used_2fa {
            ElyFailure::InvalidTwoFactor
        } else {
            ElyFailure::InvalidCredentials
        };
    }
    let auth_error = matches!(
        error_code,
        Some("ForbiddenOperationException") | Some("IllegalArgumentException")
    );
    if status == 401 || status == 403 || auth_error {
        return if used_2fa {
            ElyFailure::InvalidTwoFactor
        } else {
            ElyFailure::InvalidCredentials
        };
    }
    let text = if message.trim().is_empty() {
        format!("Сервер Ely.by ответил ошибкой (HTTP {status}).")
    } else {
        format!("Ely.by: {}", message.trim())
    };
    ElyFailure::Server(text)
}

/// Parses an `/auth/authenticate` response. Pure for unit tests.
fn parse_auth_response(status: u16, body: &str, used_2fa: bool) -> Result<ElyAuthResponse, ElyFailure> {
    let success = (200..300).contains(&status);
    let parsed: ElyAuthResponse = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(_) => {
            return Err(if success {
                ElyFailure::Server(format!("Ошибка разбора ответа Ely.by (HTTP {status})."))
            } else {
                ElyFailure::Server(format!("Сервер Ely.by ответил ошибкой (HTTP {status})."))
            });
        }
    };
    if success && !parsed.access_token.trim().is_empty() {
        let has_profile = parsed
            .selected_profile
            .as_ref()
            .map(|p| !p.id.trim().is_empty() && !p.name.trim().is_empty())
            .unwrap_or(false);
        if !has_profile {
            return Err(ElyFailure::Server(
                "Ely.by не вернул профиль игрока.".to_string(),
            ));
        }
        return Ok(parsed);
    }
    if success {
        return Err(ElyFailure::Server(
            "Ely.by не вернул профиль игрока.".to_string(),
        ));
    }
    let message = parsed
        .error_message
        .clone()
        .or(parsed.error.clone())
        .unwrap_or_default();
    Err(classify_failure(
        status,
        &message,
        parsed.error.as_deref(),
        used_2fa,
    ))
}

fn parse_refresh_response(status: u16, body: &str) -> Result<ElyAuthResponse, RefreshFailure> {
    let success = (200..300).contains(&status);
    let parsed: ElyAuthResponse = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(_) => {
            return Err(RefreshFailure::Transient(format!(
                "Ely.by вернул некорректный ответ (HTTP {status})."
            )));
        }
    };
    if success && !parsed.access_token.trim().is_empty() {
        return Ok(parsed);
    }
    let error = parsed.error.as_deref();
    let message = parsed.error_message.unwrap_or_default();
    let rejected = status == 401
        || status == 403
        || matches!(
            error,
            Some("ForbiddenOperationException") | Some("IllegalArgumentException")
        );
    if rejected {
        Err(RefreshFailure::Rejected(
            "Сессия Ely.by устарела. Войдите заново.".to_string(),
        ))
    } else {
        Err(RefreshFailure::Transient(if message.trim().is_empty() {
            format!("Сервер Ely.by ответил ошибкой (HTTP {status}).")
        } else {
            format!("Ely.by: {}", message.trim())
        }))
    }
}

fn outcome_from_response(resp: &ElyAuthResponse, client_token: &str) -> AuthOutcome {
    let profile = resp.selected_profile.as_ref();
    let uuid = profile
        .map(|p| p.id.trim().to_string())
        .unwrap_or_default();
    let username = profile
        .map(|p| p.name.trim().to_string())
        .unwrap_or_default();
    let access_token = resp.access_token.trim().to_string();
    let client_token = resp
        .client_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| client_token.to_string());
    let expires_at_ms =
        jwt_exp_ms(&access_token).unwrap_or_else(|| auth::now_ms() + 24 * 60 * 60 * 1000);
    AuthOutcome {
        session: Session {
            logged_in: true,
            username: Some(username.clone()),
            uuid: Some(uuid.clone()),
            demo: false,
            offline: false,
            provider: ELY_PROVIDER.to_string(),
            error: None,
        },
        launch: LaunchSession {
            username,
            uuid,
            access_token,
            client_id: client_token,
            xuid: "0".to_string(),
            user_type: "mojang".to_string(),
            demo: false,
            provider: ELY_PROVIDER.to_string(),
            expires_at_ms,
        },
    }
}

/// Builds a launch session from a saved Ely.by token without any network call.
pub fn outcome_from_stored(stored: &StoredEly) -> AuthOutcome {
    AuthOutcome {
        session: Session {
            logged_in: true,
            username: Some(stored.username.clone()),
            uuid: Some(stored.uuid.clone()),
            demo: false,
            offline: false,
            provider: ELY_PROVIDER.to_string(),
            error: None,
        },
        launch: LaunchSession {
            username: stored.username.clone(),
            uuid: stored.uuid.clone(),
            access_token: stored.access_token.clone(),
            client_id: stored.client_token.clone(),
            xuid: "0".to_string(),
            user_type: "mojang".to_string(),
            demo: false,
            provider: ELY_PROVIDER.to_string(),
            expires_at_ms: stored.expires_at_ms(),
        },
    }
}

/// Logs in to Ely.by. When the account is protected with 2FA the first attempt
/// returns `TwoFactorRequired`; the caller repeats the call with the code.
pub async fn authenticate(
    client: &Client,
    data_dir: &Path,
    username: &str,
    password: &str,
    two_factor_code: Option<&str>,
) -> ElyLoginOutcome {
    let username = username.trim();
    if username.is_empty() || password.is_empty() {
        return ElyLoginOutcome::InvalidCredentials(
            "Введите логин (или почту) и пароль Ely.by.".to_string(),
        );
    }
    let code = two_factor_code.map(str::trim).filter(|c| !c.is_empty());
    let password_value = match code {
        Some(code) => format!("{password}:{code}"),
        None => password.to_string(),
    };
    let client_token = load_saved(data_dir)
        .map(|s| s.client_token)
        .unwrap_or_else(new_client_token);

    let resp = match client
        .post(AUTH_URL)
        .json(&serde_json::json!({
            "username": username,
            "password": password_value,
            "clientToken": client_token,
            "requestUser": true
        }))
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(err) => return ElyLoginOutcome::NetworkError(network_message(&err)),
    };
    let status = resp.status().as_u16();
    let body = match resp.text().await {
        Ok(body) => body,
        Err(err) => return ElyLoginOutcome::NetworkError(network_message(&err)),
    };

    match parse_auth_response(status, &body, code.is_some()) {
        Ok(parsed) => {
            let outcome = outcome_from_response(&parsed, &client_token);
            if let Err(err) = save_outcome(data_dir, &outcome) {
                return ElyLoginOutcome::Error(err);
            }
            ElyLoginOutcome::Success(outcome)
        }
        Err(ElyFailure::TwoFactorRequired) => ElyLoginOutcome::TwoFactorRequired,
        Err(ElyFailure::InvalidTwoFactor) => ElyLoginOutcome::InvalidTwoFactor,
        Err(ElyFailure::InvalidCredentials) => ElyLoginOutcome::InvalidCredentials(
            "Неверный логин/почта или пароль Ely.by.".to_string(),
        ),
        Err(ElyFailure::Server(msg)) => ElyLoginOutcome::Error(msg),
    }
}

/// Refreshes the stored Ely.by access token.
pub async fn refresh_session(client: &Client, data_dir: &Path) -> RefreshOutcome {
    let Some(saved) = load_saved(data_dir) else {
        return RefreshOutcome::Missing;
    };
    let resp = match client
        .post(REFRESH_URL)
        .json(&serde_json::json!({
            "accessToken": saved.access_token,
            "clientToken": saved.client_token,
            "requestUser": true
        }))
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(err) => return RefreshOutcome::Transient(network_message(&err)),
    };
    let status = resp.status().as_u16();
    let body = match resp.text().await {
        Ok(body) => body,
        Err(err) => return RefreshOutcome::Transient(network_message(&err)),
    };
    match parse_refresh_response(status, &body) {
        Ok(parsed) => {
            let mut next = saved.clone();
            next.access_token = parsed.access_token.trim().to_string();
            if let Some(ct) = parsed
                .client_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                next.client_token = ct.to_string();
            }
            if let Some(profile) = parsed.selected_profile.as_ref() {
                if !profile.id.trim().is_empty() {
                    next.uuid = profile.id.trim().to_string();
                }
                if !profile.name.trim().is_empty() {
                    next.username = profile.name.trim().to_string();
                }
            }
            next.saved_at = Some(format!("{}", auth::now_ms() / 1000));
            if let Err(err) = save_stored(data_dir, &next) {
                return RefreshOutcome::Transient(err);
            }
            RefreshOutcome::Success(outcome_from_stored(&next))
        }
        Err(RefreshFailure::Rejected(msg)) => RefreshOutcome::Rejected(msg),
        Err(RefreshFailure::Transient(msg)) => RefreshOutcome::Transient(msg),
    }
}

/// Best-effort token invalidation on logout.
pub async fn invalidate(client: &Client, access_token: &str, client_token: &str) {
    let _ = client
        .post(INVALIDATE_URL)
        .json(&serde_json::json!({
            "accessToken": access_token,
            "clientToken": client_token
        }))
        .send()
        .await;
}

// ---------------------------------------------------------------------------
// authlib-injector
// ---------------------------------------------------------------------------

pub fn injector_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("authlib-injector")
}

pub fn injector_path(data_dir: &Path) -> PathBuf {
    injector_dir(data_dir).join(INJECTOR_FILE_NAME)
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

pub fn injector_is_valid(path: &Path) -> bool {
    match fs::read(path) {
        Ok(bytes) => sha256_hex(&bytes).eq_ignore_ascii_case(INJECTOR_SHA256),
        Err(_) => false,
    }
}

async fn download_injector(client: &Client, url: &str, dest: &Path) -> Result<(), String> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("сетевая ошибка: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("ошибка загрузки: {e}"))?;
    let digest = sha256_hex(&bytes);
    if !digest.eq_ignore_ascii_case(INJECTOR_SHA256) {
        return Err(format!("контрольная сумма не совпала ({digest})"));
    }
    let tmp = dest.with_extension("jar.tmp");
    fs::write(&tmp, &bytes).map_err(|e| format!("ошибка записи: {e}"))?;
    if let Err(err) = fs::rename(&tmp, dest) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("ошибка сохранения: {err}"));
    }
    Ok(())
}

/// Returns a verified path to authlib-injector, downloading the pinned build
/// into the app data folder when it is missing or corrupted.
pub async fn ensure_injector(client: &Client, data_dir: &Path) -> Result<PathBuf, String> {
    let path = injector_path(data_dir);
    if path.is_file() && injector_is_valid(&path) {
        return Ok(path);
    }
    let dir = injector_dir(data_dir);
    fs::create_dir_all(&dir)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", dir.display()))?;
    let _ = fs::remove_file(&path);
    let mut last_err = String::new();
    for url in [INJECTOR_URL, INJECTOR_MIRROR_URL] {
        match download_injector(client, url, &path).await {
            Ok(()) => return Ok(path),
            Err(err) => {
                last_err = err;
                let _ = fs::remove_file(&path);
            }
        }
    }
    Err(format!(
        "Не удалось скачать authlib-injector: {last_err}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-ely-{tag}-{}-{}-{}",
            std::process::id(),
            auth::now_ms(),
            n
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn fake_jwt(exp: u64) -> String {
        let engine = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let payload = engine.encode(format!("{{\"exp\":{exp}}}"));
        format!("eyJhbGciOiJIUzI1NiJ9.{payload}.signature")
    }

    fn auth_body(exp: u64) -> String {
        format!(
            r#"{{"accessToken":"{}","clientToken":"ct-1","selectedProfile":{{"id":"0123456789abcdef0123456789abcdef","name":"ElyPlayer"}},
            "availableProfiles":[{{"id":"0123456789abcdef0123456789abcdef","name":"ElyPlayer"}}]}}"#,
            fake_jwt(exp)
        )
    }

    #[test]
    fn jwt_exp_is_extracted() {
        let token = fake_jwt(1_700_000_000);
        assert_eq!(jwt_exp_ms(&token), Some(1_700_000_000_000));
        assert_eq!(jwt_exp_ms("not-a-jwt"), None);
        assert_eq!(jwt_exp_ms("a.!!!.c"), None);
    }

    #[test]
    fn auth_success_is_parsed() {
        let exp = 1_900_000_000;
        let parsed = parse_auth_response(200, &auth_body(exp), false).expect("valid answer");
        assert_eq!(parsed.access_token, fake_jwt(exp));
        let outcome = outcome_from_response(&parsed, "fallback");
        assert!(outcome.session.logged_in);
        assert_eq!(outcome.session.provider, "elyby");
        assert_eq!(outcome.session.username.as_deref(), Some("ElyPlayer"));
        assert_eq!(
            outcome.session.uuid.as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert_eq!(outcome.launch.provider, "elyby");
        assert_eq!(outcome.launch.user_type, "mojang");
        assert_eq!(outcome.launch.client_id, "ct-1");
        assert_eq!(outcome.launch.expires_at_ms, exp * 1000);
        assert!(!outcome.session.offline);
    }

    #[test]
    fn auth_2fa_required_is_detected() {
        let body = r#"{"error":"ForbiddenOperationException","errorMessage":"Account protected with two factor auth."}"#;
        assert_eq!(
            parse_auth_response(401, body, false).err(),
            Some(ElyFailure::TwoFactorRequired)
        );
        assert_eq!(
            parse_auth_response(401, body, true).err(),
            Some(ElyFailure::InvalidTwoFactor)
        );
    }

    #[test]
    fn auth_invalid_credentials_and_wrong_2fa() {
        let body = r#"{"error":"ForbiddenOperationException","errorMessage":"Invalid credentials. Invalid email or password."}"#;
        assert_eq!(
            parse_auth_response(401, body, false).err(),
            Some(ElyFailure::InvalidCredentials)
        );
        assert_eq!(
            parse_auth_response(401, body, true).err(),
            Some(ElyFailure::InvalidTwoFactor)
        );
        // Even a non-401 code with ForbiddenOperationException is a credentials failure.
        assert_eq!(
            parse_auth_response(400, body, false).err(),
            Some(ElyFailure::InvalidCredentials)
        );
    }

    #[test]
    fn auth_server_and_broken_answers() {
        match parse_auth_response(502, "<html>Bad Gateway</html>", false) {
            Err(ElyFailure::Server(msg)) => assert!(msg.contains("HTTP 502"), "{msg}"),
            other => panic!("unexpected {other:?}"),
        }
        match parse_auth_response(200, "{}", false) {
            Err(ElyFailure::Server(msg)) => assert!(msg.contains("профиль"), "{msg}"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn refresh_success_rejected_and_transient() {
        let exp = 1_900_000_100;
        let body = format!(
            r#"{{"accessToken":"{}","clientToken":"ct-2","selectedProfile":{{"id":"u","name":"NewName"}}}}"#,
            fake_jwt(exp)
        );
        let parsed = parse_refresh_response(200, &body).expect("refresh ok");
        assert_eq!(parsed.client_token.as_deref(), Some("ct-2"));
        assert_eq!(jwt_exp_ms(&parsed.access_token), Some(exp * 1000));

        let body = r#"{"error":"ForbiddenOperationException","errorMessage":"Invalid token"}"#;
        assert_eq!(
            parse_refresh_response(401, body).err(),
            Some(RefreshFailure::Rejected(
                "Сессия Ely.by устарела. Войдите заново.".to_string()
            ))
        );
        match parse_refresh_response(503, "Service Unavailable") {
            Err(RefreshFailure::Transient(_)) => {}
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn stored_session_roundtrip_and_validation() {
        let dir = temp_dir("stored");
        assert!(load_saved(&dir).is_none());

        let stored = StoredEly {
            client_token: "ct".to_string(),
            access_token: fake_jwt(1_900_000_000),
            uuid: "uuid-1".to_string(),
            username: "Alex".to_string(),
            saved_at: Some("1".to_string()),
        };
        save_stored(&dir, &stored).expect("save ely");
        let loaded = load_saved(&dir).expect("load ely");
        assert_eq!(loaded.username, "Alex");
        assert_eq!(loaded.uuid, "uuid-1");
        assert_eq!(loaded.expires_at_ms(), 1_900_000_000_000);
        let outcome = outcome_from_stored(&loaded);
        assert_eq!(outcome.launch.expires_at_ms, 1_900_000_000_000);
        assert_eq!(outcome.session.provider, "elyby");

        clear_auth(&dir);
        assert!(load_saved(&dir).is_none());

        let path = ely_auth_file_path(&dir);
        for raw in [
            "not json",
            r#"{"clientToken":"","accessToken":"a","uuid":"u","username":"n"}"#,
            r#"{"clientToken":"c","accessToken":" ","uuid":"u","username":"n"}"#,
            r#"{"clientToken":"c","accessToken":"a","uuid":"","username":"n"}"#,
            r#"{"clientToken":"c","accessToken":"a","uuid":"u","username":""}"#,
        ] {
            fs::write(&path, raw).expect("write invalid");
            assert!(load_saved(&dir).is_none(), "must reject {raw}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn client_tokens_are_unique() {
        let a = new_client_token();
        let b = new_client_token();
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
    }

    #[test]
    fn sha256_matches_known_vector_and_injector_check() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let dir = temp_dir("injector");
        let path = injector_path(&dir);
        fs::create_dir_all(injector_dir(&dir)).unwrap();
        fs::write(&path, b"not a jar").unwrap();
        assert!(!injector_is_valid(&path));
        fs::remove_file(&path).unwrap();
        assert!(!injector_is_valid(&path));
        let _ = fs::remove_dir_all(&dir);
    }
}
