use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::models::{LaunchSession, Session};

pub const MS_CLIENT_ID: &str = "00000000402b5328";
pub const MS_REDIRECT_URI: &str = "https://login.live.com/oauth20_desktop.srf";
const MS_AUTHORIZE_URL: &str = "https://login.live.com/oauth20_authorize.srf";
const MS_TOKEN_URL: &str = "https://login.live.com/oauth20_token.srf";
const XBL_AUTH_URL: &str = "https://user.auth.xboxlive.com/user/authenticate";
const XSTS_AUTH_URL: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const MC_LOGIN_URL: &str = "https://api.minecraftservices.com/authentication/login_with_xbox";
const MC_PROFILE_URL: &str = "https://api.minecraftservices.com/minecraft/profile";

const AUTH_FILE_NAME: &str = "microsoft-auth.json";
const OFFLINE_AUTH_FILE_NAME: &str = "offline-auth.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredAuth {
    #[serde(alias = "save")]
    pub refresh_token: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub uuid: Option<String>,
    #[serde(default)]
    pub saved_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AuthOutcome {
    pub session: Session,
    pub launch: LaunchSession,
}

/// Saved offline ("пиратка") session: survives launcher restarts.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredOffline {
    pub username: String,
    pub uuid: String,
    #[serde(default)]
    pub saved_at: Option<String>,
}

pub fn auth_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(AUTH_FILE_NAME)
}

pub fn offline_auth_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(OFFLINE_AUTH_FILE_NAME)
}

fn write_json_atomic(path: &Path, json: &str, error: &str) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("{error}: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("{error}: {e}"))?;
    Ok(())
}

fn parse_saved_file(path: &Path) -> Option<StoredAuth> {
    let raw = fs::read_to_string(path).ok()?;
    let parsed: StoredAuth = serde_json::from_str(&raw).ok()?;
    if parsed.refresh_token.is_empty() {
        None
    } else {
        Some(parsed)
    }
}

pub fn load_saved(data_dir: &Path) -> Option<StoredAuth> {
    let own = auth_file_path(data_dir);
    if own.is_file() {
        return parse_saved_file(&own);
    }
    None
}

pub fn save_auth(data_dir: &Path, stored: &StoredAuth) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Не удалось создать папку данных {}: {e}", data_dir.display()))?;
    let json = serde_json::to_string_pretty(stored)
        .map_err(|e| format!("Ошибка сериализации данных входа: {e}"))?;
    let path = auth_file_path(data_dir);
    write_json_atomic(&path, &json, "Не удалось сохранить сессию")?;
    Ok(())
}

/// Removes the saved Microsoft session file only.
pub fn clear_ms_auth(data_dir: &Path) {
    let _ = fs::remove_file(auth_file_path(data_dir));
}

/// Removes the saved offline session file only.
pub fn clear_offline_auth(data_dir: &Path) {
    let _ = fs::remove_file(offline_auth_file_path(data_dir));
}

/// Persists an offline session so it is restored after a launcher restart.
pub fn save_offline_auth(data_dir: &Path, username: &str, uuid: &str) -> Result<(), String> {
    let username = username.trim();
    if username.is_empty() || username.chars().count() > 16 || uuid.trim().is_empty() {
        return Err("Некорректные данные офлайн-аккаунта.".to_string());
    }
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Не удалось создать папку данных {}: {e}", data_dir.display()))?;
    let stored = StoredOffline {
        username: username.to_string(),
        uuid: uuid.trim().to_string(),
        saved_at: Some(format!("{}", now_ms() / 1000)),
    };
    let json = serde_json::to_string_pretty(&stored)
        .map_err(|e| format!("Ошибка сериализации данных входа: {e}"))?;
    write_json_atomic(
        &offline_auth_file_path(data_dir),
        &json,
        "Не удалось сохранить офлайн-сессию",
    )
}

/// Loads the saved offline session; invalid or corrupt files are ignored.
pub fn load_offline_auth(data_dir: &Path) -> Option<StoredOffline> {
    let raw = fs::read_to_string(offline_auth_file_path(data_dir)).ok()?;
    let mut parsed: StoredOffline = serde_json::from_str(&raw).ok()?;
    parsed.username = parsed.username.trim().to_string();
    parsed.uuid = parsed.uuid.trim().to_string();
    if parsed.username.is_empty()
        || parsed.username.chars().count() > 16
        || parsed.uuid.is_empty()
    {
        return None;
    }
    Some(parsed)
}

/// Removes every saved session (Microsoft, offline and Ely.by).
pub fn logout(data_dir: &Path) {
    clear_ms_auth(data_dir);
    clear_offline_auth(data_dir);
    crate::ely::clear_auth(data_dir);
}

/// Generates a random-looking per-login OAuth `state` value. `sha2` is already
/// a dependency, so we avoid adding a separate RNG crate for this one token.
pub fn generate_oauth_state() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let counter = COUNTER.fetch_add(1, Ordering::SeqCst);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seed = format!("{now}:{}:{counter}", std::process::id());
    let mut hasher = Sha256::new();
    hasher.update(seed.as_bytes());
    hasher.update(b"vibauncher-oauth-state");
    hex::encode(hasher.finalize())
}

pub fn authorize_url(state: &str) -> String {
    format!(
        "{MS_AUTHORIZE_URL}?client_id={MS_CLIENT_ID}&response_type=code&redirect_uri=https%3A%2F%2Flogin.live.com%2Foauth20_desktop.srf&scope=XboxLive.signin%20offline_access&prompt=select_account&state={state}"
    )
}

/// Strict check that a URL is exactly the Microsoft OAuth redirect endpoint.
/// A plain string prefix check is unsafe: `...desktop.srf@evil.com` or
/// `...desktop.srf.evil.com` would also match it.
pub fn is_oauth_redirect(url: &tauri::Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("login.live.com")
        && url.port().is_none_or(|port| port == 443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/oauth20_desktop.srf"
}

/// Parses the OAuth redirect and verifies the CSRF `state` value.
pub fn parse_oauth_redirect(url: &tauri::Url, expected_state: &str) -> Result<String, String> {
    let mut code: Option<String> = None;
    let mut oauth_error: Option<String> = None;
    let mut oauth_desc: Option<String> = None;
    let mut state: Option<String> = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "code" => code = Some(value.into_owned()),
            "error" => oauth_error = Some(value.into_owned()),
            "error_description" => oauth_desc = Some(value.into_owned()),
            "state" => state = Some(value.into_owned()),
            _ => {}
        }
    }
    if expected_state.is_empty() || state.as_deref() != Some(expected_state) {
        return Err(
            "Не удалось подтвердить безопасность входа Microsoft (параметр state не совпал). Попробуйте войти ещё раз."
                .to_string(),
        );
    }
    if let Some(c) = code {
        if !c.is_empty() {
            return Ok(c);
        }
    }
    if let Some(err) = oauth_error {
        return Err(match oauth_desc {
            Some(desc) if !desc.is_empty() => format!("Microsoft OAuth error: {err} ({desc})"),
            _ => format!("Microsoft OAuth error: {err}"),
        });
    }
    Err("Не удалось получить код авторизации Microsoft.".to_string())
}

pub fn timeout_error() -> String {
    "Время ожидания входа истекло (5 минут). Попробуйте ещё раз.".to_string()
}

pub fn cancelled_error() -> String {
    "Вход отменён: окно браузера закрыто.".to_string()
}

fn error_text(code: &str, http_status: Option<u16>) -> String {
    let base = match code {
        "error.auth.microsoft" => "Microsoft не принял код входа. Сессия могла устареть — попробуйте войти ещё раз.",
        "error.auth.xboxLive" => "Не удалось войти в Xbox Live с этим Microsoft-аккаунтом.",
        "error.auth.xsts.userNotFound" => "У этого Microsoft-аккаунта нет Xbox-аккаунта. Создайте Xbox-профиль и попробуйте снова.",
        "error.auth.xsts.bannedCountry" => "Xbox Live недоступен для страны этого аккаунта.",
        "error.auth.xsts.child" => "Аккаунт детский (до 18 лет) и не может войти без взрослого в семейном аккаунте.",
        "error.auth.xsts" => "Не удалось получить XSTS-токен для Minecraft.",
        "error.auth.minecraft.login" => "Не удалось авторизоваться в Minecraft с этим Xbox-аккаунтом.",
        "error.auth.minecraft.profile" => "Не удалось получить профиль Minecraft. Вероятно, у аккаунта нет лицензии Minecraft Java Edition.",
        "error.auth.minecraft.entitlements" => "Не удалось проверить лицензию Minecraft для этого аккаунта.",
        "LOGIN_TIMEOUT" => "Время ожидания входа истекло (5 минут). Попробуйте ещё раз.",
        "error.gui.closed" => "Вход отменён: окно браузера закрыто.",
        other => return other.to_string(),
    };
    match http_status {
        Some(status) => format!("{base} (HTTP {status})"),
        None => base.to_string(),
    }
}

#[derive(Debug, Deserialize)]
struct MsTokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: String,
}

#[derive(Debug, Deserialize)]
struct XboxResponse {
    #[serde(rename = "Token", default)]
    token: String,
    #[serde(rename = "DisplayClaims", default)]
    display_claims: DisplayClaims,
    #[serde(rename = "XErr", default)]
    xerr: Option<i64>,
}

/// Parses an Xbox Live / XSTS response body. Pure so it can be unit-tested
/// without network access.
///
/// Order of checks mirrors what Xbox actually returns: an `XErr` error body
/// usually has no `Token` field and may come with a non-2xx status, so `XErr`
/// is inspected first, then the HTTP status, and finally the presence of the
/// token on success. `XErr: 0` means success.
fn parse_xbox_response(
    stage: &str,
    error_code: &'static str,
    status: u16,
    body: &str,
) -> Result<XboxResponse, String> {
    let is_success = (200..300).contains(&status);
    let parsed: XboxResponse = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(e) => {
            return if is_success {
                Err(format!("Ошибка разбора ответа {stage}: {e}"))
            } else {
                Err(error_text(error_code, Some(status)))
            };
        }
    };

    if let Some(xerr) = parsed.xerr.filter(|&code| code != 0) {
        let code = match xerr {
            2148916233 => "error.auth.xsts.userNotFound",
            2148916235 => "error.auth.xsts.bannedCountry",
            2148916236 | 2148916237 | 2148916238 => "error.auth.xsts.child",
            _ => return Err(format!("Ошибка {stage} (код {xerr}).")),
        };
        return Err(error_text(code, None));
    }

    if !is_success {
        return Err(error_text(error_code, Some(status)));
    }

    if parsed.token.trim().is_empty() {
        return Err(format!("{stage}: сервер не вернул токен."));
    }

    Ok(parsed)
}

#[derive(Debug, Default, Deserialize)]
struct DisplayClaims {
    #[serde(default)]
    xui: Vec<XuiClaim>,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct XuiClaim {
    #[serde(default)]
    uhs: String,
    #[serde(default)]
    xid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct McLoginResponse {
    access_token: String,
    #[serde(default)]
    expires_in: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct McProfile {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

struct ChainResult {
    refresh_token: String,
    mc_access_token: String,
    expires_at_ms: u64,
    username: String,
    uuid: String,
    xuid: String,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

async fn ms_token_request(
    client: &Client,
    form: &[(&str, &str)],
) -> Result<MsTokenResponse, String> {
    let resp = client
        .post(MS_TOKEN_URL)
        .form(form)
        .send()
        .await
        .map_err(|e| format!("Сетевая ошибка при обращении к Microsoft: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(error_text("error.auth.microsoft", Some(status.as_u16())));
    }
    resp.json::<MsTokenResponse>()
        .await
        .map_err(|e| format!("Ошибка разбора ответа Microsoft: {e}"))
}

async fn xbox_chain(client: &Client, ms_access_token: &str, refresh_token: &str) -> Result<ChainResult, String> {
    // 1. Xbox Live user authenticate
    let xbl_resp = client
        .post(XBL_AUTH_URL)
        .json(&serde_json::json!({
            "Properties": {
                "AuthMethod": "RPS",
                "SiteName": "user.auth.xboxlive.com",
                "RpsTicket": format!("d={ms_access_token}")
            },
            "RelyingParty": "http://auth.xboxlive.com",
            "TokenType": "JWT"
        }))
        .send()
        .await
        .map_err(|e| format!("Сетевая ошибка при входе в Xbox Live: {e}"))?;
    let xbl_status = xbl_resp.status().as_u16();
    let xbl_body = xbl_resp
        .text()
        .await
        .map_err(|e| format!("Сетевая ошибка при чтении ответа Xbox Live: {e}"))?;
    let xbl = parse_xbox_response("Xbox Live", "error.auth.xboxLive", xbl_status, &xbl_body)?;

    // 2. XSTS authorize for Minecraft services
    let xsts_resp = client
        .post(XSTS_AUTH_URL)
        .json(&serde_json::json!({
            "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbl.token] },
            "RelyingParty": "rp://api.minecraftservices.com/",
            "TokenType": "JWT"
        }))
        .send()
        .await
        .map_err(|e| format!("Сетевая ошибка при получении XSTS-токена: {e}"))?;
    let xsts_status = xsts_resp.status().as_u16();
    let xsts_body = xsts_resp
        .text()
        .await
        .map_err(|e| format!("Сетевая ошибка при чтении ответа XSTS: {e}"))?;
    let xsts = parse_xbox_response("XSTS", "error.auth.xsts", xsts_status, &xsts_body)?;
    let xui = xsts.display_claims.xui.first().cloned().unwrap_or_default();
    let xbl_identity = format!("XBL3.0 x={};{}", xui.uhs, xsts.token);

    // 3. Minecraft login with Xbox identity token
    let mc_resp = client
        .post(MC_LOGIN_URL)
        .json(&serde_json::json!({ "identityToken": xbl_identity }))
        .send()
        .await
        .map_err(|e| format!("Сетевая ошибка при входе в Minecraft: {e}"))?;
    let mc_status = mc_resp.status();
    if !mc_status.is_success() {
        return Err(error_text("error.auth.minecraft.login", Some(mc_status.as_u16())));
    }
    let mc_login: McLoginResponse = mc_resp
        .json()
        .await
        .map_err(|e| format!("Ошибка разбора ответа авторизации Minecraft: {e}"))?;

    // 4. Minecraft profile (presence of a profile means the account owns the game)
    let profile_resp = client
        .get(MC_PROFILE_URL)
        .bearer_auth(&mc_login.access_token)
        .send()
        .await
        .map_err(|e| format!("Сетевая ошибка при получении профиля Minecraft: {e}"))?;
    let profile_status = profile_resp.status();
    if !profile_status.is_success() {
        return Err(error_text(
            "error.auth.minecraft.profile",
            Some(profile_status.as_u16()),
        ));
    }
    let profile: McProfile = profile_resp
        .json()
        .await
        .map_err(|e| format!("Ошибка разбора профиля Minecraft: {e}"))?;
    if profile.error.is_some() || profile.name.is_none() || profile.id.is_none() {
        return Err(error_text("error.auth.minecraft.profile", None));
    }

    let expires_in_ms = mc_login.expires_in.unwrap_or(23 * 60 * 60) * 1000;
    Ok(ChainResult {
        refresh_token: refresh_token.to_string(),
        mc_access_token: mc_login.access_token,
        expires_at_ms: now_ms() + expires_in_ms,
        username: profile.name.unwrap_or_default(),
        uuid: profile.id.unwrap_or_default(),
        xuid: xui.xid.unwrap_or_default(),
    })
}

fn outcome_from_chain(chain: ChainResult) -> AuthOutcome {
    AuthOutcome {
        session: Session {
            logged_in: true,
            username: Some(chain.username.clone()),
            uuid: Some(chain.uuid.clone()),
            demo: false,
            offline: false,
            provider: "microsoft".to_string(),
            error: None,
        },
        launch: LaunchSession {
            username: chain.username,
            uuid: chain.uuid,
            access_token: chain.mc_access_token,
            client_id: MS_CLIENT_ID.to_string(),
            xuid: chain.xuid,
            user_type: "msa".to_string(),
            demo: false,
            provider: "microsoft".to_string(),
            expires_at_ms: chain.expires_at_ms,
        },
    }
}

fn persist_outcome(data_dir: &Path, chain: &ChainResult) -> Result<(), String> {
    let stored = StoredAuth {
        refresh_token: chain.refresh_token.clone(),
        username: Some(chain.username.clone()),
        uuid: Some(chain.uuid.clone()),
        saved_at: Some(format!("{}", now_ms() / 1000)),
    };
    save_auth(data_dir, &stored)
}

/// Exchanges the OAuth authorization code for tokens, completes the
/// Microsoft -> Xbox -> Minecraft chain and stores the refresh token.
pub async fn complete_login(client: &Client, code: &str, data_dir: &Path) -> Result<AuthOutcome, String> {
    let ms = ms_token_request(
        client,
        &[
            ("client_id", MS_CLIENT_ID),
            ("code", code),
            ("grant_type", "authorization_code"),
            ("redirect_uri", MS_REDIRECT_URI),
        ],
    )
    .await?;

    let chain = xbox_chain(client, &ms.access_token, &ms.refresh_token).await?;
    persist_outcome(data_dir, &chain)?;
    Ok(outcome_from_chain(chain))
}

/// Silent restore via the saved refresh token. Returns `Ok(None)` when there is
/// no saved token at all.
pub async fn restore_session(client: &Client, data_dir: &Path) -> Result<Option<AuthOutcome>, String> {
    let Some(saved) = load_saved(data_dir) else {
        return Ok(None);
    };

    let ms = ms_token_request(
        client,
        &[
            ("client_id", MS_CLIENT_ID),
            ("refresh_token", &saved.refresh_token),
            ("grant_type", "refresh_token"),
        ],
    )
    .await?;

    let refresh_token = if ms.refresh_token.is_empty() {
        saved.refresh_token
    } else {
        ms.refresh_token
    };
    let chain = xbox_chain(client, &ms.access_token, &refresh_token).await?;
    persist_outcome(data_dir, &chain)?;
    Ok(Some(outcome_from_chain(chain)))
}

/// Returns true if the saved refresh token file exists.
pub fn has_saved(data_dir: &Path) -> bool {
    load_saved(data_dir).is_some()
}

/// Removes stale auth file when the user explicitly logs out.
#[allow(dead_code)]
pub fn clear(data_dir: &Path) {
    logout(data_dir);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_xsts(status: u16, body: &str) -> Result<XboxResponse, String> {
        parse_xbox_response("XSTS", "error.auth.xsts", status, body)
    }

    #[test]
    fn xsts_user_not_found() {
        let err = parse_xsts(401, r#"{"XErr":2148916233,"Message":"","Redirect":""}"#).unwrap_err();
        assert!(err.contains("нет Xbox-аккаунта"), "{err}");
        assert!(!err.contains("разбора"), "{err}");
        assert!(!err.contains("HTTP"), "{err}");
    }

    #[test]
    fn xsts_banned_country() {
        let err = parse_xsts(401, r#"{"XErr":2148916235}"#).unwrap_err();
        assert!(err.contains("недоступен для страны"), "{err}");
        assert!(!err.contains("разбора"), "{err}");
    }

    #[test]
    fn xsts_child() {
        for code in [2148916236_i64, 2148916237, 2148916238] {
            let body = format!(r#"{{"XErr":{code}}}"#);
            let err = parse_xsts(401, &body).unwrap_err();
            assert!(err.contains("детский"), "{code}: {err}");
        }
    }

    #[test]
    fn xsts_unknown_code() {
        let err = parse_xsts(401, r#"{"XErr":999}"#).unwrap_err();
        assert!(err.contains("код 999"), "{err}");
        assert!(!err.contains("разбора"), "{err}");
    }

    #[test]
    fn xsts_non_json_error_body() {
        let err = parse_xsts(502, "<html><body>Bad Gateway</body></html>").unwrap_err();
        assert!(err.contains("XSTS-токен"), "{err}");
        assert!(err.contains("HTTP 502"), "{err}");
    }

    #[test]
    fn xsts_success_without_token() {
        let err = parse_xsts(200, "{}").unwrap_err();
        assert!(err.contains("не вернул токен"), "{err}");
    }

    #[test]
    fn xsts_valid_response() {
        let body = r#"{"Token":"eyJhbGciOiJIUzI1NiJ9.payload.sig","DisplayClaims":{"xui":[{"uhs":"12345","xid":"67890"}]}}"#;
        let parsed = parse_xsts(200, body).expect("valid XSTS response");
        assert_eq!(parsed.token, "eyJhbGciOiJIUzI1NiJ9.payload.sig");
        assert_eq!(parsed.display_claims.xui.len(), 1);
        assert_eq!(parsed.display_claims.xui[0].uhs, "12345");
        assert_eq!(parsed.display_claims.xui[0].xid.as_deref(), Some("67890"));
    }

    #[test]
    fn xsts_zero_xerr_is_treated_as_success() {
        let body = r#"{"Token":"ok","XErr":0,"DisplayClaims":{"xui":[{"uhs":"u"}]}}"#;
        let parsed = parse_xsts(200, body).expect("XErr 0 must not fail");
        assert_eq!(parsed.token, "ok");
    }

    #[test]
    fn xbl_non_json_error_uses_xbox_live_message() {
        let err = parse_xbox_response("Xbox Live", "error.auth.xboxLive", 503, "Service Unavailable").unwrap_err();
        assert!(err.contains("Xbox Live"), "{err}");
        assert!(err.contains("HTTP 503"), "{err}");
    }

    fn temp_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-auth-{tag}-{}-{}-{}",
            std::process::id(),
            now_ms(),
            n
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn offline_auth_save_load_clear_roundtrip() {
        let dir = temp_dir("offline-roundtrip");
        assert!(load_offline_auth(&dir).is_none());

        save_offline_auth(&dir, "  Steve  ", "uuid-123").expect("save offline");
        let loaded = load_offline_auth(&dir).expect("load offline");
        assert_eq!(loaded.username, "Steve");
        assert_eq!(loaded.uuid, "uuid-123");
        assert!(loaded.saved_at.is_some());
        assert!(offline_auth_file_path(&dir).is_file());

        clear_offline_auth(&dir);
        assert!(load_offline_auth(&dir).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn offline_auth_rejects_invalid_files() {
        let dir = temp_dir("offline-invalid");
        let path = offline_auth_file_path(&dir);

        for raw in [
            "not json",
            r#"{"username":"","uuid":"u"}"#,
            r#"{"username":"   ","uuid":"u"}"#,
            r#"{"username":"12345678901234567","uuid":"u"}"#,
            r#"{"username":"Alex","uuid":"  "}"#,
        ] {
            fs::write(&path, raw).expect("write invalid file");
            assert!(load_offline_auth(&dir).is_none(), "must reject {raw}");
        }

        assert!(save_offline_auth(&dir, "", "u").is_err());
        assert!(save_offline_auth(&dir, "12345678901234567", "u").is_err());
        assert!(save_offline_auth(&dir, "Alex", "").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn logout_removes_every_provider_session() {
        let dir = temp_dir("logout-both");
        save_auth(
            &dir,
            &StoredAuth {
                refresh_token: "refresh".to_string(),
                username: Some("Alex".to_string()),
                uuid: Some("uuid-ms".to_string()),
                saved_at: None,
            },
        )
        .expect("save ms auth");
        save_offline_auth(&dir, "Steve", "uuid-offline").expect("save offline");
        fs::write(
            crate::ely::ely_auth_file_path(&dir),
            r#"{"clientToken":"c","accessToken":"a","uuid":"u","username":"n"}"#,
        )
        .expect("save ely auth");

        logout(&dir);

        assert!(!auth_file_path(&dir).exists());
        assert!(!offline_auth_file_path(&dir).exists());
        assert!(!crate::ely::ely_auth_file_path(&dir).exists());
        assert!(load_saved(&dir).is_none());
        assert!(load_offline_auth(&dir).is_none());
        assert!(!crate::ely::has_saved(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    fn url(raw: &str) -> tauri::Url {
        tauri::Url::parse(raw).expect("parse test url")
    }

    #[test]
    fn authorize_url_carries_state() {
        let state = generate_oauth_state();
        let built = authorize_url(&state);
        assert!(built.contains(&format!("state={state}")), "{built}");
        assert!(built.starts_with("https://login.live.com/oauth20_authorize.srf?"), "{built}");
        assert_eq!(state.len(), 64);
        assert_ne!(state, generate_oauth_state());
        assert!(state.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn oauth_redirect_requires_exact_origin_and_path() {
        assert!(is_oauth_redirect(&url(
            "https://login.live.com/oauth20_desktop.srf?code=c&state=s"
        )));
        assert!(is_oauth_redirect(&url(
            "https://login.live.com:443/oauth20_desktop.srf"
        )));
        // Prefix-confusion tricks that a naive starts_with() would accept.
        assert!(!is_oauth_redirect(&url(
            "https://login.live.com/oauth20_desktop.srf@evil.example/?code=c"
        )));
        assert!(!is_oauth_redirect(&url(
            "https://login.live.com/oauth20_desktop.srf.evil.example/?code=c"
        )));
        assert!(!is_oauth_redirect(&url(
            "https://login.live.com.evil.example/oauth20_desktop.srf?code=c"
        )));
        assert!(!is_oauth_redirect(&url(
            "http://login.live.com/oauth20_desktop.srf?code=c"
        )));
        assert!(!is_oauth_redirect(&url(
            "https://login.live.com/oauth20_desktop.srf/extra?code=c"
        )));
        assert!(!is_oauth_redirect(&url(
            "https://login.live.com/oauth20_authorize.srf?code=c"
        )));
        assert!(!is_oauth_redirect(&url(
            "https://evil.example/oauth20_desktop.srf?code=c"
        )));
    }

    #[test]
    fn parse_oauth_redirect_checks_state_and_errors() {
        let ok = parse_oauth_redirect(
            &url("https://login.live.com/oauth20_desktop.srf?code=abc123&state=good"),
            "good",
        )
        .expect("valid redirect");
        assert_eq!(ok, "abc123");

        let bad_state = parse_oauth_redirect(
            &url("https://login.live.com/oauth20_desktop.srf?code=abc123&state=evil"),
            "good",
        )
        .unwrap_err();
        assert!(bad_state.contains("state"), "{bad_state}");

        let missing_state = parse_oauth_redirect(
            &url("https://login.live.com/oauth20_desktop.srf?code=abc123"),
            "good",
        )
        .unwrap_err();
        assert!(missing_state.contains("state"), "{missing_state}");

        let oauth_err = parse_oauth_redirect(
            &url("https://login.live.com/oauth20_desktop.srf?error=access_denied&error_description=no&state=good"),
            "good",
        )
        .unwrap_err();
        assert!(oauth_err.contains("access_denied"), "{oauth_err}");

        let wrong_state_error = parse_oauth_redirect(
            &url("https://login.live.com/oauth20_desktop.srf?error=access_denied&state=evil"),
            "good",
        )
        .unwrap_err();
        assert!(wrong_state_error.contains("state"), "{wrong_state_error}");

        let empty_code = parse_oauth_redirect(
            &url("https://login.live.com/oauth20_desktop.srf?code=&state=good"),
            "good",
        )
        .unwrap_err();
        assert!(empty_code.contains("код"), "{empty_code}");
    }
}
