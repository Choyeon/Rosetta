use super::*;
#[path = "runtime/visits.rs"]
mod visits;

#[tokio::test]
async fn readiness_follows_installation_and_database_availability() -> anyhow::Result<()> {
    const READY: &str = "/api/v1/system/ready";
    const LIVE: &str = "/api/v1/system/health";
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("readiness.db").display());
    let db = Database::connect(&url).await?;
    let client = Client {
        app: rosetta::app(db, ORIGIN).await?,
        cookie: None,
    };
    assert_eq!(client.data(LIVE).await["status"], "ok");
    let before = client.get(READY, StatusCode::SERVICE_UNAVAILABLE).await;
    assert_eq!(
        serde_json::from_str::<Value>(&before)?["error_code"],
        "NOT_READY"
    );
    let _owner = Client::install_router(client.app.clone()).await;
    assert_eq!(client.data(READY).await["status"], "ready");
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("ALTER TABLE site RENAME TO unavailable")
        .execute(&pool)
        .await?;
    assert_eq!(client.data(LIVE).await["status"], "ok");
    let offline = client
        .request(
            Method::GET,
            READY,
            None,
            None,
            StatusCode::SERVICE_UNAVAILABLE,
        )
        .await;
    assert_eq!(offline.body, before);
    assert!(
        offline.headers[header::CACHE_CONTROL]
            .to_str()?
            .contains("no-store")
    );
    sqlx::query("ALTER TABLE unavailable RENAME TO site")
        .execute(&pool)
        .await?;
    assert_eq!(client.data(READY).await["status"], "ready");
    Ok(())
}

#[tokio::test]
async fn registered_shortcode_renders_escaped_values_and_can_be_removed() {
    use StatusCode as S;

    let client = Client::installed_owner().await;
    let registered = client
        .post(
            "/api/admin/shortcodes/register",
            &json!({
                "tag": "notice",
                "replacement": "<strong>{content}</strong> {name}",
                "description": "A safe notice"
            }),
            S::OK,
        )
        .await;
    let registered_json: Value = serde_json::from_str(&registered.body).unwrap();
    assert_eq!(registered_json["success"], true);
    assert_eq!(registered_json["data"]["persisted"], 1);

    let rendered = client
        .post(
            "/api/shortcodes/render",
            &json!({"content":"[notice name=\"<Bob>\"]a < b[/notice]"}),
            S::OK,
        )
        .await;
    let rendered_json: Value = serde_json::from_str(&rendered.body).unwrap();
    assert_eq!(
        rendered_json["data"]["rendered"],
        "<strong>a &lt; b</strong> &lt;Bob&gt;"
    );

    let deleted = client
        .request(
            Method::DELETE,
            "/api/admin/shortcodes/notice",
            Some(ORIGIN),
            None,
            S::OK,
        )
        .await;
    let deleted_json: Value = serde_json::from_str(&deleted.body).unwrap();
    assert_eq!(deleted_json["data"]["was_registered"], true);
    let after_delete = client
        .post(
            "/api/shortcodes/render",
            &json!({"content":"[notice /]"}),
            S::OK,
        )
        .await;
    let after_delete_json: Value = serde_json::from_str(&after_delete.body).unwrap();
    assert_eq!(after_delete_json["data"]["rendered"], "[notice /]");
}

#[tokio::test]
async fn shortcode_registry_is_private_to_each_application() {
    use StatusCode as S;

    let first = Client::installed_owner().await;
    first
        .post(
            "/api/admin/shortcodes/register",
            &json!({"tag":"private_tag","replacement":"private"}),
            S::OK,
        )
        .await;
    let second = Client::installed_owner().await;
    let listed = second.get("/api/admin/shortcodes", S::OK).await;
    let listed_json: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(listed_json["data"]["count"], 0);
}

#[tokio::test]
async fn performance_endpoints_return_bounded_runtime_metrics() {
    use StatusCode as S;

    let client = Client::installed_owner().await;
    let summary: Value =
        serde_json::from_str(&client.get("/api/admin/performance/summary", S::OK).await).unwrap();
    assert!(summary["last_24h"]["total_requests"].as_u64().unwrap() > 0);
    assert!(summary["last_7d"]["slow_endpoints"].is_array());

    let slow: Value = serde_json::from_str(
        &client
            .get("/api/admin/performance/slow?limit=2", S::OK)
            .await,
    )
    .unwrap();
    assert!(slow.is_array());
    assert!(slow.as_array().unwrap().len() <= 2);

    let storage: Value =
        serde_json::from_str(&client.get("/api/admin/performance/storage", S::OK).await).unwrap();
    assert!(storage["total_count"].as_u64().unwrap() > 0);
    assert!(storage["status_breakdown"].is_array());

    let cleanup = client
        .request(
            Method::DELETE,
            "/api/admin/performance/cleanup?days=365",
            Some(ORIGIN),
            None,
            S::OK,
        )
        .await;
    let cleanup_json: Value = serde_json::from_str(&cleanup.body).unwrap();
    assert_eq!(cleanup_json["success"], true);
    assert!(cleanup_json["remaining_count"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn monitoring_snapshot_endpoints_keep_the_legacy_shapes_and_staff_boundary() {
    use StatusCode as S;

    let owner = Client::installed_owner().await;
    let visitor = owner.visitor();
    let (editor, _) = users::add(&owner, "monitoringreader", "editor").await;

    let health: Value =
        serde_json::from_str(&visitor.get("/api/monitoring/health", S::OK).await).unwrap();
    assert_eq!(health["status"], "degraded");
    assert!(health["checks"]["database"]["error"].is_string());

    for path in [
        "/api/monitoring/stats",
        "/api/monitoring/visits/summary",
        "/api/monitoring/performance?period=15",
        "/api/monitoring/performance/summary",
        "/api/monitoring/database",
        "/api/monitoring/cache",
        "/api/monitoring/trends?days=3",
    ] {
        visitor.get(path, S::UNAUTHORIZED).await;
        editor.get(path, S::FORBIDDEN).await;
    }

    let stats: Value =
        serde_json::from_str(&owner.get("/api/monitoring/stats", S::OK).await).unwrap();
    assert!(stats["requests"]["total_requests"].as_u64().unwrap() > 0);
    assert_eq!(stats["database"]["users_count"], 0);
    assert_eq!(stats["memory"]["rss_mb"], 0.0);

    let latency: Value = serde_json::from_str(
        &owner
            .get("/api/monitoring/performance?period=15", S::OK)
            .await,
    )
    .unwrap();
    assert!(latency["sample_count"].as_u64().unwrap() > 0);
    assert!(latency["error_rate"].is_number());

    let trends: Value =
        serde_json::from_str(&owner.get("/api/monitoring/trends?days=3", S::OK).await).unwrap();
    assert_eq!(trends["posts"].as_array().unwrap().len(), 3);
    assert_eq!(trends["visits"].as_array().unwrap().len(), 3);

    owner
        .get(
            "/api/monitoring/performance?period=0",
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    owner
        .get("/api/monitoring/trends?days=31", S::UNPROCESSABLE_ENTITY)
        .await;
    owner.get("/api/monitoring/visits", S::NOT_FOUND).await;
    owner
        .get("/api/monitoring/pageviews", S::METHOD_NOT_ALLOWED)
        .await;
}

#[tokio::test]
async fn monitoring_page_is_staff_only_in_all_four_locales() {
    use StatusCode as S;

    let owner = Client::installed_owner().await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let path = format!("{prefix}/admin/tools/monitoring");
        let anonymous = owner
            .visitor()
            .request(Method::GET, &path, None, None, S::SEE_OTHER)
            .await;
        assert_eq!(
            anonymous.headers[header::LOCATION],
            format!("{prefix}/login")
        );
        let page = owner.get(&path, S::OK).await;
        assert!(
            page.contains("系统监控")
                || page.contains("System monitoring")
                || page.contains("システム監視")
                || page.contains("系統監控")
        );
        assert!(page.contains("10,000"));
        assert!(page.contains("noindex, follow"));
    }
}

#[tokio::test]
async fn monitoring_health_remains_public_before_site_installation() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let client = Client {
        app: rosetta::app(db, ORIGIN).await.unwrap(),
        cookie: None,
    };
    let health = client.get("/api/monitoring/health", StatusCode::OK).await;
    assert!(health.contains("degraded"));
}

#[tokio::test]
async fn api_root_negotiates_legacy_navigation_without_replacing_the_homepage() {
    let client = Client::installed_owner().await.visitor();
    for (accept, json_requested) in [
        ("application/json", true),
        ("Application/JSON; charset=utf-8", true),
        ("text/html", false),
        ("application/json;q=0, text/html", false),
        ("application/jsonp", false),
    ] {
        let response = client
            .app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/")
                    .header(header::ACCEPT, accept)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert!(
            response
                .headers()
                .get_all(header::VARY)
                .iter()
                .any(|v| v.as_bytes().eq_ignore_ascii_case(b"accept"))
        );
        let body = to_bytes(response.into_body(), 512 * 1024).await.unwrap();
        if json_requested {
            let root: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                root,
                json!({"name":"Field notes","version":env!("CARGO_PKG_VERSION"),"docs":null,"api":"/api","health":"/api/v1/system/health"})
            );
            client
                .get(root["health"].as_str().unwrap(), StatusCode::OK)
                .await;
        } else {
            assert!(String::from_utf8_lossy(&body).contains("<html"));
        }
    }
}

const LIST: &str = "/api/admin/shortcodes";
const REGISTER: &str = "/api/admin/shortcodes/register";
const RENDER: &str = "/api/shortcodes/render";
const CLEAN: &str = "/api/admin/performance/cleanup";
const SLOW: &str = "/api/admin/performance/slow";
const SHORT_PAGE: &str = "/admin/system/shortcodes";
const PERF_PAGE: &str = "/admin/tools/performance";

#[tokio::test]
async fn registry_rejects_oversized_serialized_snapshots_without_partial_writes() {
    use StatusCode as S;
    let c = Client::installed_owner().await;
    // JSON expands newlines, so count serialized bytes rather than source characters.
    for i in 0..10 {
        let data = json!({"tag":format!("t{i}"),"replacement":"\n".repeat(50_000)});
        c.post(REGISTER, &data, S::OK).await;
    }
    invalid(
        c.post(
            REGISTER,
            &json!({"tag":"extra","replacement":"\n".repeat(50_000)}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await,
    );
    assert_eq!(c.data(LIST).await["persisted"], 10);
    assert_eq!(
        body(c.post(RENDER, &json!({"content":"[extra /]"}), S::OK).await)["data"]["rendered"],
        "[extra /]"
    );
}

#[tokio::test]
async fn four_locale_tools_are_staff_only_private_and_link_to_the_same_page() {
    use StatusCode as S;
    let c = Client::installed_owner().await;
    let (editor, _) = users::add(&c, "toolswriter", "editor").await;
    for (prefix, code, short, perf) in [
        ("", "zh-CN", "短代码", "性能监控"),
        ("/en", "en", "Shortcodes", "Performance"),
        ("/ja", "ja", "ショートコード", "パフォーマンス"),
        ("/zh_Hant", "zh-Hant", "短代碼", "效能監控"),
    ] {
        for (path, title) in [(SHORT_PAGE, short), (PERF_PAGE, perf)] {
            let url = format!("{prefix}{path}");
            let anon = c
                .visitor()
                .request(Method::GET, &url, None, None, S::SEE_OTHER)
                .await;
            assert_eq!(anon.headers[header::LOCATION], format!("{prefix}/login"));
            let denied = editor
                .request(Method::GET, &url, None, None, S::SEE_OTHER)
                .await;
            assert_eq!(
                denied.headers[header::LOCATION],
                format!("{prefix}/account")
            );
            let reply = c.request(Method::GET, &url, None, None, S::OK).await;
            assert!(
                reply.headers[header::CACHE_CONTROL]
                    .to_str()
                    .unwrap()
                    .contains("no-store")
            );
            for expected in [
                format!("lang=\"{code}\""),
                "data-layout=\"admin\"".to_owned(),
                format!("<h1>{title}"),
                "noindex, follow".to_owned(),
                format!("action=\"{url}\""),
                format!("href=\"{prefix}{SHORT_PAGE}\""),
                format!("href=\"{prefix}{PERF_PAGE}\""),
                format!("href=\"/ja{path}\""),
            ] {
                assert!(reply.body.contains(&expected), "{url} missing {expected}");
            }
            c.request(
                Method::POST,
                &url,
                Some("https://elsewhere.invalid"),
                None,
                S::FORBIDDEN,
            )
            .await;
        }
    }
}

#[tokio::test]
async fn forms_register_edit_preview_and_remove_the_same_persisted_template_as_the_api() {
    use StatusCode as S;
    let c = Client::installed_owner().await;
    let page = format!("/en{SHORT_PAGE}");
    let save = format!("{page}/register");
    let input = [
        ("tag", "banner"),
        ("replacement", "<b>{content}</b>"),
        ("description", "A & B"),
    ];
    let response = c.submit(&save, &input, S::SEE_OTHER).await;
    assert_eq!(response.headers[header::LOCATION], page);
    let html = c.get(&page, S::OK).await;
    assert!(html.contains("&lt;b&gt;{content}&lt;/b&gt;"));
    assert!(html.contains("A &amp; B"));
    assert!(html.contains("action=\"/en/admin/system/shortcodes/remove\""));
    let output = c
        .submit(&page, &[("content", "[banner]sample[/banner]")], S::OK)
        .await;
    assert!(output.body.contains("&lt;b&gt;sample&lt;/b&gt;"));
    assert!(!output.body.contains("<b>sample</b>"));
    let bad = c
        .submit(
            &save,
            &[
                ("tag", "banner"),
                ("replacement", "</textarea><script>bad</script>"),
            ],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    assert!(bad.body.contains("Check the tag"));
    assert!(!bad.body.contains("<script>bad"));
    assert_eq!(c.data(LIST).await["items"][0]["replacement"], input[1].1);
    c.submit(
        &save,
        &[("tag", "banner"), ("replacement", "edited")],
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(
        body(
            c.visitor()
                .post(RENDER, &json!({"content":"[banner /]"}), S::OK)
                .await
        )["data"]["rendered"],
        "edited"
    );
    c.submit(
        &format!("{page}/remove"),
        &[("tag", "banner")],
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(c.data(LIST).await["persisted"], 0);
}

#[tokio::test]
async fn performance_forms_filter_before_limiting_preserve_paging_and_confirm_cleanup() {
    use StatusCode as S;
    let c = Client::installed_owner().await;
    let page = format!("/en{PERF_PAGE}");
    for _ in 0..14 {
        c.get("/api/v1/system/health", S::OK).await;
    }
    c.visitor().get(SLOW, S::UNAUTHORIZED).await;
    let failures = c.get(&format!("{page}?status=4&limit=1"), S::OK).await;
    assert!(failures.contains("GET /api/admin/performance/slow"));
    assert!(!failures.contains("rel=\"next\""));
    let first = c.get(&format!("{page}?status=2&limit=12"), S::OK).await;
    assert!(first.contains("rel=\"next\""));
    assert!(first.contains("limit=12&amp;status=2&amp;page=2"));
    let second = c
        .get(&format!("{page}?limit=12&status=2&page=2"), S::OK)
        .await;
    assert!(second.contains("rel=\"prev\"") && !second.contains("rel=\"next\""));
    for query in ["status=6", "page=0", "limit=0", "limit=101", "page=bad"] {
        c.get(&format!("{page}?{query}"), S::UNPROCESSABLE_ENTITY)
            .await;
    }
    c.get(&format!("{page}?page=2&limit=1"), S::NOT_FOUND).await;
    c.submit(&page, &[("days", "1")], S::UNPROCESSABLE_ENTITY)
        .await;
    c.submit(
        &page,
        &[("days", "0"), ("confirm", "delete")],
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    let done = c
        .submit(&page, &[("days", "30"), ("confirm", "delete")], S::OK)
        .await;
    assert!(done.body.contains("role=\"status\"") && done.body.contains("Deleted"));
}

fn body(reply: Reply) -> Value {
    serde_json::from_str(&reply.body).unwrap()
}

fn invalid(reply: Reply) {
    let error = body(reply);
    assert_eq!(error["success"], false);
    assert_eq!(error["error_code"], "VALIDATION_FAILED");
    assert!(error["message"].is_string());
    assert!(error.get("data").is_none());
}

#[tokio::test]
async fn runtime_admin_endpoints_require_staff_and_same_origin_writes() {
    use StatusCode as S;
    let owner = Client::installed_owner().await;
    let (editor, _) = users::add(&owner, "runtimewriter", "editor").await;
    for (method, path) in [
        (Method::GET, LIST),
        (Method::POST, LIST),
        (Method::POST, REGISTER),
        (Method::DELETE, "/api/admin/shortcodes/x"),
        (Method::GET, SLOW),
        (Method::GET, "/api/admin/performance/summary"),
        (Method::GET, "/api/admin/performance/storage"),
        (Method::DELETE, CLEAN),
    ] {
        let payload = json!({"tag":"x","replacement":"x","content":"x"});
        for (client, status) in [(&owner.visitor(), S::UNAUTHORIZED), (&editor, S::FORBIDDEN)] {
            let err = body(
                client
                    .request(method.clone(), path, Some(ORIGIN), Some(&payload), status)
                    .await,
            );
            assert_eq!(err["success"], false);
            assert!(err["error_code"].is_string());
        }
        if method != Method::GET {
            owner
                .request(method.clone(), path, None, Some(&payload), S::FORBIDDEN)
                .await;
            owner
                .request(
                    method,
                    path,
                    Some("https://elsewhere.invalid"),
                    Some(&payload),
                    S::FORBIDDEN,
                )
                .await;
        }
    }
    assert_eq!(owner.data(LIST).await["count"], 0);
}

#[tokio::test]
async fn registry_merges_parallel_writes_and_replays_only_the_final_state() {
    use StatusCode as S;
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    let a = json!({"tag":"a","replacement":"<strong title='A & B'>{content}</strong>","description":"first"});
    let b = json!({"tag":"_b-2","replacement":"other"});
    let (first, second) = tokio::join!(c.post(REGISTER, &a, S::OK), c.post(REGISTER, &b, S::OK));
    let counts = [
        body(first)["data"]["count"].clone(),
        body(second)["data"]["count"].clone(),
    ];
    assert!(counts.contains(&json!(1)) && counts.contains(&json!(2)));
    let listed = c.data(LIST).await;
    assert_eq!(listed["items"][1]["replacement"], a["replacement"]);
    assert_eq!(listed["items"][1]["plugin"], Value::Null);
    assert_eq!(listed["items"][1]["template"], true);
    assert_eq!(listed["items"][1]["has_paired"], true);
    let overwrite = json!({"tag":"_b-2","replacement":"new"});
    assert_eq!(
        body(c.post(REGISTER, &overwrite, S::OK).await)["data"]["persisted"],
        2
    );
    for existed in [true, false] {
        let result = body(
            c.request(
                Method::DELETE,
                "/api/admin/shortcodes/_b-2",
                Some(ORIGIN),
                None,
                S::OK,
            )
            .await,
        );
        assert_eq!(
            result["data"],
            json!({"tag":"_b-2","action":"unregister","was_registered":existed,"was_persisted":existed})
        );
    }
    for url in ["/api/config", "/api/settings/public", "/api/seo/config"] {
        let text = c.get(url, S::OK).await;
        assert!(!text.contains("shortcode_templates") && !text.contains("A & B"));
    }
    let fresh = Client {
        app: rosetta::app(db, ORIGIN).await.unwrap(),
        cookie: None,
    };
    let payload = json!({"content":"[a]文[/a][_b-2 /]","context":{"post_id":5}});
    let result = body(fresh.post(RENDER, &payload, S::OK).await);
    assert_eq!(
        result["data"]["rendered"],
        r#"<strong title="A &amp; B">文</strong>[_b-2 /]"#
    );
}

#[tokio::test]
async fn shortcode_limits_check_unicode_and_reject_bad_updates_atomically() {
    use StatusCode as S;
    let c = Client::installed_owner().await;
    let tag = "t".repeat(50);
    c.post(
        REGISTER,
        &json!({"tag":tag,"description":"文".repeat(200),"replacement":"界".repeat(50_000)}),
        S::OK,
    )
    .await;
    for invalid_input in [
        json!({"tag":"2bad","replacement":""}),
        json!({"tag":"t".repeat(51),"replacement":"ok"}),
        json!({"tag":tag,"replacement":"界".repeat(50_001)}),
        json!({"tag":tag,"replacement":"ok","description":"界".repeat(201)}),
        json!({"tag":tag,"replacement":"<iframe>no</iframe>"}),
        json!({"tag":tag,"replacement":"<a href='{link}'>open</a>"}),
        json!({"tag":tag,"replacement":"<p onclick='no'>bad</p>"}),
    ] {
        invalid(
            c.post(REGISTER, &invalid_input, S::UNPROCESSABLE_ENTITY)
                .await,
        );
    }
    assert_eq!(
        c.data(LIST).await["items"][0]["replacement"],
        "界".repeat(50_000)
    );
    let large = json!({"content":"🪷".repeat(200_000),"context":{"post_id":5}});
    let response = body(c.post(LIST, &large, S::OK).await);
    for key in ["original_length", "rendered_length"] {
        assert_eq!(response["data"][key], 200_000);
    }
    invalid(
        c.post(
            LIST,
            &json!({"content":"","context":[]}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await,
    );
    invalid(
        c.post(
            RENDER,
            &json!({"content":"字".repeat(200_001)}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await,
    );
    invalid(
        c.post(
            RENDER,
            &json!({"content":format!("[{tag} /]").repeat(9)}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await,
    );
    let preview = body(
        c.post(LIST, &json!({"content":"","context":null}), S::OK)
            .await,
    );
    assert_eq!(
        preview["data"],
        json!({"rendered":"","original_length":0,"rendered_length":0})
    );
}

#[tokio::test]
async fn performance_validates_query_ranges_and_uses_only_route_patterns() {
    use StatusCode as S;
    let c = Client::installed_owner().await;
    for bad in ["-1", "0", "101", "no", "1.3", ""] {
        invalid(
            c.request(
                Method::GET,
                &format!("{SLOW}?limit={bad}"),
                None,
                None,
                S::UNPROCESSABLE_ENTITY,
            )
            .await,
        );
    }
    for bad in ["0", "366", "-4", "no", ""] {
        invalid(
            c.request(
                Method::DELETE,
                &format!("{CLEAN}?days={bad}"),
                Some(ORIGIN),
                None,
                S::UNPROCESSABLE_ENTITY,
            )
            .await,
        );
    }
    for i in 0..21 {
        c.get(&format!("/api/v1/system/health?synthetic={i}"), S::OK)
            .await;
    }
    c.request(
        Method::DELETE,
        "/api/admin/shortcodes/syntheticTag",
        Some(ORIGIN),
        None,
        S::OK,
    )
    .await;
    let rows: Value =
        serde_json::from_str(&c.get(&format!("{SLOW}?limit=100"), S::OK).await).unwrap();
    let rows = rows.as_array().unwrap();
    assert!(
        rows.iter()
            .any(|r| r["endpoint"] == "/api/admin/shortcodes/{tag}")
    );
    assert!(rows.iter().all(|r| r["user_agent"].is_null()
        && r["ip"].is_null()
        && !r.to_string().contains("synthetic")));
    assert!(
        rows.windows(2)
            .all(|w| w[0]["response_time_ms"].as_u64() >= w[1]["response_time_ms"].as_u64())
    );
    for (query, count) in [("", 20), ("?limit=1", 1)] {
        let result: Value =
            serde_json::from_str(&c.get(&format!("{SLOW}{query}"), S::OK).await).unwrap();
        assert_eq!(result.as_array().unwrap().len(), count);
    }
    for query in ["", "?days=1"] {
        let result = body(
            c.request(
                Method::DELETE,
                &format!("{CLEAN}{query}"),
                Some(ORIGIN),
                None,
                S::OK,
            )
            .await,
        );
        assert_eq!(result["deleted_count"], 0);
        assert!(result["cutoff_date"].is_string());
    }
}
