use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn temp_game(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vibauncher-probe-{tag}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Manual network smoke test for the stage-3 Minecraft Server List Ping.
/// Run with: cargo test --test loader_probe stage3_ping_probe -- --ignored --nocapture
#[test]
#[ignore]
fn stage3_ping_probe() {
    let status = vibauncher_lib::servers::ping_blocking("mc.hypixel.net").expect("ping");
    eprintln!(
        "ping: online={} version={:?} players={}/{} ping={:?} motd={:?} favicon={} error={:?}",
        status.online,
        status.version,
        status.players_online,
        status.players_max,
        status.ping_ms,
        status.motd,
        status.favicon.is_some(),
        status.error
    );
    assert!(status.online, "server should be online: {:?}", status.error);
    assert!(status.ping_ms.is_some());
    assert!(!status.version.is_empty());
    assert!(status.players_max > 0);
}

/// Manual network-heavy smoke test for the stage-2 loaders.
/// Run with: cargo test --test loader_probe -- --ignored --nocapture --test-threads=1
#[test]
#[ignore]
fn loaders_list_and_install_smoke() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let client = vibauncher_lib::installer::make_client().unwrap();
        let mc = "1.21.1";

        // List endpoints
        let quilt = vibauncher_lib::mods::list_quilt_loaders(&client, mc)
            .await
            .expect("quilt list");
        eprintln!("quilt list: {} first={:?}", quilt.len(), quilt.first());
        assert!(!quilt.is_empty());

        let neo = vibauncher_lib::mods::list_neoforge_versions(&client, mc)
            .await
            .expect("neoforge list");
        eprintln!("neoforge list: {} first={:?}", neo.len(), neo.first());
        assert!(!neo.is_empty());

        let legacy = vibauncher_lib::mods::list_neoforge_versions(&client, "1.20.1")
            .await
            .expect("neoforge legacy list");
        eprintln!("neoforge legacy list: {} first={:?}", legacy.len(), legacy.first());
        assert!(!legacy.is_empty());

        let of = vibauncher_lib::mods::list_optifine_versions(&client, mc)
            .await
            .expect("optifine list");
        eprintln!("optifine list: {} first={:?}", of.len(), of.first());
        assert!(!of.is_empty());

        // Quilt install
        let quilt_dir = temp_game("quilt");
        let events: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let ev = events.clone();
        let qid = vibauncher_lib::mods::install_quilt(
            &client,
            &quilt_dir,
            mc,
            Some(&quilt.first().unwrap().version),
            &move |p| ev.lock().unwrap().push(p.label),
        )
        .await
        .expect("quilt install");
        eprintln!("quilt installed: {qid}");
        assert!(quilt_dir.join("versions").join(&qid).join(format!("{qid}.json")).is_file());
        let _ = std::fs::remove_dir_all(&quilt_dir);

        let java = vibauncher_lib::java::find_java(Some(25));
        let java_path = java.path.expect("java 25");

        // OptiFine install
        let of_dir = temp_game("optifine");
        let ev = events.clone();
        let of_ver = of.first().unwrap().version.clone();
        let oid = vibauncher_lib::mods::install_optifine(
            &client,
            &of_dir,
            &java_path,
            mc,
            &of_ver,
            &move |p| ev.lock().unwrap().push(p.label),
        )
        .await
        .expect("optifine install");
        eprintln!("optifine installed: {oid}");
        assert!(of_dir.join("versions").join(&oid).join(format!("{oid}.json")).is_file());
        assert!(of_dir.join("versions").join(&oid).join(format!("{oid}.jar")).is_file());
        let libs = of_dir.join("libraries").join("optifine");
        assert!(libs.is_dir());
        eprintln!("optifine libs: {:?}", std::fs::read_dir(&libs).unwrap().flatten().map(|e| e.file_name()).collect::<Vec<_>>());
        let _ = std::fs::remove_dir_all(&of_dir);

        // NeoForge install (modern)
        let neo_dir = temp_game("neoforge");
        let ev = events.clone();
        let nv = neo.first().unwrap().version.clone();
        let nid = vibauncher_lib::mods::install_neoforge(
            &client,
            &neo_dir,
            &java_path,
            mc,
            &nv,
            &move |p| ev.lock().unwrap().push(p.label),
        )
        .await
        .expect("neoforge install");
        eprintln!("neoforge installed: {nid}");
        assert!(neo_dir.join("versions").join(&nid).join(format!("{nid}.json")).is_file());
        let _ = std::fs::remove_dir_all(&neo_dir);
        eprintln!("events tail: {:?}", events.lock().unwrap().iter().rev().take(8).collect::<Vec<_>>());
    });
}
