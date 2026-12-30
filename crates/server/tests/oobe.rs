//! In-process setup only. Never invoke an installer or connect to a probe target.
#[path = "oobe/diagnostics.rs"]
mod diagnostics;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode as S, header},
    response::Response,
};
use rosetta_database::Database;
use serde_json::{Value, json};
use sqlx::Connection;
use tower::ServiceExt;

const ORIGIN: &str = "http://127.0.0.1:18666";

async fn fresh() -> (Router, Database) {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    (rosetta::app(db.clone(), ORIGIN).await.unwrap(), db)
}

async fn send(app: &Router, path: &str, post: Option<(&str, &str, &str)>, expected: S) -> Response {
    let req = if let Some((kind, body, origin)) = post {
        Request::post(path)
            .header(header::CONTENT_TYPE, kind)
            .header(header::ORIGIN, origin)
            .body(Body::from(body.to_owned()))
    } else {
        Request::get(path).body(Body::empty())
    }
    .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), expected, "{path}");
    assert!(
        response.headers()[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    response
}

async fn text(response: Response) -> String {
    let bytes = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

async fn get(app: &Router, path: &str, expected: S) -> Value {
    serde_json::from_str(&text(send(app, path, None, expected).await).await).unwrap()
}

async fn post(app: &Router, path: &str, input: Value, expected: S) -> Value {
    let body = input.to_string();
    let response = send(
        app,
        path,
        Some(("application/json", &body, ORIGIN)),
        expected,
    )
    .await;
    serde_json::from_str(&text(response).await).unwrap()
}

#[tokio::test]
async fn draft_is_atomic_sanitized_and_reset_cannot_create_an_owner() {
    let (app, db) = fresh().await;
    let start = get(&app, "/api/oobe/status", S::OK).await;
    assert_eq!(start["oobe_complete"], false);
    assert_eq!(start["state"]["current_step"], 1);
    assert_eq!(start["state"]["total_steps"], 5);
    get(&app, "/api/blog/posts", S::SERVICE_UNAVAILABLE).await;
    send(
        &app,
        "/api/oobe/environment",
        Some((
            "application/json",
            r#"{"environment":"production"}"#,
            "http://127.0.0.1:18667",
        )),
        S::FORBIDDEN,
    )
    .await;
    post(
        &app,
        "/api/oobe/environment",
        json!({"environment":"staging"}),
        S::BAD_REQUEST,
    )
    .await;
    post(
        &app,
        "/api/oobe/database-config",
        json!({"db_type":"postgresql","db_user":""}),
        S::BAD_REQUEST,
    )
    .await;
    post(
        &app,
        "/api/oobe/site-config",
        json!({"site_name":"draft"}),
        S::BAD_REQUEST,
    )
    .await;
    post(
        &app,
        "/api/oobe/admin-account",
        json!({"username":"x","email":"a@example.invalid","password":"short"}),
        S::BAD_REQUEST,
    )
    .await;
    assert_eq!(get(&app, "/api/oobe/status", S::OK).await, start);

    let db_input = json!({"db_type":"sqlite","redis_enabled":true,"db_password":"private-db","redis_password":"private-redis","db_path":"private-path"});
    let db_reply = post(&app, "/api/oobe/database-config", db_input, S::OK).await;
    assert!(!db_reply.to_string().contains("private-"));
    let (env, site, admin) = tokio::join!(
        post(
            &app,
            "/api/oobe/environment",
            json!({"environment":"production"}),
            S::OK
        ),
        post(
            &app,
            "/api/oobe/site-config",
            json!({"site_name":"Journal","site_email":"private-site@example.invalid","enable_comments":false}),
            S::OK
        ),
        post(
            &app,
            "/api/oobe/admin-account",
            json!({"username":"candidate","email":"private-admin@example.invalid","password":"private-value"}),
            S::OK
        )
    );
    for value in [env, site, admin] {
        assert_eq!(value["success"], true);
    }
    let state = get(&app, "/api/oobe/state", S::OK).await;
    assert_eq!(state["admin_config"]["nickname"], "candidate");
    assert_eq!(state["database_config"]["db_type"], "postgresql");
    assert_eq!(state["database_config"]["redis_enabled"], true);
    assert_eq!(state["site_config"]["enable_comments"], false);
    assert_eq!(state["site_config"]["site_name"], "Journal");
    assert_eq!(state["environment"], "production");
    assert!(!state.to_string().contains("private-"));
    assert!(
        !get(&app, "/api/oobe/status", S::OK)
            .await
            .to_string()
            .contains("private-")
    );
    post(
        &app,
        "/api/oobe/site-config",
        json!({"site_name":"","site_email":"a@example.invalid"}),
        S::BAD_REQUEST,
    )
    .await;
    assert_eq!(get(&app, "/api/oobe/state", S::OK).await, state);
    for _ in 0..2 {
        assert_eq!(
            post(&app, "/api/oobe/reset", json!({}), S::OK).await["scope"],
            "draft"
        );
        assert_eq!(get(&app, "/api/oobe/status", S::OK).await, start);
    }
    assert!(db.user(1).await.unwrap().is_none());
    assert!(!db.oobe_complete().await.unwrap());
}

#[tokio::test]
async fn username_is_syntax_only() {
    let (app, _) = fresh().await;
    for (name, ok) in [
        ("ab", false),
        ("a-b", true),
        ("a_b", true),
        ("---", false),
        ("abc%20d", false),
        ("abcdefghijklmnopqrst", true),
        ("abcdefghijklmnopqrstu", false),
    ] {
        let value = get(
            &app,
            &format!("/api/oobe/check-username?username={name}"),
            S::OK,
        )
        .await;
        assert_eq!(value["available"], ok);
        assert!(value.get("data").is_none());
    }
    get(&app, "/api/oobe/check-username", S::BAD_REQUEST).await;
}

#[tokio::test]
async fn committed_marker_closes_drafts_without_restarting_or_running_setup() -> anyhow::Result<()>
{
    // Share a named in-memory database with the independent fixture connection.
    let url = format!(
        "sqlite:file:rosetta-v66-{:016x}?mode=memory&cache=shared",
        rand::random::<u64>()
    );
    let db = Database::connect(&url).await?;
    let app = rosetta::app(db.clone(), ORIGIN).await?;
    post(
        &app,
        "/api/oobe/environment",
        json!({"environment":"production"}),
        S::OK,
    )
    .await;
    let mut fixture = sqlx::SqliteConnection::connect(&url).await?;
    sqlx::query("INSERT INTO site(id,name) VALUES (1,'synthetic')")
        .execute(&mut fixture)
        .await?;
    fixture.close().await?;
    for router in [&app, &rosetta::app(db.clone(), ORIGIN).await?] {
        let status = get(router, "/api/oobe/status", S::OK).await;
        assert_eq!(status["oobe_complete"], true);
        assert!(status["state"].is_null());
        assert_eq!(
            get(router, "/api/oobe/state", S::CONFLICT).await["error_code"],
            "OOBE_ALREADY_COMPLETED"
        );
        for (path, body) in [
            ("environment", json!({"environment":"development"})),
            ("database-config", json!({})),
            ("site-config", json!({})),
            (
                "admin-account",
                json!({"username":"x","email":"","password":""}),
            ),
        ] {
            assert_eq!(
                post(router, &format!("/api/oobe/{path}"), body, S::CONFLICT).await["error_code"],
                "OOBE_ALREADY_COMPLETED"
            );
        }
        post(router, "/api/oobe/reset", json!({}), S::FORBIDDEN).await;
        get(router, "/api/oobe/test-database", S::CONFLICT).await;
        get(router, "/api/oobe/install/stream", S::CONFLICT).await;
        get(router, "/api/oobe/install-dependencies/stream", S::CONFLICT).await;
        let mut snapshot = rosetta::oobe::Snapshot::default();
        snapshot.plan.insert("uv".into(), Some("1".into()));
        let injected = router
            .clone()
            .layer(axum::Extension(rosetta::oobe::Diagnostics::new(snapshot)));
        post(
            &injected,
            "/api/oobe/install-dependencies",
            json!({}),
            S::CONFLICT,
        )
        .await;
        assert_eq!(
            get(&injected, "/api/oobe/dependencies", S::OK).await["uv"]["available"],
            false
        );
        let redirect = send(router, "/ja/setup", None, S::SEE_OTHER).await;
        assert_eq!(redirect.headers()[header::LOCATION], "/ja/login");
        post(router, "/api/oobe/test-database", json!({}), S::CONFLICT).await;
        post(router, "/api/oobe/preflight", json!({}), S::OK).await;
        get(router, "/api/oobe/check-username?username=abc", S::OK).await;
    }
    assert!(db.oobe_complete().await?);
    Ok(())
}

fn sample(app: &Router, postgres: rosetta::oobe::Probe) -> Router {
    app.clone().layer(axum::Extension(rosetta::oobe::Synthetic {
        postgres,
        node_available: true,
    }))
}

#[tokio::test]
async fn diagnostic_snapshots_require_server_injection() {
    let (app, _) = fresh().await;
    for path in ["check", "dependencies", "system-info"] {
        let url = format!("/api/oobe/{path}?synthetic=true");
        assert_eq!(
            get(&app, &url, S::NOT_IMPLEMENTED).await["error_code"],
            "OOBE_DISABLED"
        );
    }
    let injected = sample(&app, rosetta::oobe::Probe::Rejected);
    let check = get(&injected, "/api/oobe/check", S::OK).await;
    assert_eq!(check["synthetic"], true);
    assert_eq!(check["node_version"]["ok"], true);
    assert_eq!(check["database_connectivity"]["ok"], false);
    assert!(check["uv_version"]["error"].is_string());
    let deps = get(&injected, "/api/oobe/dependencies", S::OK).await;
    assert_eq!(deps["synthetic"], true);
    for key in [
        "python",
        "uv",
        "node",
        "pnpm",
        "postgresql",
        "redis",
        "npm",
        "pip",
        "sqlite",
    ] {
        assert!(deps[key]["available"].is_boolean());
    }
    assert_eq!(deps["node"]["available"], true);
    assert_eq!(deps["uv"]["available"], false);
    let info = get(&injected, "/api/oobe/system-info", S::OK).await;
    assert_eq!(info["synthetic"], true);
    assert_eq!(info["hostname"], "fixture.invalid");
}

#[tokio::test]
async fn test_database_is_offline_and_never_returns_connection_secrets() {
    use rosetta::oobe::Probe;
    let (app, _) = fresh().await;
    let path = "/api/oobe/test-database";
    let old = get(&app, path, S::OK).await;
    assert_eq!(old["success"], true);
    assert!(old.get("code").is_none());
    get(
        &app,
        &format!("{path}?db_password=redacted"),
        S::BAD_REQUEST,
    )
    .await;
    let sqlite = post(
        &app,
        path,
        json!({"db_path":"example.db","db_password":"unused"}),
        S::OK,
    )
    .await;
    assert_eq!(sqlite["code"], "DB_OK");
    assert_eq!(sqlite["database_url"], "sqlite+aiosqlite:///example.db");
    assert_eq!(sqlite["checked"], false);
    post(&app, path, json!({"db_path":"../file"}), S::BAD_REQUEST).await;
    let pg = json!({"db_type":"postgresql","db_host":"127.0.0.1","db_port":5433,"db_user":"private-user","db_password":"private-value"});
    let blocked = post(&app, path, pg.clone(), S::OK).await;
    assert_eq!(blocked["success"], false);
    assert_eq!(blocked["code"], "DB_PROBE_DISABLED");
    assert_eq!(blocked["checked"], false);
    for (probe, success, code) in [
        (Probe::Ready, true, "DB_OK"),
        (Probe::MissingDatabase, true, "DB_NOT_EXIST"),
        (Probe::Rejected, false, "DB_AUTH_FAILED"),
    ] {
        let injected = sample(&app, probe);
        let res = post(&injected, path, pg.clone(), S::OK).await;
        assert_eq!(res["success"], success);
        assert_eq!(res["code"], code);
        assert_eq!(res["synthetic"], true);
        assert!(res["database_url"].is_null());
        assert!(!res.to_string().contains("private-"));
    }
    for (host, port) in [("other.invalid", 5432), ("127.0.0.1", 1234)] {
        post(
            &app,
            path,
            json!({"db_type":"postgresql","db_host":host,"db_port":port}),
            S::BAD_REQUEST,
        )
        .await;
    }
}

#[tokio::test]
async fn preflight_collects_errors_and_distinguishes_warnings_without_mutation() {
    use rosetta::oobe::Probe;
    let (app, db) = fresh().await;
    let start = get(&app, "/api/oobe/state", S::OK).await;
    let path = "/api/oobe/preflight";
    let input = json!({"site_name":" ","admin_username":"bad name","admin_email":"invalid","admin_password":"short","site_url":"invalid","db_path":"","db_name":""});
    let bad = post(&app, path, input, S::OK).await;
    assert_eq!(bad["ok"], false);
    let codes: Vec<_> = bad["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        codes,
        [
            "USERNAME_INVALID",
            "EMAIL_INVALID",
            "PASSWORD_TOO_SHORT",
            "SITE_URL_INVALID",
            "SITE_NAME_EMPTY",
            "DB_PATH_EMPTY"
        ]
    );
    assert_eq!(bad["database"]["code"], "DB_SQLITE_NO_PROBE");
    let skipped = post(
        &app,
        path,
        json!({"check_database":false,"database_type":"postgresql"}),
        S::OK,
    )
    .await;
    assert_eq!(skipped["database"]["code"], "DB_SKIPPED");
    let pg = json!({"database_type":"postgresql","db_user":"fixture","site_url":ORIGIN});
    let warned = post(
        &sample(&app, Probe::MissingDatabase),
        path,
        pg.clone(),
        S::OK,
    )
    .await;
    assert_eq!(warned["ok"], true);
    assert_eq!(warned["issues"][0]["code"], "SITE_URL_INSECURE");
    assert_eq!(warned["issues"][1]["code"], "DB_NOT_EXIST");
    assert_eq!(warned["database"]["synthetic"], true);
    let failed = post(&sample(&app, Probe::Rejected), path, pg, S::OK).await;
    assert_eq!(failed["ok"], false);
    assert_eq!(failed["database"]["code"], "DB_AUTH_FAILED");
    let missing = post(
        &app,
        path,
        json!({"database_type":"postgresql","db_name":""}),
        S::OK,
    )
    .await;
    assert_eq!(missing["issues"][0]["code"], "DB_USER_EMPTY");
    assert_eq!(missing["issues"][1]["code"], "DB_NAME_EMPTY");
    assert_eq!(get(&app, "/api/oobe/state", S::OK).await, start);
    assert!(!db.oobe_complete().await.unwrap());
}

#[tokio::test]
async fn streams_replay_then_deliver_live_frames_without_crossing_channels() {
    use rosetta::oobe::{Progress, Streams};
    let (app, db) = fresh().await;
    let streams = Streams::default();
    let install = "/api/oobe/install/stream?sid=sample";
    let deps = "/api/oobe/install-dependencies/stream?sid=sample";
    get(&app, install, S::NOT_IMPLEMENTED).await;
    let app = app.layer(axum::Extension(streams.clone()));
    get(
        &app,
        "/api/oobe/install/stream?sid=bad%20id",
        S::BAD_REQUEST,
    )
    .await;
    assert!(streams.install.publish(Progress::Step(20)));
    let first = send(&app, install, None, S::OK).await;
    assert_eq!(first.headers()["x-accel-buffering"], "no");
    assert_eq!(first.headers()[header::CONTENT_TYPE], "text/event-stream");
    let second = send(&app, deps, None, S::OK).await;
    assert!(streams.dependencies.publish(Progress::Error));
    assert!(streams.install.publish(Progress::Step(80)));
    assert!(streams.install.publish(Progress::Done));
    assert!(!streams.install.publish(Progress::Step(90)));
    let a = finish_stream(first).await;
    assert!(a.contains("event: connected") && a.contains(r#""buffered":1"#));
    assert!(a.contains(r#""sid":"sample""#));
    assert!(a.contains(r#""percent":20"#) && a.contains(r#""percent":80"#));
    assert!(
        a.contains(r#""type":"done""#) && a.contains("admin_url") && a.contains("frontend_url")
    );
    assert!(!a.contains(r#""type":"error""#));
    let b = finish_stream(second).await;
    assert!(b.contains(r#""buffered":0"#) && b.contains(r#""type":"error""#));
    assert!(!b.contains("percent"));
    let replay = finish_stream(send(&app, install, None, S::OK).await).await;
    assert!(replay.contains(r#""buffered":3"#));
    assert!(!db.oobe_complete().await.unwrap());
}

async fn finish_stream(response: Response) -> String {
    tokio::time::timeout(std::time::Duration::from_secs(3), text(response))
        .await
        .unwrap()
}

#[tokio::test]
async fn stream_bounds_and_reset_terminate_old_subscribers() {
    use rosetta::oobe::{Progress, Streams};
    let (app, _) = fresh().await;
    let streams = Streams::default();
    let app = app.layer(axum::Extension(streams.clone()));
    let path = "/api/oobe/install/stream";
    let waiting = send(&app, path, None, S::OK).await;
    for n in 1..=80 {
        streams.install.publish(Progress::Step(n));
    }
    streams.install.publish(Progress::Error);
    let replay = finish_stream(send(&app, path, None, S::OK).await).await;
    assert!(replay.contains(r#""buffered":64"#));
    assert!(finish_stream(waiting).await.contains(r#""type":"error""#));
    post(&app, "/api/oobe/reset", json!({}), S::OK).await;
    let fresh = send(&app, path, None, S::OK).await;
    post(&app, "/api/oobe/reset", json!({}), S::OK).await;
    let closed = finish_stream(fresh).await;
    assert!(closed.contains(r#""buffered":0"#));
    assert!(closed.contains(r#""type":"error""#));
}

#[tokio::test]
async fn four_languages_review_without_echoing_password_or_applying_setup() {
    let (app, db) = fresh().await;
    let form = "application/x-www-form-urlencoded";
    for (prefix, title, action) in [
        ("", "创建你的博客", "完成安装"),
        ("/en", "Create your blog", "Finish setup"),
        ("/ja", "ブログを作成", "セットアップを完了"),
        ("/zh_Hant", "建立你的部落格", "完成安裝"),
    ] {
        let path = format!("{prefix}/setup");
        let review = format!("{path}/preflight");
        let page = text(send(&app, &path, None, S::OK).await).await;
        assert!(page.contains(title) && page.contains("noindex, follow"));
        assert!(page.contains(&format!("action=\"{review}\"")));
        assert!(page.contains("SQLite") && page.contains(ORIGIN));
        assert!(page.contains("type=\"password\"") && !page.contains(action));
        let input = "site_name=Journal&username=author&password=Aa9SyntheticOnly";
        send(
            &app,
            &review,
            Some((form, input, "http://127.0.0.1:18667")),
            S::FORBIDDEN,
        )
        .await;
        let invalid = text(
            send(
                &app,
                &review,
                Some((
                    form,
                    "site_name=%3Cb%3Ebad%3C%2Fb%3E&username=x&password=private-test",
                    ORIGIN,
                )),
                S::UNPROCESSABLE_ENTITY,
            )
            .await,
        )
        .await;
        assert!(invalid.contains("role=\"alert\""));
        assert!(!invalid.contains("private-test") && !invalid.contains("<b>bad</b>"));
        let ready = text(send(&app, &review, Some((form, input, ORIGIN)), S::OK).await).await;
        assert!(ready.contains(action) && ready.contains(&format!("action=\"{path}\"")));
        assert!(ready.contains("Journal") && ready.contains("author"));
        assert!(!ready.contains("Aa9SyntheticOnly"));
    }
    assert!(!db.oobe_complete().await.unwrap());
    assert!(db.user(1).await.unwrap().is_none());
}

#[tokio::test]
async fn setup_can_discard_escaped_draft_in_the_same_language() {
    let (app, _) = fresh().await;
    post(
        &app,
        "/api/oobe/site-config",
        json!({"site_name":"<b>Draft</b>","site_email":"private@example.invalid"}),
        S::OK,
    )
    .await;
    let page = text(send(&app, "/en/setup", None, S::OK).await).await;
    assert!(page.contains("Draft") && page.contains("/en/setup/reset"));
    assert!(!page.contains("<b>Draft</b>") && !page.contains("private@example.invalid"));
    let response = send(
        &app,
        "/en/setup/reset",
        Some(("application/x-www-form-urlencoded", "", ORIGIN)),
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(response.headers()[header::LOCATION], "/en/setup");
    let page = text(send(&app, "/en/setup", None, S::OK).await).await;
    assert!(!page.contains("Draft") && !page.contains("/en/setup/reset"));
}
