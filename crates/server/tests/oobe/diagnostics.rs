use super::*;
use axum::Extension;
use rosetta::oobe::{Dependency, Diagnostics, Snapshot, Streams};

const INSTALL: &str = "/api/oobe/install-dependencies";
const STREAM: &str = "/api/oobe/install-dependencies/stream";

fn observations() -> Snapshot {
    Snapshot {
        os_name: "Example OS".into(),
        os_type: "example".into(),
        os_version: "17".into(),
        architecture: "virtual-64".into(),
        processor: "Fixture CPU".into(),
        cpu_count: 8,
        hostname: "demo.invalid".into(),
        volume: "demo-volume".into(),
        python_path: "fixture-python".into(),
        memory_bytes: 4096 << 20,
        available_bytes: 1024 << 20,
        disk_bytes: 12 << 30,
        free_bytes: 2 << 30,
        database_ready: true,
        redis_ready: false,
        tools: [
            (
                "python".into(),
                Dependency {
                    available: true,
                    version: "3.13".into(),
                    required: ">=3.10".into(),
                    message: String::new(),
                },
            ),
            (
                "node".into(),
                Dependency {
                    available: false,
                    version: "16".into(),
                    required: ">=22".into(),
                    message: "模拟版本过低".into(),
                },
            ),
            (
                "ignored".into(),
                Dependency {
                    available: true,
                    version: "hidden".into(),
                    ..Default::default()
                },
            ),
        ]
        .into(),
        plan: Default::default(),
    }
}

#[tokio::test]
async fn projected_snapshot_units_thresholds_optional_checks_and_isolation() {
    let (base, _) = fresh().await;
    let rich = base
        .clone()
        .layer(Extension(Diagnostics::new(observations())));
    let mut low = observations();
    low.free_bytes -= 1;
    low.available_bytes -= 1;
    low.database_ready = false;
    low.redis_ready = true;
    let poor = base.clone().layer(Extension(Diagnostics::new(low)));
    let env = get(&rich, "/api/oobe/check", S::OK).await;
    assert_eq!(env["disk_free_gb"]["ok"], true);
    assert_eq!(env["disk_free_gb"]["used_gb"], 10);
    assert_eq!(env["memory_free_mb"]["usage_pct"], 75);
    assert_eq!(env["memory_free_mb"]["value"], 1024);
    assert_eq!(env["memory_free_mb"]["ok"], true);
    assert_eq!(env["database_connectivity"]["value"], true);
    assert_eq!(env["redis_connectivity"]["ok"], true);
    assert!(env["redis_connectivity"]["error"].is_string());
    assert_eq!(env["node_version"]["error"], "模拟版本过低");
    let less = get(&poor, "/api/oobe/check?memory=99999", S::OK).await;
    assert_eq!(less["success"], true);
    for key in ["disk_free_gb", "memory_free_mb", "database_connectivity"] {
        assert_eq!(less[key]["ok"], false);
        assert!(less[key]["error"].is_string());
    }
    assert_eq!(less["redis_connectivity"]["value"], true);
    let info = get(&poor, "/api/oobe/system-info", S::OK).await;
    assert_eq!(info["synthetic"], true);
    assert_eq!(info["os_type"], "example");
    assert_eq!(info["available_memory_mb"], 1024);
    assert_eq!(info["disk_free_gb"], 2);
    assert_eq!(info["hostname"], "demo.invalid");
    assert_eq!(info["python_version"], "3.13");
    assert_eq!(info["cpu_count"], 8);
    let deps = get(&rich, "/api/oobe/dependencies", S::OK).await;
    assert_eq!(deps.as_object().unwrap().len(), 11);
    assert!(deps.get("ignored").is_none());
    assert_eq!(deps["node"]["version"], "16");
    assert_eq!(deps["node"]["available"], false);
    assert_eq!(deps["python"]["required"], ">=3.10");
    get(
        &base,
        "/api/oobe/system-info?synthetic=true",
        S::NOT_IMPLEMENTED,
    )
    .await;
    post(
        &rich,
        INSTALL,
        json!({"plan":{"node":"99"}}),
        S::NOT_IMPLEMENTED,
    )
    .await;
    post(&base, INSTALL, json!({}), S::NOT_IMPLEMENTED).await;
}

#[tokio::test]
async fn dependency_plan_reports_mixed_outcomes_and_updates_only_synthetic_inventory() {
    let (base, db) = fresh().await;
    let mut snapshot = observations();
    snapshot.plan = [
        ("python".into(), None),
        ("node".into(), Some("22.4".into())),
        ("uv".into(), None),
        ("unlisted".into(), Some("excluded".into())),
    ]
    .into();
    let app = base
        .layer(Extension(Diagnostics::new(snapshot)))
        .layer(Extension(Streams::default()));
    send(
        &app,
        INSTALL,
        Some(("application/json", "{}", "http://127.0.0.1:18667")),
        S::FORBIDDEN,
    )
    .await;
    post(&app, "/api/oobe/install", json!({}), S::NOT_IMPLEMENTED).await;
    let live = send(&app, STREAM, None, S::OK).await;
    let result = post(&app, INSTALL, json!({"node":"99","extra":"ignored"}), S::OK).await;
    assert_eq!(result["synthetic"], true);
    assert_eq!(result["executed"], false);
    assert_eq!(result["total"], 3);
    assert_eq!(result["success"], 1);
    assert_eq!(result["failed"], 1);
    assert_eq!(result["skipped"], 1);
    assert_eq!(result["all_success"], false);
    assert_eq!(result["results"]["node"]["status"], "success");
    assert_eq!(result["results"]["python"]["status"], "skipped");
    assert_eq!(result["results"]["uv"]["status"], "failed");
    assert!(!result.to_string().contains("unlisted"));
    let frames = finish_stream(live).await;
    assert!(frames.contains(r#""percent":100"#) && frames.contains(r#""type":"error""#));
    let deps = get(&app, "/api/oobe/dependencies", S::OK).await;
    assert_eq!(deps["node"]["available"], true);
    assert_eq!(deps["node"]["version"], "22.4");
    assert_eq!(
        get(&app, "/api/oobe/check", S::OK).await["node_version"]["value"],
        "22.4"
    );
    let again = post(&app, INSTALL, json!({}), S::OK).await;
    assert_eq!(again["success"], 0);
    assert_eq!(again["skipped"], 2);
    assert!(!db.oobe_complete().await.unwrap());
}

#[tokio::test]
async fn simulated_project_batches_depend_on_the_same_observed_toolchain() {
    let (base, db) = fresh().await;
    let mut snapshot = observations();
    for job in ["uv", "backend", "frontend"] {
        snapshot.plan.insert(job.into(), Some("fixture".into()));
    }
    let app = base.layer(Extension(Diagnostics::new(snapshot)));
    let outcome = post(&app, INSTALL, json!({"pnpm":true}), S::OK).await;
    assert_eq!(outcome["success"], 2);
    assert_eq!(outcome["results"]["backend"]["status"], "success");
    assert_eq!(outcome["results"]["frontend"]["status"], "failed");
    let deps = get(&app, "/api/oobe/dependencies", S::OK).await;
    assert!(deps.get("backend").is_none() && deps.get("frontend").is_none());
    assert_eq!(deps["uv"]["available"], true);
    assert!(!db.oobe_complete().await.unwrap());
}

#[tokio::test]
async fn concurrent_simulations_serialize_and_success_replays_without_installing() {
    let (base, db) = fresh().await;
    let mut snap = observations();
    snap.plan.insert("uv".into(), Some("0.9".into()));
    let app = base
        .layer(Extension(Diagnostics::new(snap)))
        .layer(Extension(Streams::default()));
    let (a, b) = tokio::join!(
        post(&app, INSTALL, json!({}), S::OK),
        post(&app, INSTALL, json!({}), S::OK)
    );
    assert_eq!(
        a["success"].as_u64().unwrap() + b["success"].as_u64().unwrap(),
        1
    );
    assert_eq!(a["all_success"], true);
    assert_eq!(b["all_success"], true);
    let replay = finish_stream(send(&app, STREAM, None, S::OK).await).await;
    assert!(replay.contains(r#""type":"done""#) && replay.contains(r#""synthetic":true"#));
    assert!(!replay.contains("admin_url"));
    assert_eq!(
        get(&app, "/api/oobe/check", S::OK).await["uv_installed"]["ok"],
        true
    );
    assert!(!db.oobe_complete().await.unwrap());
}
