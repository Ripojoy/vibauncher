use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vibauncher_lib::java;
use vibauncher_lib::launcher;
use vibauncher_lib::models::{rules_allow, LaunchSession};
use vibauncher_lib::natives;

fn game_dir() -> PathBuf {
    PathBuf::from(r"D:\project\game")
}

#[test]
fn offline_uuid_matches_java_name_uuid_from_bytes() {
    // Verified against java.util.UUID.nameUUIDFromBytes("OfflinePlayer:OfflineTest")
    assert_eq!(
        launcher::offline_uuid("OfflineTest"),
        "bd4ac9b3d4613384b9149c6e9d289a60"
    );
}

#[test]
fn version_json_26_3_parses() {
    if !game_dir().join("versions/26.3/26.3.json").is_file() {
        eprintln!("skip: game dir not present");
        return;
    }
    let v = launcher::load_version_json(&game_dir(), "26.3").expect("version json should parse");
    assert_eq!(v.id, "26.3");
    assert_eq!(v.main_class, "net.minecraft.client.main.Main");
    assert_eq!(v.java_version.as_ref().map(|j| j.major_version), Some(25));
    assert!(v.libraries.len() > 20);
    assert!(v.arguments.is_some());

    let empty = HashMap::new();
    let active: Vec<_> = v
        .libraries
        .iter()
        .filter(|l| rules_allow(&l.rules, &empty))
        .collect();
    // Windows-only native entries are active; Linux-only must be filtered out.
    assert!(active
        .iter()
        .any(|l| l.name.ends_with(":natives-windows") && l.name.contains("lwjgl")));
    assert!(!active
        .iter()
        .any(|l| l.name.ends_with(":natives-linux")));
}

#[test]
fn java_25_is_discovered() {
    let res = java::find_java(Some(25));
    assert!(res.found, "Java 25 should be found: {:?}", res.hint);
    let path = res.path.unwrap();
    assert!(Path::new(&path).is_file());
    assert!(res.major.unwrap() >= 25);
}

#[test]
fn natives_extract_and_marker_validates() {
    if !game_dir().join("versions/26.3/26.3.json").is_file() {
        eprintln!("skip: game dir not present");
        return;
    }
    let version = launcher::load_version_json(&game_dir(), "26.3").unwrap();
    let empty = HashMap::new();
    let native_libs: Vec<_> = version
        .libraries
        .iter()
        .filter(|l| rules_allow(&l.rules, &empty))
        .filter(|l| {
            l.name.to_ascii_lowercase().contains("natives")
                && vibauncher_lib::models::is_native_for_current_platform(&l.name)
        })
        .filter_map(|l| {
            l.downloads
                .as_ref()
                .and_then(|d| d.artifact.as_ref())
                .map(|a| (l, a.path.clone()))
        })
        .collect();

    let tmp = std::env::temp_dir().join("vibauncher-natives-test");
    let _ = std::fs::remove_dir_all(&tmp);
    natives::ensure_natives(&game_dir().join("libraries"), &tmp, &native_libs)
        .expect("natives extraction should succeed");

    for expected in ["lwjgl.dll", "SDL3.dll", "OpenAL.dll", "freetype.dll", "jemalloc.dll"] {
        assert!(
            tmp.join(expected).is_file(),
            "expected extracted native {expected}"
        );
    }
    assert!(tmp.join(".launcher-natives.json").is_file());

    // Second call must hit the cache (files untouched) and succeed.
    let before = std::fs::metadata(tmp.join("lwjgl.dll")).unwrap().modified().unwrap();
    natives::ensure_natives(&game_dir().join("libraries"), &tmp, &native_libs).unwrap();
    let after = std::fs::metadata(tmp.join("lwjgl.dll")).unwrap().modified().unwrap();
    assert_eq!(before, after);

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn installer_detects_fully_installed_26_3_and_fetches_manifest() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        // Manifest fetch over HTTPS (rustls).
        let manifest = vibauncher_lib::installer::fetch_version_manifest(
            &reqwest::Client::builder().build().unwrap(),
        )
        .await
        .expect("manifest fetch should succeed");
        assert!(manifest.versions.iter().any(|v| v.id == "26.3"));

        if !game_dir().join("versions/26.3/26.3.json").is_file() {
            eprintln!("skip: game dir not present");
            return;
        }
        use std::sync::{Arc, Mutex};
        let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let ev = events.clone();
        let t0 = Instant::now();
        let resolved = vibauncher_lib::installer::ensure_installed(
            game_dir(),
            "26.3".to_string(),
            move |p| {
                ev.lock().unwrap().push(format!(
                    "{}|{}|{}/{}",
                    p.stage, p.label, p.progress, p.total
                ));
            },
        )
        .await
        .expect("ensure_installed should pass on already-installed game");
        eprintln!("ensure_installed took {:?}", t0.elapsed());
        assert_eq!(resolved.id, "26.3");
        let events = events.lock().unwrap().clone();
        eprintln!("--- first events ---\n{}", events.iter().take(6).cloned().collect::<Vec<_>>().join("\n"));
        eprintln!("--- last events ---\n{}", events.iter().rev().take(4).cloned().collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"));
        assert!(events.iter().any(|e| e.starts_with("done|")));
    });
}

#[test]
fn installer_downloads_single_small_asset_with_sha1_check() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let client = reqwest::Client::builder().build().unwrap();
        // Pick a tiny well-known asset hash from the 26.3 asset index if present.
        let index_path = game_dir().join("assets/indexes/34.json");
        if !index_path.is_file() {
            eprintln!("skip: asset index not present");
            return;
        }
        let raw = std::fs::read_to_string(&index_path).unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let mut smallest: Option<(String, u64)> = None;
        for obj in v["objects"].as_object().unwrap().values() {
            let hash = obj["hash"].as_str().unwrap().to_string();
            let size = obj["size"].as_u64().unwrap();
            if size > 0 && smallest.as_ref().map(|(_, s)| size < *s).unwrap_or(true) {
                smallest = Some((hash, size));
            }
        }
        let (hash, size) = smallest.expect("index has objects");
        let url = format!("https://resources.download.minecraft.net/{}/{}", &hash[..2], hash);
        let tmp = std::env::temp_dir().join(format!("vibauncher-asset-test-{hash}"));
        let _ = std::fs::remove_file(&tmp);
        let downloaded = vibauncher_lib::installer::ensure_file(
            &client,
            &url,
            &tmp,
            Some(&hash),
            Some(size),
            true,
        )
        .await
        .expect("small asset download should succeed");
        assert!(downloaded);
        assert_eq!(std::fs::metadata(&tmp).unwrap().len(), size);
        // Second call must be a no-op (valid file already on disk).
        let downloaded_again = vibauncher_lib::installer::ensure_file(
            &client,
            &url,
            &tmp,
            Some(&hash),
            Some(size),
            true,
        )
        .await
        .unwrap();
        assert!(!downloaded_again);
        let _ = std::fs::remove_file(&tmp);
    });
}

#[test]
fn offline_launch_smoke_26_3() {
    if !game_dir().join("versions/26.3/26.3.json").is_file() {
        eprintln!("skip: game dir not present");
        return;
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    rt.block_on(async {
        let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let logs_for_cb = logs.clone();
        let exited: Arc<Mutex<Option<(Option<i32>, Option<String>)>>> = Arc::new(Mutex::new(None));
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
            version_id: "26.3".to_string(),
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
        let pid = vibauncher_lib::launcher::launch_game(
            game_dir(),
            "C:\\Program Files\\Java\\jdk-25.0.5.0.2\\bin\\java.exe".to_string(),
            session,
            options,
            move |line| logs_for_cb.lock().unwrap().push(line),
            move |payload| {
                *exited_for_cb.lock().unwrap() = Some((payload.code, payload.signal));
            },
        )
        .await
        .expect("launch_game should spawn the game process");

        let start = Instant::now();
        let mut reached = false;
        while start.elapsed() < Duration::from_secs(60) {
            let snapshot = logs.lock().unwrap().clone();
            let joined = snapshot.join("\n");
            if joined.contains("Setting user: OfflineTest")
                && joined.contains("Backend library: LWJGL")
            {
                reached = true;
                break;
            }
            if exited.lock().unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        let tail: Vec<String> = {
            let snapshot = logs.lock().unwrap();
            snapshot.iter().rev().take(30).cloned().collect::<Vec<_>>().into_iter().rev().collect()
        };

        // Always terminate the game process.
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();

        let exit_after = {
            let start = Instant::now();
            loop {
                if let Some(e) = exited.lock().unwrap().clone() {
                    break Some(e);
                }
                if start.elapsed() > Duration::from_secs(10) {
                    break None;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };

        eprintln!(
            "launch pid={pid} reached={reached} exit_after={exit_after:?}\n--- last logs ---\n{}",
            tail.join("\n")
        );
        assert!(reached, "game did not reach expected startup log lines");
        assert!(
            exit_after.is_some(),
            "game:exit callback should fire after killing process"
        );
    });
}

#[test]
fn profiles_save_load_and_instance_dir() {
    use vibauncher_lib::profiles::{self, Profile};
    let tmp = std::env::temp_dir().join(format!("vibauncher-profiles-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);

    let file = profiles::load_profiles(&tmp);
    assert_eq!(file.profiles.len(), 1);
    assert_eq!(file.profiles[0].id, "default");
    assert_eq!(file.active_id, "default");

    let new_profile = Profile {
        name: "Моды".to_string(),
        loader: "fabric".to_string(),
        game_version: "26.3".to_string(),
        version_id: "fabric-loader-0.20.1-26.3".to_string(),
        loader_version: "0.20.1".to_string(),
        separate_dir: true,
        instance_name: "Sky Block".to_string(),
        min_memory_mb: 2048,
        max_memory_mb: 6144,
        ..Profile::default()
    };
    let saved = profiles::upsert_profile(&tmp, new_profile).expect("save profile");
    assert_eq!(saved.profiles.len(), 2);
    let created = saved.profiles.iter().find(|p| p.name == "Моды").unwrap();
    assert!(!created.id.is_empty());
    assert_eq!(created.loader, "fabric");

    let dir = profiles::instance_dir(Path::new(r"D:\game"), created);
    assert!(dir.ends_with(Path::new("instances").join("sky_block")));

    let empty_name = profiles::upsert_profile(
        &tmp,
        Profile {
            name: "   ".to_string(),
            ..Profile::default()
        },
    );
    assert!(empty_name.is_err());

    let swapped = profiles::upsert_profile(
        &tmp,
        Profile {
            id: created.id.clone(),
            name: "Моды".to_string(),
            min_memory_mb: 8192,
            max_memory_mb: 2048,
            ..Profile::default()
        },
    )
    .unwrap();
    let fixed = swapped.profiles.iter().find(|p| p.id == created.id).unwrap();
    assert_eq!((fixed.min_memory_mb, fixed.max_memory_mb), (2048, 8192));

    let file2 = profiles::set_active(&tmp, &created.id).unwrap();
    assert_eq!(file2.active_id, created.id);
    let file3 = profiles::delete_profile(&tmp, &created.id).unwrap();
    assert_eq!(file3.profiles.len(), 1);
    assert_eq!(file3.active_id, "default");
    // The user may delete every build; the empty list is preserved on reload.
    let file4 = profiles::delete_profile(&tmp, "default").unwrap();
    assert!(file4.profiles.is_empty());
    assert!(file4.active_id.is_empty());
    assert!(profiles::set_active(&tmp, "default").is_err());

    let split = profiles::split_args("-Xms1G -Dfoo=\"a b\" 'x y'  plain");
    assert_eq!(split, vec!["-Xms1G", "-Dfoo=a b", "x y", "plain"]);

    let reloaded = profiles::load_profiles(&tmp);
    assert!(reloaded.profiles.is_empty());
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn servers_dat_roundtrip_and_upsert() {
    use vibauncher_lib::servers::{self, ServerEntry};
    let tmp = std::env::temp_dir().join(format!("vibauncher-servers-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);

    let servers = vec![ServerEntry {
        ip: "play.example.com".to_string(),
        name: "Пример".to_string(),
        icon: "iVBORw0KGgo=".to_string(),
        accept_textures: Some(1),
    }];
    servers::save_servers(&tmp, &servers).unwrap();
    let raw = std::fs::read(tmp.join("servers.dat")).unwrap();
    assert_eq!(raw[0], 0x0A, "root must be an uncompressed TAG_Compound");

    let loaded = servers::load_servers(&tmp).unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].name, "Пример");
    assert_eq!(loaded[0].ip, "play.example.com");
    assert_eq!(loaded[0].icon, "iVBORw0KGgo=");
    assert_eq!(loaded[0].accept_textures, Some(1));

    // Renaming keeps the icon, an empty name falls back to the address.
    let updated = servers::upsert_server(
        loaded,
        ServerEntry {
            ip: "play.example.com".to_string(),
            name: "Новое имя".to_string(),
            icon: String::new(),
            accept_textures: None,
        },
        None,
    );
    assert_eq!(updated.len(), 1);
    assert_eq!(updated[0].name, "Новое имя");
    assert_eq!(updated[0].icon, "iVBORw0KGgo=");

    let updated = servers::upsert_server(
        updated,
        ServerEntry {
            ip: "localhost:25565".to_string(),
            name: "  ".to_string(),
            ..Default::default()
        },
        None,
    );
    assert_eq!(updated.len(), 2);
    assert_eq!(updated[1].name, "localhost:25565");

    servers::save_servers(&tmp, &updated).unwrap();
    assert!(tmp.join("servers.dat_old").is_file());
    let reloaded = servers::load_servers(&tmp).unwrap();
    assert_eq!(reloaded.len(), 2);

    let removed = servers::remove_server(reloaded, "play.example.com");
    assert_eq!(removed.len(), 1);
    assert!(servers::sanitize_ip(" bad ip ").is_err());
    assert_eq!(servers::sanitize_ip(" play.example.com ").unwrap(), "play.example.com");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn fabric_install_and_launch_smoke_26_3() {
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
        let id = vibauncher_lib::mods::install_fabric(
            &client,
            &game_dir(),
            "26.3",
            Some("0.20.1"),
            &|_p| {},
        )
        .await
        .expect("fabric profile should install");
        assert_eq!(id, "fabric-loader-0.20.1-26.3");

        let effective = vibauncher_lib::installer::ensure_installed(
            game_dir(),
            id.clone(),
            |_p| {},
        )
        .await
        .expect("fabric version files should install");
        assert!(
            effective.main_class.contains("fabric"),
            "merged mainClass should come from Fabric profile: {}",
            effective.main_class
        );
        assert_eq!(effective.id, id);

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
            "C:\\Program Files\\Java\\jdk-25.0.5.0.2\\bin\\java.exe".to_string(),
            session,
            options,
            move |line| logs_for_cb.lock().unwrap().push(line),
            move |payload| {
                *exited_for_cb.lock().unwrap() = Some(payload.code);
            },
        )
        .await
        .expect("fabric launch should spawn the game process");

        let start = Instant::now();
        let mut reached = false;
        while start.elapsed() < Duration::from_secs(75) {
            let snapshot = logs.lock().unwrap().clone();
            let joined = snapshot.join("\n");
            if joined.contains("Fabric Loader")
                && joined.contains("Setting user: OfflineTest")
            {
                reached = true;
                break;
            }
            if exited.lock().unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        let tail: Vec<String> = {
            let snapshot = logs.lock().unwrap();
            snapshot
                .iter()
                .rev()
                .take(40)
                .cloned()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect()
        };
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
        let start = Instant::now();
        let mut exit_after = None;
        while start.elapsed() < Duration::from_secs(10) {
            if let Some(e) = exited.lock().unwrap().clone() {
                exit_after = Some(e);
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        eprintln!(
            "fabric launch pid={pid} reached={reached} exit_after={exit_after:?}\n--- last logs ---\n{}",
            tail.join("\n")
        );
        assert!(reached, "Fabric game did not reach expected startup log lines");
        assert!(exit_after.is_some(), "game:exit callback should fire");
    });
}

fn temp_game_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vibauncher-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_version_json(game_dir: &Path, id: &str, inherits_from: Option<&str>) {
    let dir = game_dir.join("versions").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let json = match inherits_from {
        Some(parent) => format!(r#"{{"id":"{id}","inheritsFrom":"{parent}"}}"#),
        None => format!(r#"{{"id":"{id}"}}"#),
    };
    std::fs::write(dir.join(format!("{id}.json")), json).unwrap();
}

#[test]
fn inherits_from_valid_chain_merges() {
    let tmp = temp_game_dir("inherits-ok");
    write_version_json(&tmp, "base", None);
    write_version_json(&tmp, "loader", Some("base"));

    let (effective, base_id) = launcher::load_effective_version(&tmp, "loader")
        .expect("valid inheritsFrom chain should load");
    assert_eq!(effective.id, "loader");
    assert_eq!(base_id, "base");
    assert!(effective.inherits_from.is_none());

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn inherits_from_cycle_is_rejected() {
    let tmp = temp_game_dir("inherits-cycle");
    write_version_json(&tmp, "a", Some("b"));
    write_version_json(&tmp, "b", Some("a"));

    let err = launcher::load_effective_version(&tmp, "a").unwrap_err();
    assert!(err.contains("Циклическая зависимость"), "{err}");
    assert!(err.contains("inheritsFrom"), "{err}");
    assert!(err.contains('a') && err.contains('b'), "{err}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn inherits_from_self_cycle_is_rejected() {
    let tmp = temp_game_dir("inherits-self-cycle");
    write_version_json(&tmp, "a", Some("a"));

    let err = launcher::load_effective_version(&tmp, "a").unwrap_err();
    assert!(err.contains("Циклическая зависимость"), "{err}");
    assert!(err.contains("a → a"), "{err}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn inherits_from_too_long_is_rejected() {
    let tmp = temp_game_dir("inherits-long");
    for i in 0..20 {
        let parent = if i == 19 {
            None
        } else {
            Some(format!("v{}", i + 1))
        };
        write_version_json(&tmp, &format!("v{i}"), parent.as_deref());
    }

    let err = launcher::load_effective_version(&tmp, "v0").unwrap_err();
    assert!(err.contains("Слишком длинная цепочка inheritsFrom"), "{err}");

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn required_java_major_follows_inherits_from() {
    let tmp = temp_game_dir("java-follow");
    let base_dir = tmp.join("versions").join("base");
    std::fs::create_dir_all(&base_dir).unwrap();
    std::fs::write(
        base_dir.join("base.json"),
        r#"{"id":"base","javaVersion":{"component":"java-runtime-25","majorVersion":25}}"#,
    )
    .unwrap();
    write_version_json(&tmp, "loader", Some("base"));

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let client = reqwest::Client::new();
        let major = vibauncher_lib::installer::required_java_major(&client, &tmp, "loader")
            .await
            .expect("java major should resolve without network");
        assert_eq!(major, Some(25));
    });

    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn required_java_major_cycle_is_rejected() {
    let tmp = temp_game_dir("java-cycle");
    write_version_json(&tmp, "a", Some("b"));
    write_version_json(&tmp, "b", Some("a"));

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let client = reqwest::Client::new();
        let err = vibauncher_lib::installer::required_java_major(&client, &tmp, "a")
            .await
            .unwrap_err();
        assert!(err.contains("Циклическая зависимость"), "{err}");
        assert!(err.contains("inheritsFrom"), "{err}");
        assert!(err.contains('a') && err.contains('b'), "{err}");
    });

    let _ = std::fs::remove_dir_all(&tmp);
}
