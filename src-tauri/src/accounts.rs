//! Saved accounts registry.
//!
//! The active account's live session always lives in the provider files
//! (`microsoft-auth.json`, `ely-auth.json`, `offline-auth.json`) so the rest of
//! the launcher keeps working unchanged. This module keeps a list of every
//! saved account with a copy of its stored tokens, allowing quick switching
//! without entering a password again.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::auth::{self, StoredAuth, StoredOffline};
use crate::ely::{self, StoredEly};

pub const ACCOUNTS_FILE_NAME: &str = "accounts.json";
pub const PROVIDER_MICROSOFT: &str = "microsoft";
pub const PROVIDER_ELYBY: &str = "elyby";
pub const PROVIDER_OFFLINE: &str = "offline";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountEntry {
    pub id: String,
    /// `microsoft`, `elyby` or `offline`.
    pub provider: String,
    pub username: String,
    pub uuid: String,
    #[serde(default)]
    pub saved_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<StoredAuth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ely: Option<StoredEly>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline: Option<StoredOffline>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AccountsFile {
    #[serde(default)]
    pub active_id: String,
    #[serde(default)]
    pub accounts: Vec<AccountEntry>,
}

/// Public, token-free view of a saved account for the UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub id: String,
    pub provider: String,
    pub username: String,
    pub uuid: String,
    pub active: bool,
    pub saved_at: Option<String>,
}

pub fn accounts_path(data_dir: &Path) -> PathBuf {
    data_dir.join(ACCOUNTS_FILE_NAME)
}

fn now_secs() -> String {
    format!("{}", auth::now_ms() / 1000)
}

fn account_id(provider: &str, key: &str) -> String {
    format!("{provider}:{}", key.trim().to_ascii_lowercase())
}

fn ms_entry(stored: &StoredAuth) -> Option<AccountEntry> {
    let username = stored.username.clone().unwrap_or_default();
    let uuid = stored.uuid.clone().unwrap_or_default();
    if stored.refresh_token.trim().is_empty() || uuid.trim().is_empty() {
        return None;
    }
    Some(AccountEntry {
        id: account_id(PROVIDER_MICROSOFT, &uuid),
        provider: PROVIDER_MICROSOFT.to_string(),
        username: if username.trim().is_empty() {
            "Игрок".to_string()
        } else {
            username
        },
        uuid,
        saved_at: stored.saved_at.clone(),
        ms: Some(stored.clone()),
        ely: None,
        offline: None,
    })
}

fn ely_entry(stored: &StoredEly) -> Option<AccountEntry> {
    if stored.access_token.trim().is_empty()
        || stored.client_token.trim().is_empty()
        || stored.uuid.trim().is_empty()
        || stored.username.trim().is_empty()
    {
        return None;
    }
    Some(AccountEntry {
        id: account_id(PROVIDER_ELYBY, &stored.uuid),
        provider: PROVIDER_ELYBY.to_string(),
        username: stored.username.clone(),
        uuid: stored.uuid.clone(),
        saved_at: stored.saved_at.clone(),
        ms: None,
        ely: Some(stored.clone()),
        offline: None,
    })
}

fn offline_entry(username: &str, uuid: &str) -> Option<AccountEntry> {
    let username = username.trim();
    let uuid = uuid.trim();
    if username.is_empty() || uuid.is_empty() {
        return None;
    }
    Some(AccountEntry {
        id: account_id(PROVIDER_OFFLINE, uuid),
        provider: PROVIDER_OFFLINE.to_string(),
        username: username.to_string(),
        uuid: uuid.to_string(),
        saved_at: Some(now_secs()),
        ms: None,
        ely: None,
        offline: Some(StoredOffline {
            username: username.to_string(),
            uuid: uuid.to_string(),
            saved_at: Some(now_secs()),
        }),
    })
}

/// Builds the account list from the legacy single-provider session files.
fn bootstrap(data_dir: &Path) -> AccountsFile {
    let mut file = AccountsFile::default();
    let ms = auth::load_saved(data_dir).and_then(|s| ms_entry(&s));
    let ely = ely::load_saved(data_dir).and_then(|s| ely_entry(&s));
    let offline = auth::load_offline_auth(data_dir)
        .and_then(|s| offline_entry(&s.username, &s.uuid));
    // Active account matches the legacy get_session priority: offline, then
    // Ely.by, then Microsoft.
    if let Some(entry) = &offline {
        file.active_id = entry.id.clone();
    } else if let Some(entry) = &ely {
        file.active_id = entry.id.clone();
    } else if let Some(entry) = &ms {
        file.active_id = entry.id.clone();
    }
    for entry in [ms, ely, offline].into_iter().flatten() {
        if !file.accounts.iter().any(|a| a.id == entry.id) {
            file.accounts.push(entry);
        }
    }
    file
}

pub fn save_accounts(data_dir: &Path, file: &AccountsFile) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Не удалось создать папку данных {}: {e}", data_dir.display()))?;
    let json = serde_json::to_string_pretty(file)
        .map_err(|e| format!("Ошибка сериализации аккаунтов: {e}"))?;
    let path = accounts_path(data_dir);
    // Keep the previous file recoverable in case a bad save or a corrupted
    // file would otherwise wipe the account list.
    if path.is_file() {
        let _ = fs::copy(&path, path.with_extension("json.bak"));
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("Не удалось сохранить аккаунты: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("Не удалось сохранить аккаунты: {e}"))?;
    Ok(())
}

fn preserve_corrupt_accounts(path: &Path) {
    let backup = path.with_extension(format!("json.corrupt-{}", auth::now_ms()));
    if fs::rename(path, &backup).is_err() {
        let _ = fs::copy(path, &backup);
    }
}

/// Loads the accounts file, migrating existing single-provider sessions on first run.
pub fn load_accounts(data_dir: &Path) -> AccountsFile {
    let path = accounts_path(data_dir);
    let exists = path.is_file();
    let parsed = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<AccountsFile>(&raw).ok());
    let mut file = match parsed {
        Some(file) => file,
        None => {
            if exists {
                preserve_corrupt_accounts(&path);
            }
            bootstrap(data_dir)
        }
    };
    // Deduplicate and repair entries coming from a hand-edited/broken file.
    let mut seen = std::collections::HashSet::new();
    file.accounts.retain(|a| {
        !a.id.trim().is_empty()
            && matches!(
                a.provider.as_str(),
                PROVIDER_MICROSOFT | PROVIDER_ELYBY | PROVIDER_OFFLINE
            )
            && seen.insert(a.id.clone())
    });
    if !file.accounts.iter().any(|a| a.id == file.active_id) {
        file.active_id.clear();
    }
    if !path.is_file() && !file.accounts.is_empty() {
        let _ = save_accounts(data_dir, &file);
    }
    file
}

fn upsert(file: &mut AccountsFile, entry: AccountEntry) {
    file.active_id = entry.id.clone();
    if let Some(existing) = file.accounts.iter_mut().find(|a| a.id == entry.id) {
        *existing = entry;
    } else {
        file.accounts.push(entry);
    }
}

fn remember(data_dir: &Path, entry: Option<AccountEntry>) -> Result<(), String> {
    let Some(entry) = entry else {
        return Ok(());
    };
    let mut file = load_accounts(data_dir);
    let previous = file.clone();
    upsert(&mut file, entry.clone());
    save_accounts(data_dir, &file)?;
    if let Err(err) = write_active_files(data_dir, &entry) {
        // The live session did not switch; keep the saved list in sync with it.
        let _ = save_accounts(data_dir, &previous);
        return Err(err);
    }
    Ok(())
}

pub fn remember_ms(data_dir: &Path, stored: &StoredAuth) -> Result<(), String> {
    remember(data_dir, ms_entry(stored))
}

pub fn remember_ely(data_dir: &Path, stored: &StoredEly) -> Result<(), String> {
    remember(data_dir, ely_entry(stored))
}

pub fn remember_offline(data_dir: &Path, username: &str, uuid: &str) -> Result<(), String> {
    remember(data_dir, offline_entry(username, uuid))
}

pub fn find(data_dir: &Path, id: &str) -> Option<AccountEntry> {
    load_accounts(data_dir)
        .accounts
        .into_iter()
        .find(|a| a.id == id)
}

pub fn active_entry(data_dir: &Path) -> Option<AccountEntry> {
    let file = load_accounts(data_dir);
    file.accounts.into_iter().find(|a| a.id == file.active_id)
}

/// Writes the chosen account's tokens into the live provider files and
/// removes the other providers' live files.
pub fn write_active_files(data_dir: &Path, entry: &AccountEntry) -> Result<(), String> {
    match entry.provider.as_str() {
        PROVIDER_MICROSOFT => {
            let Some(ms) = entry.ms.as_ref() else {
                return Err("В сохранённом аккаунте Microsoft нет данных входа. Войдите заново.".to_string());
            };
            auth::clear_offline_auth(data_dir);
            ely::clear_auth(data_dir);
            auth::save_auth(data_dir, ms)
        }
        PROVIDER_ELYBY => {
            let Some(ely) = entry.ely.as_ref() else {
                return Err("В сохранённом аккаунте Ely.by нет данных входа. Войдите заново.".to_string());
            };
            auth::clear_ms_auth(data_dir);
            auth::clear_offline_auth(data_dir);
            ely::save_stored(data_dir, ely)
        }
        PROVIDER_OFFLINE => {
            let Some(offline) = entry.offline.as_ref() else {
                return Err("В сохранённом офлайн-аккаунте нет данных. Войдите заново.".to_string());
            };
            auth::clear_ms_auth(data_dir);
            ely::clear_auth(data_dir);
            auth::save_offline_auth(data_dir, &offline.username, &offline.uuid)
        }
        other => Err(format!("Неизвестный тип аккаунта: {other}")),
    }
}

pub fn set_active_id(data_dir: &Path, id: &str) -> Result<(), String> {
    let mut file = load_accounts(data_dir);
    if !file.accounts.iter().any(|a| a.id == id) {
        return Err("Аккаунт не найден.".to_string());
    }
    file.active_id = id.to_string();
    save_accounts(data_dir, &file)
}

/// Copies refreshed tokens from the live provider files back into the active entry.
pub fn sync_active(data_dir: &Path) {
    let mut file = load_accounts(data_dir);
    let Some(active) = file.accounts.iter_mut().find(|a| a.id == file.active_id) else {
        return;
    };
    match active.provider.as_str() {
        PROVIDER_MICROSOFT => {
            if let Some(saved) = auth::load_saved(data_dir) {
                active.username = saved
                    .username
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| active.username.clone());
                active.uuid = saved
                    .uuid
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| active.uuid.clone());
                active.saved_at = saved.saved_at.clone();
                active.ms = Some(saved);
            }
        }
        PROVIDER_ELYBY => {
            if let Some(saved) = ely::load_saved(data_dir) {
                active.username = saved.username.clone();
                active.uuid = saved.uuid.clone();
                active.saved_at = saved.saved_at.clone();
                active.ely = Some(saved);
            }
        }
        PROVIDER_OFFLINE => {
            if let Some(saved) = auth::load_offline_auth(data_dir) {
                active.username = saved.username.clone();
                active.uuid = saved.uuid.clone();
                active.offline = Some(saved);
            }
        }
        _ => {}
    }
    let _ = save_accounts(data_dir, &file);
}

/// Removes an account from the list. If it is active, live session files are
/// cleared too.
pub fn remove(data_dir: &Path, id: &str) -> Result<AccountsFile, String> {
    let mut file = load_accounts(data_dir);
    let was_active = file.active_id == id;
    file.accounts.retain(|a| a.id != id);
    if was_active {
        file.active_id.clear();
        auth::logout(data_dir);
    }
    save_accounts(data_dir, &file)?;
    Ok(file)
}

/// Logs out the active account without deleting it from the saved list:
/// live session files are cleared and the entry stays for quick switching.
pub fn logout_active(data_dir: &Path) -> Result<AccountsFile, String> {
    let mut file = load_accounts(data_dir);
    if !file.active_id.is_empty() {
        file.active_id.clear();
        save_accounts(data_dir, &file)?;
    }
    auth::logout(data_dir);
    Ok(file)
}

/// Forgets an account whose token was rejected without touching other accounts.
pub fn forget_active(data_dir: &Path) {
    let file = load_accounts(data_dir);
    if !file.active_id.is_empty() {
        let _ = remove(data_dir, &file.active_id);
    }
}

pub fn summaries(data_dir: &Path) -> Vec<AccountSummary> {
    let file = load_accounts(data_dir);
    file.accounts
        .into_iter()
        .map(|a| AccountSummary {
            active: a.id == file.active_id,
            id: a.id,
            provider: a.provider,
            username: a.username,
            uuid: a.uuid,
            saved_at: a.saved_at,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-accounts-{tag}-{}-{}-{}",
            std::process::id(),
            auth::now_ms(),
            n
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn ely_stored(username: &str, uuid: &str) -> StoredEly {
        StoredEly {
            client_token: "client".to_string(),
            access_token: "access".to_string(),
            uuid: uuid.to_string(),
            username: username.to_string(),
            saved_at: Some("1".to_string()),
        }
    }

    #[test]
    fn remembers_and_switches_between_accounts() {
        let dir = temp_dir("switch");
        auth::save_offline_auth(&dir, "Steve", "uuid-offline").unwrap();
        remember_offline(&dir, "Steve", "uuid-offline").unwrap();
        ely::save_stored(&dir, &ely_stored("ElyPlayer", "uuid-ely")).unwrap();
        remember_ely(&dir, &ely_stored("ElyPlayer", "uuid-ely")).unwrap();

        let list = summaries(&dir);
        assert_eq!(list.len(), 2);
        assert_eq!(list.iter().filter(|a| a.active).count(), 1);
        assert!(list
            .iter()
            .find(|a| a.provider == PROVIDER_ELYBY)
            .unwrap()
            .active);
        assert!(!auth::offline_auth_file_path(&dir).exists());

        let offline = list.iter().find(|a| a.provider == PROVIDER_OFFLINE).unwrap();
        let entry = find(&dir, &offline.id).unwrap();
        write_active_files(&dir, &entry).unwrap();
        set_active_id(&dir, &offline.id).unwrap();
        assert!(auth::offline_auth_file_path(&dir).is_file());
        assert!(!ely::has_saved(&dir));
        assert!(active_entry(&dir).unwrap().id == offline.id);

        remove(&dir, &offline.id).unwrap();
        assert!(summaries(&dir).len() == 1);
        assert!(!auth::offline_auth_file_path(&dir).exists());
        assert!(!ely::has_saved(&dir));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrates_legacy_sessions() {
        let dir = temp_dir("migrate");
        auth::save_offline_auth(&dir, "Alex", "uuid-a").unwrap();
        ely::save_stored(&dir, &ely_stored("Ely", "uuid-e")).unwrap();
        auth::save_auth(
            &dir,
            &StoredAuth {
                refresh_token: "refresh".to_string(),
                username: Some("MsUser".to_string()),
                uuid: Some("uuid-m".to_string()),
                saved_at: None,
            },
        )
        .unwrap();
        let mut file = bootstrap(&dir);
        assert_eq!(file.accounts.len(), 3);
        // Offline wins the legacy priority.
        assert_eq!(file.active_id, account_id(PROVIDER_OFFLINE, "uuid-a"));
        // The migrated file is persisted on load.
        file.active_id = account_id(PROVIDER_ELYBY, "uuid-e");
        save_accounts(&dir, &file).unwrap();
        let loaded = load_accounts(&dir);
        assert_eq!(loaded.accounts.len(), 3);
        assert_eq!(loaded.active_id, account_id(PROVIDER_ELYBY, "uuid-e"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn logout_active_keeps_other_accounts() {
        let dir = temp_dir("logout");
        auth::save_offline_auth(&dir, "Steve", "uuid-offline").unwrap();
        remember_offline(&dir, "Steve", "uuid-offline").unwrap();
        ely::save_stored(&dir, &ely_stored("ElyPlayer", "uuid-ely")).unwrap();
        remember_ely(&dir, &ely_stored("ElyPlayer", "uuid-ely")).unwrap();

        logout_active(&dir).unwrap();
        let list = summaries(&dir);
        // Logging out ends the live session but keeps every saved account.
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|a| !a.active));
        assert!(list.iter().any(|a| a.provider == PROVIDER_OFFLINE));
        assert!(list.iter().any(|a| a.provider == PROVIDER_ELYBY));
        assert!(!auth::offline_auth_file_path(&dir).exists());
        assert!(!ely::has_saved(&dir));
        // The entries can still be switched back without re-entering passwords.
        let offline = list.iter().find(|a| a.provider == PROVIDER_OFFLINE).unwrap();
        let entry = find(&dir, &offline.id).unwrap();
        write_active_files(&dir, &entry).unwrap();
        set_active_id(&dir, &offline.id).unwrap();
        assert!(auth::offline_auth_file_path(&dir).is_file());
        assert!(summaries(&dir).iter().any(|a| a.active && a.id == offline.id));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_accounts_file_is_preserved_before_bootstrap() {
        let dir = temp_dir("corrupt");
        let path = accounts_path(&dir);
        fs::write(&path, "{ not json").unwrap();
        let loaded = load_accounts(&dir);
        assert!(loaded.accounts.is_empty());
        let backups: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("accounts.json.corrupt-"))
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            fs::read_to_string(dir.join(&backups[0])).unwrap(),
            "{ not json"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_live_file_write_rolls_back_account_list() {
        let dir = temp_dir("rollback");
        auth::save_offline_auth(&dir, "Steve", "uuid-offline").unwrap();
        remember_offline(&dir, "Steve", "uuid-offline").unwrap();
        let before = fs::read_to_string(accounts_path(&dir)).unwrap();
        let broken = AccountEntry {
            id: "microsoft:broken".to_string(),
            provider: PROVIDER_MICROSOFT.to_string(),
            username: "Broken".to_string(),
            uuid: "uuid-broken".to_string(),
            saved_at: None,
            ms: None,
            ely: None,
            offline: None,
        };
        assert!(remember(&dir, Some(broken)).is_err());
        assert_eq!(fs::read_to_string(accounts_path(&dir)).unwrap(), before);
        let _ = fs::remove_dir_all(&dir);
    }
}
