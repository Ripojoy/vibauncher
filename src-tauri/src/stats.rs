//! Launch history and play-time statistics (`stats.json` in the app data dir).

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const STATS_FILE_NAME: &str = "stats.json";
const STATS_VERSION: u32 = 1;
const MAX_SESSIONS: usize = 600;
const RECENT_LIMIT: usize = 20;
const DAILY_DAYS: i64 = 14;
const MS_PER_DAY: u64 = 86_400_000;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LaunchRecord {
    pub id: u64,
    pub profile_id: String,
    pub profile_name: String,
    pub game_version: String,
    pub loader: String,
    pub started_ms: u64,
    pub ended_ms: u64,
    pub duration_ms: u64,
    pub exit_code: Option<i32>,
    pub crashed: bool,
    pub launch_failed: bool,
    pub error: Option<String>,
    pub log_tail: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct StatsFile {
    version: u32,
    next_id: u64,
    sessions: Vec<LaunchRecord>,
}

impl Default for StatsFile {
    fn default() -> Self {
        Self {
            version: STATS_VERSION,
            next_id: 1,
            sessions: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProfileStats {
    pub profile_id: String,
    pub profile_name: String,
    pub play_ms: u64,
    pub launches: u64,
    pub crashes: u64,
    pub last_played_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DailyStats {
    pub day: String,
    pub play_ms: u64,
    pub launches: u64,
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlayStats {
    pub total_play_ms: u64,
    pub launches: u64,
    pub crashes: u64,
    pub failed_launches: u64,
    pub last_played_ms: Option<u64>,
    pub by_profile: Vec<ProfileStats>,
    pub daily: Vec<DailyStats>,
    pub recent: Vec<LaunchRecord>,
    pub generated_ms: u64,
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

pub fn stats_path(data_dir: &Path) -> PathBuf {
    data_dir.join(STATS_FILE_NAME)
}

fn load_file(data_dir: &Path) -> StatsFile {
    let mut file = fs::read_to_string(stats_path(data_dir))
        .ok()
        .and_then(|raw| serde_json::from_str::<StatsFile>(&raw).ok())
        .unwrap_or_default();
    if file.next_id == 0 {
        file.next_id = file.sessions.iter().map(|s| s.id).max().unwrap_or(0) + 1;
    }
    file
}

fn save_file(data_dir: &Path, file: &StatsFile) -> Result<(), String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("Не удалось создать папку данных: {}: {e}", data_dir.display()))?;
    let json = serde_json::to_string_pretty(file)
        .map_err(|e| format!("Не удалось сериализовать статистику: {e}"))?;
    let path = stats_path(data_dir);
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)
        .map_err(|e| format!("Не удалось записать статистику: {e}"))?;
    fs::rename(&tmp, &path).map_err(|e| format!("Не удалось сохранить статистику: {e}"))?;
    Ok(())
}

/// Appends a launch record, assigning it the next id.
pub fn record_session(data_dir: &Path, mut record: LaunchRecord) -> LaunchRecord {
    let mut file = load_file(data_dir);
    let id = file.next_id.max(1);
    file.next_id = id + 1;
    file.version = STATS_VERSION;
    record.id = id;
    record.log_tail = record.log_tail.into_iter().take(80).collect();
    file.sessions.push(record.clone());
    if file.sessions.len() > MAX_SESSIONS {
        let extra = file.sessions.len() - MAX_SESSIONS;
        file.sessions.drain(..extra);
    }
    let _ = save_file(data_dir, &file);
    record
}

pub fn remove_session(data_dir: &Path, id: u64) -> Result<bool, String> {
    let mut file = load_file(data_dir);
    let before = file.sessions.len();
    file.sessions.retain(|s| s.id != id);
    if file.sessions.len() == before {
        return Ok(false);
    }
    save_file(data_dir, &file)?;
    Ok(true)
}

pub fn clear_stats(data_dir: &Path) -> Result<(), String> {
    let path = stats_path(data_dir);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Не удалось очистить статистику: {e}")),
    }
}

/// Converts days since the Unix epoch into a proleptic Gregorian (year, month, day).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn day_number(ms: u64) -> i64 {
    (ms / MS_PER_DAY) as i64
}

fn day_label(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Formats epoch milliseconds as `YYYY-MM-DD HH:MM:SS UTC`.
pub fn format_utc(ms: u64) -> String {
    let (y, m, d) = civil_from_days(day_number(ms));
    let secs = (ms % MS_PER_DAY) / 1000;
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} UTC",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

fn build_stats(sessions: &[LaunchRecord], now_ms: u64) -> PlayStats {
    let mut stats = PlayStats {
        generated_ms: now_ms,
        ..Default::default()
    };
    let mut profiles: HashMap<String, ProfileStats> = HashMap::new();
    let today = day_number(now_ms);
    let first_day = today - (DAILY_DAYS - 1);
    let mut daily: BTreeMap<i64, DailyStats> = BTreeMap::new();
    for offset in 0..DAILY_DAYS {
        let day = first_day + offset;
        daily.insert(
            day,
            DailyStats {
                day: day_label(day),
                play_ms: 0,
                launches: 0,
            },
        );
    }

    for session in sessions {
        let failed = session.launch_failed;
        stats.launches += 1;
        if failed {
            stats.failed_launches += 1;
        }
        if session.crashed {
            stats.crashes += 1;
        }
        let play = if failed { 0 } else { session.duration_ms };
        stats.total_play_ms = stats.total_play_ms.saturating_add(play);
        stats.last_played_ms = Some(
            stats
                .last_played_ms
                .unwrap_or(0)
                .max(session.started_ms),
        );

        let key = if session.profile_id.is_empty() {
            "unknown".to_string()
        } else {
            session.profile_id.clone()
        };
        let entry = profiles.entry(key.clone()).or_insert_with(|| ProfileStats {
            profile_id: key,
            ..Default::default()
        });
        if !session.profile_name.is_empty() {
            entry.profile_name = session.profile_name.clone();
        }
        entry.play_ms = entry.play_ms.saturating_add(play);
        entry.launches += 1;
        if session.crashed {
            entry.crashes += 1;
        }
        entry.last_played_ms = Some(
            entry
                .last_played_ms
                .unwrap_or(0)
                .max(session.started_ms),
        );

        let day = day_number(session.started_ms);
        if let Some(bucket) = daily.get_mut(&day) {
            bucket.play_ms = bucket.play_ms.saturating_add(play);
            bucket.launches += 1;
        }
    }

    let mut by_profile: Vec<ProfileStats> = profiles.into_values().collect();
    by_profile.sort_by(|a, b| {
        b.play_ms
            .cmp(&a.play_ms)
            .then_with(|| b.launches.cmp(&a.launches))
            .then_with(|| a.profile_name.to_lowercase().cmp(&b.profile_name.to_lowercase()))
    });
    stats.by_profile = by_profile;
    stats.daily = daily.into_values().collect();

    let mut recent: Vec<LaunchRecord> = sessions.to_vec();
    recent.sort_by(|a, b| {
        b.started_ms
            .cmp(&a.started_ms)
            .then_with(|| b.id.cmp(&a.id))
    });
    recent.truncate(RECENT_LIMIT);
    stats.recent = recent;
    stats
}

pub fn play_stats(data_dir: &Path) -> PlayStats {
    play_stats_at(data_dir, now_ms())
}

/// All stored launch records, oldest first.
pub fn sessions(data_dir: &Path) -> Vec<LaunchRecord> {
    load_file(data_dir).sessions
}

/// Computes play statistics as if «now» were `now` (milliseconds since epoch).
pub fn play_stats_at(data_dir: &Path, now: u64) -> PlayStats {
    let file = load_file(data_dir);
    build_stats(&file.sessions, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "vibauncher-stats-test-{}-{}-{}",
            std::process::id(),
            tag,
            n
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn record(
        profile_id: &str,
        name: &str,
        started_ms: u64,
        duration_ms: u64,
        crashed: bool,
        failed: bool,
    ) -> LaunchRecord {
        LaunchRecord {
            profile_id: profile_id.to_string(),
            profile_name: name.to_string(),
            game_version: "1.21.1".to_string(),
            loader: "fabric".to_string(),
            started_ms,
            ended_ms: started_ms + duration_ms,
            duration_ms,
            exit_code: if failed { None } else if crashed { Some(1) } else { Some(0) },
            crashed,
            launch_failed: failed,
            error: if failed { Some("Java не найдена".to_string()) } else { None },
            log_tail: vec!["line".to_string()],
            ..Default::default()
        }
    }

    #[test]
    fn record_remove_clear_and_stats_totals() {
        let dir = temp_dir("totals");
        // 2026-12-25 12:00 UTC = 2043643200000 ms (day 23653).
        let now = 1_798_200_000_000u64; // 2026-12-25 ~17:20 UTC
        let day = day_number(now);
        let today_start = (day as u64) * MS_PER_DAY;
        assert_eq!(day_label(day), "2026-12-25");
        assert_eq!(day_label(day - 1), "2026-12-24");
        assert_eq!(day_label(day - 13), "2026-12-12");

        let first = record_session(&dir, record("p1", "Fabric", today_start + 3_600_000, 1_800_000, false, false));
        assert_eq!(first.id, 1);
        let second = record_session(&dir, record("p1", "Fabric", today_start + 7_200_000, 600_000, true, false));
        assert_eq!(second.id, 2);
        let third = record_session(&dir, record("p2", "Vanilla", today_start - MS_PER_DAY + 1_000, 3_600_000, false, false));
        assert_eq!(third.id, 3);
        let fourth = record_session(&dir, record("p2", "Vanilla", today_start + 9_000_000, 0, false, true));
        assert_eq!(fourth.id, 4);
        let _ = record_session(&dir, record("p1", "Fabric", today_start - 20 * MS_PER_DAY, 500_000, false, false));

        let stats = play_stats_at(&dir, now);
        assert_eq!(stats.launches, 5);
        assert_eq!(stats.crashes, 1);
        assert_eq!(stats.failed_launches, 1);
        // Failed launches add no play time.
        assert_eq!(stats.total_play_ms, 1_800_000 + 600_000 + 3_600_000 + 500_000);
        assert_eq!(stats.last_played_ms, Some(today_start + 9_000_000));
        // p2 has more total play time (3.6 M > 2.9 M) and therefore comes first.
        assert_eq!(stats.by_profile.len(), 2);
        assert_eq!(stats.by_profile[0].profile_id, "p2");
        assert_eq!(stats.by_profile[0].profile_name, "Vanilla");
        assert_eq!(stats.by_profile[0].play_ms, 3_600_000);
        assert_eq!(stats.by_profile[0].launches, 2);
        assert_eq!(stats.by_profile[0].last_played_ms, Some(today_start + 9_000_000));
        assert_eq!(stats.by_profile[1].profile_id, "p1");
        assert_eq!(stats.by_profile[1].play_ms, 2_900_000);
        assert_eq!(stats.by_profile[1].launches, 3);
        assert_eq!(stats.by_profile[1].crashes, 1);

        assert_eq!(stats.daily.len(), DAILY_DAYS as usize);
        assert_eq!(stats.daily.first().unwrap().day, "2026-12-12");
        assert_eq!(stats.daily.last().unwrap().day, "2026-12-25");
        let today_bucket = stats.daily.last().unwrap();
        assert_eq!(today_bucket.launches, 3);
        assert_eq!(today_bucket.play_ms, 1_800_000 + 600_000);
        let yesterday_bucket = &stats.daily[stats.daily.len() - 2];
        assert_eq!(yesterday_bucket.day, "2026-12-24");
        assert_eq!(yesterday_bucket.launches, 1);
        assert_eq!(stats.daily.iter().map(|d| d.launches).sum::<u64>(), 4);
        assert_eq!(stats.recent.len(), 5);
        assert_eq!(stats.recent[0].id, 4);

        // Removing a single session.
        assert!(remove_session(&dir, 2).unwrap());
        assert!(!remove_session(&dir, 99).unwrap());
        let stats = play_stats_at(&dir, now);
        assert_eq!(stats.launches, 4);
        assert_eq!(stats.crashes, 0);
        assert_eq!(stats.total_play_ms, 1_800_000 + 3_600_000 + 500_000);

        // Clearing removes everything.
        clear_stats(&dir).unwrap();
        let empty = play_stats_at(&dir, now);
        assert_eq!(empty.launches, 0);
        assert_eq!(empty.total_play_ms, 0);
        assert!(empty.by_profile.is_empty());
        assert!(empty.recent.is_empty());
        assert_eq!(empty.daily.len(), DAILY_DAYS as usize);
        assert!(empty.daily.iter().all(|d| d.launches == 0 && d.play_ms == 0));
        assert!(!stats_path(&dir).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_stats_file_falls_back_to_empty() {
        let dir = temp_dir("corrupt");
        fs::write(stats_path(&dir), "{ not json").unwrap();
        let stats = play_stats_at(&dir, 1_798_200_000_000);
        assert_eq!(stats.launches, 0);
        let rec = record_session(&dir, record("p1", "One", 1_000, 2_000, false, false));
        assert_eq!(rec.id, 1);
        assert_eq!(play_stats_at(&dir, 1_798_200_000_000).launches, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn day_labels_handle_leap_years_and_epoch() {
        assert_eq!(day_label(0), "1970-01-01");
        assert_eq!(day_label(19_782), "2024-02-29");
        assert_eq!(day_label(19_783), "2024-03-01");
        assert_eq!(day_label(20_000), "2024-10-04");
    }
}
