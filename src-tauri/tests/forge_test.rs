use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vibauncher_lib::launcher;
use vibauncher_lib::models::LaunchSession;

fn game_dir() -> PathBuf {
    PathBuf::from(r"D:\project\game")
}

/// Manual, network-heavy test: installs Forge for 26.3 via the official
/// installer (headless `--installClient`) and launches the game with it.
/// Run with: cargo test --test forge_test -- --ignored --nocapture --test-threads=1
#[test]
#[ignore]
fn forge_install_and_launch_smoke_26_3() {
    if !game_dir().join("versions/26.3/26.3.json").is_file() {
        eprintln!("skip: game dir not present");
        return;
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    rt.block_on(async {
        let client = vibauncher_lib::installer::make_client().unwrap();
        let versions = vibauncher_lib::mods::list_forge_versions(&client, "26.3")
            .await
            .expect("forge versions should load");
        eprintln!("Forge versions for 26.3: {versions:?}");
        let forge_version = versions
            .iter()
            .find(|v| v.recommended)
            .or_else(|| versions.first())
            .expect("forge version available for 26.3")
            .version
            .clone();

        let java = vibauncher_lib::java::find_java(Some(25));
        let java_path = java.path.expect("java 25");

        let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let events_cb = events.clone();
        let id = vibauncher_lib::mods::install_forge(
            &client,
            &game_dir(),
            &java_path,
            "26.3",
            &forge_version,
            &move |p| events_cb.lock().unwrap().push(p.label),
        )
        .await
        .expect("forge should install");
        eprintln!("Installed Forge version id: {id}");

        let effective = vibauncher_lib::installer::ensure_installed(
            game_dir(),
            id.clone(),
            |p| {
                if p.label.contains("Библиотеки") && p.progress < 0 {
                    eprintln!("progress: {}", p.label);
                }
            },
        )
        .await
        .expect("forge version files should install");
        eprintln!(
            "merged mainClass={} libs={} inheritsFrom={:?}",
            effective.main_class,
            effective.libraries.len(),
            effective.inherits_from
        );
        let json_path = game_dir().join("versions").join(&id).join(format!("{id}.json"));
        let raw = std::fs::read_to_string(&json_path).unwrap();
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        eprintln!(
            "forge version json: inheritsFrom={:?} mainClass={:?} arguments_keys={:?} libraries={}",
            value.get("inheritsFrom"),
            value.get("mainClass"),
            value.get("arguments").and_then(|a| a.as_object()).map(|o| o.keys().cloned().collect::<Vec<_>>()),
            value.get("libraries").and_then(|l| l.as_array()).map(|a| a.len()).unwrap_or(0)
        );

        let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let logs_for_cb = logs.clone();
        let exited: Arc<Mutex<Option<Option<i32>>>> = Arc::new(Mutex::new(None));
        let exited_for_cb = exited.clone();
        let session = LaunchSession {
            username: "OfflineTest".to_string(),
            uuid: launcher::offline_uuid("OfflineTest"),
            access_token: "0".to_string(),
            client_id: "0".to_string(),
            xuid: "0".to_string(),
            user_type: "mojang".to_string(),
            demo: false,
            provider: "offline".to_string(),
            expires_at_ms: 0,
        };
        let options = launcher::LaunchOptions {
            version_id: id.clone(),
            instance_dir: game_dir(),
            min_memory_mb: 1024,
            max_memory_mb: 4096,
            width: 854,
            height: 480,
            extra_jvm_args: Vec::new(),
            extra_game_args: Vec::new(),
            quick_play_multiplayer: None,
            javaagent: None,
        };
        let pid = launcher::launch_game(
            game_dir(),
            java_path.clone(),
            session,
            options,
            move |line| logs_for_cb.lock().unwrap().push(line),
            move |payload| {
                *exited_for_cb.lock().unwrap() = Some(payload.code);
            },
        )
        .await
        .expect("forge launch should spawn the game process");

        let start = Instant::now();
        let mut reached = false;
        while start.elapsed() < Duration::from_secs(120) {
            let snapshot = logs.lock().unwrap().clone();
            let joined = snapshot.join("\n");
            if joined.contains("Setting user: OfflineTest") && joined.contains("LWJGL") {
                reached = true;
                break;
            }
            if exited.lock().unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        let tail: Vec<String> = {
            let snapshot = logs.lock().unwrap();
            snapshot
                .iter()
                .rev()
                .take(50)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect()
        };
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
        let mut exit_after = None;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(10) {
            if let Some(e) = exited.lock().unwrap().clone() {
                exit_after = Some(e);
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        eprintln!(
            "forge launch pid={pid} reached={reached} exit_after={exit_after:?}\n--- last logs ---\n{}",
            tail.join("\n")
        );
        assert!(reached, "Forge game did not reach expected startup log lines");
        assert!(exit_after.is_some(), "game:exit callback should fire");
    });
}
