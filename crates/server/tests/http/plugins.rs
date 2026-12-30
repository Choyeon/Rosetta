use super::{announcements::parse, *};
use StatusCode as S;
use base64::{Engine, engine::general_purpose::STANDARD};

const ROOT: &str = "/api/admin/plugins";
const DEMO: &str = "/api/admin/plugins/offline-demo";
const SETTINGS: &str = "/api/admin/plugins/offline-demo/settings";
const MARKET: &str = "/api/admin/plugins/market/offline-demo/install";

async fn write(c: &Client, method: Method, path: &str, v: Value, status: S) -> Value {
    parse(
        &c.request(method, path, Some(ORIGIN), Some(&v), status)
            .await
            .body,
    )
}

#[tokio::test]
async fn staff_read_scan_and_settings_but_only_owner_controls_packages() {
    let owner = Client::installed_owner().await;
    let (staff, _) = users::add(&owner, "pluginsadmin", "admin").await;
    let (reader, _) = users::add(&owner, "pluginsreader", "subscriber").await;
    let anon = owner.visitor();
    for path in [
        ROOT,
        DEMO,
        SETTINGS,
        "/api/admin/plugins/market",
        "/api/admin/plugins/menu-registry",
    ] {
        assert_eq!(
            parse(&anon.get(path, S::UNAUTHORIZED).await)["error_code"],
            "UNAUTHORIZED"
        );
        assert_eq!(
            parse(&reader.get(path, S::FORBIDDEN).await)["error_code"],
            "FORBIDDEN"
        );
    }
    for (method, path) in [
        (Method::POST, ROOT),
        (Method::POST, MARKET),
        (Method::POST, "/api/admin/plugins/bulk"),
        (Method::DELETE, DEMO),
        (Method::PATCH, "/api/admin/plugins/offline-demo/status"),
        (Method::POST, "/api/admin/plugins/offline-demo/activate"),
        (Method::POST, "/api/admin/plugins/offline-demo/deactivate"),
        (Method::POST, "/api/admin/plugins/offline-demo/upgrade"),
    ] {
        for (c, status) in [
            (&anon, S::UNAUTHORIZED),
            (&reader, S::FORBIDDEN),
            (&staff, S::FORBIDDEN),
        ] {
            assert_eq!(
                write(c, method.clone(), path, json!({}), status).await["success"],
                false
            );
        }
        owner.request(method, path, None, None, S::FORBIDDEN).await;
    }
    assert_eq!(
        parse(&owner.get(DEMO, S::NOT_FOUND).await)["error_code"],
        "PLUGIN_NOT_FOUND"
    );
    let scan = "/api/admin/plugins/scan";
    write(&reader, Method::POST, scan, json!({}), S::FORBIDDEN).await;
    for n in [2, 0] {
        assert_eq!(
            write(&staff, Method::POST, scan, json!({}), S::OK).await["data"],
            json!({"added":n,"refreshed":0})
        );
    }
    let page = parse(
        &staff
            .get(&format!("{ROOT}?per_page=1&status=installed"), S::OK)
            .await,
    );
    assert_eq!(page["total_pages"], 2);
    assert_eq!(page["has_next"], true);
    assert_eq!(
        staff.data(&format!("{ROOT}?search=DeMo")).await[0]["slug"],
        "offline-demo"
    );
    assert_eq!(
        parse(
            &staff
                .get(&format!("{ROOT}?per_page=101"), S::UNPROCESSABLE_ENTITY)
                .await
        )["error_code"],
        "VALIDATION_ERROR"
    );
    assert_eq!(staff.data(SETTINGS).await, json!({"label":"Hello"}));
    for m in [Method::PATCH, Method::PUT] {
        write(
            &reader,
            m.clone(),
            SETTINGS,
            json!({"settings":{}}),
            S::FORBIDDEN,
        )
        .await;
        assert_eq!(
            write(
                &staff,
                m,
                SETTINGS,
                json!({"label":"flat"}),
                S::UNPROCESSABLE_ENTITY
            )
            .await["error_code"],
            "VALIDATION_ERROR"
        );
    }
    let patch = json!({"settings":{"label":"New","color":"blue","skip":"x"}});
    write(&staff, Method::PATCH, SETTINGS, patch, S::OK).await;
    write(
        &staff,
        Method::PATCH,
        SETTINGS,
        json!({"settings":{"label":"Changed"}}),
        S::OK,
    )
    .await;
    assert_eq!(
        staff.data(DEMO).await["settings"],
        json!({"label":"Changed","color":"blue"})
    );
    write(&staff, Method::PUT, SETTINGS, json!({"settings":{}}), S::OK).await;
    assert_eq!(
        staff.data(SETTINGS).await,
        json!({"label":"Hello","color":null})
    );
}

#[tokio::test]
async fn local_market_remote_lifecycle_and_mixed_bulk_results() {
    let c = Client::installed_owner().await;
    let post = |path: &'static str, v, status| write(&c, Method::POST, path, v, status);
    assert_eq!(
        post(ROOT, json!({}), S::UNPROCESSABLE_ENTITY).await["error_code"],
        "PLUGIN_SLUG_REQUIRED"
    );
    assert_eq!(
        post(ROOT, json!({"slug":"../bad"}), S::UNPROCESSABLE_ENTITY).await["error_code"],
        "PAYLOAD_INVALID"
    );
    post(ROOT, json!({"slug":"unknown"}), S::NOT_FOUND).await;
    assert_eq!(c.data(ROOT).await, json!([]));
    let market = c.data("/api/admin/plugins/market?force=true").await;
    assert_eq!(market["total"], 1);
    assert_eq!(market["index"]["items"], market["items"]);
    let item = &market["items"][0];
    assert_eq!(
        post(
            "/api/admin/plugins/market/unknown/install",
            json!({}),
            S::NOT_FOUND
        )
        .await["error_code"],
        "MARKET_ITEM_NOT_FOUND"
    );
    let remote = "/api/admin/plugins?source=remote";
    for (v, code) in [
        (json!({}), "REMOTE_INFO_MISSING"),
        (
            json!({"remote":{"url":"https://other.invalid/example.zip"}}),
            "REMOTE_URL_NOT_ALLOWED",
        ),
        (
            json!({"remote":{"url":item["zip_url"],"checksum_sha256":"0".repeat(64)}}),
            "PACKAGE_CHECKSUM_MISMATCH",
        ),
    ] {
        assert_eq!(post(remote, v, S::BAD_REQUEST).await["error_code"], code);
    }
    post(
        remote,
        json!({"remote":{"url":item["zip_url"],"checksum_sha256":item["checksum_sha256"]}}),
        S::OK,
    )
    .await;
    assert_eq!(c.data(DEMO).await["update_available"], true);
    let upgraded = post("/api/admin/plugins/offline-demo/upgrade", json!({}), S::OK).await;
    assert_eq!(upgraded["data"]["version"], "1.1.0");
    assert_eq!(c.data(DEMO).await["update_available"], false);
    post(MARKET, json!({}), S::OK).await;
    let menu = "/api/admin/plugins/menu-registry";
    assert_eq!(c.data(menu).await["total"], 0);
    let status = "/api/admin/plugins/offline-demo/status";
    let v = write(&c, Method::PATCH, status, json!({"enabled":true}), S::OK).await;
    let same = post("/api/admin/plugins/offline-demo/activate", json!({}), S::OK).await;
    assert_eq!(same["data"]["activated_at"], v["data"]["activated_at"]);
    assert_eq!(c.data(menu).await["items"][0]["admin_route_prefix"], DEMO);
    assert_eq!(
        post(MARKET, json!({}), S::CONFLICT).await["error_code"],
        "PACKAGE_ALREADY_ACTIVE"
    );
    assert_eq!(
        write(&c, Method::DELETE, DEMO, json!({}), S::CONFLICT).await["error_code"],
        "PLUGIN_ALREADY_ACTIVE"
    );
    post(
        "/api/admin/plugins/offline-demo/deactivate",
        json!({}),
        S::OK,
    )
    .await;
    assert_eq!(c.data(menu).await["items"], json!([]));
    c.delete(DEMO).await;
    post(ROOT, json!({"slug":"guestbook-rss"}), S::OK).await;
    let bulk = "/api/admin/plugins/bulk";
    post(
        bulk,
        json!({"action":"other","slugs":[]}),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    let result = post(
        bulk,
        json!({"action":"activate","slugs":["missing","offline-demo"]}),
        S::OK,
    )
    .await;
    assert_eq!(result["data"]["success"], 1);
    assert_eq!(
        result["data"]["errors"][0]["error_code"],
        "PLUGIN_NOT_FOUND"
    );
    let mixed = post(
        bulk,
        json!({"action":"delete","slugs":["offline-demo","guestbook-rss"]}),
        S::OK,
    )
    .await;
    assert_eq!(mixed["data"]["failed"], 1);
    assert_eq!(
        mixed["data"]["errors"][0]["error_code"],
        "PLUGIN_ALREADY_ACTIVE"
    );
    assert_eq!(c.data(ROOT).await.as_array().unwrap().len(), 1);
    for op in ["upgrade", "deactivate", "delete"] {
        assert!(post(bulk,json!({"action":op,"slugs":["offline-demo"]}),S::OK).await["data"]["errors"].is_null());
    }
    c.get(SETTINGS, S::NOT_FOUND).await;
}

async fn upload(c: &Client, path: &str, bytes: &[u8], expected: S) -> Value {
    let mut payload=b"--sample\r\nContent-Disposition: form-data; name=\"file\"; filename=\"sample.zip\"\r\nContent-Type: application/zip\r\n\r\n".to_vec();
    payload.extend_from_slice(bytes);
    payload.extend_from_slice(b"\r\n--sample--\r\n");
    let req = Request::post(path)
        .header(header::ORIGIN, ORIGIN)
        .header(header::COOKIE, c.cookie.as_ref().unwrap())
        .header(header::CONTENT_TYPE, "multipart/form-data; boundary=sample")
        .body(Body::from(payload))
        .unwrap();
    let response = c.app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), expected);
    let bytes = to_bytes(response.into_body(), 10000).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

#[tokio::test]
async fn uploads_only_accept_the_exact_manifest_only_sample() {
    const SAMPLE: &str = "UEsDBBQAAAAAAAAAIQCJ88vJQwEAAEMBAAAgAAAAb2ZmbGluZS1kZW1vL3Jvc2V0dGEtcGx1Z2luLmpzb257InNsdWciOiJvZmZsaW5lLWRlbW8iLCJuYW1lIjoiT2ZmbGluZSBEZW1vIiwiZGVzY3JpcHRpb24iOiJTeW50aGV0aWMgbWFuaWZlc3QiLCJ2ZXJzaW9uIjoiMS4wLjAiLCJzZXR0aW5nc19zY2hlbWEiOnsicHJvcGVydGllcyI6eyJsYWJlbCI6eyJ0eXBlIjoic3RyaW5nIiwiZGVmYXVsdCI6IkhlbGxvIn0sImNvbG9yIjp7InR5cGUiOiJzdHJpbmcifX19LCJhZG1pbl9tZW51Ijp7InBhdGgiOiIvYWRtaW4vcGx1Z2lucy9vZmZsaW5lLWRlbW8vc2V0dGluZ3MiLCJsYWJlbCI6Ik9mZmxpbmUgRGVtbyIsImljb24iOiJtYXRlcmlhbC1zeW1ib2xzOmV4dGVuc2lvbiJ9fVBLAQIUABQAAAAAAAAAIQCJ88vJQwEAAEMBAAAgAAAAAAAAAAAAAACAAQAAAABvZmZsaW5lLWRlbW8vcm9zZXR0YS1wbHVnaW4uanNvblBLBQYAAAAAAQABAE4AAACBAQAAAAA=";
    let c = Client::installed_owner().await;
    let path = "/api/admin/plugins?source=upload";
    assert_eq!(
        write(&c, Method::POST, path, json!({}), S::BAD_REQUEST).await["error_code"],
        "PACKAGE_UPLOAD_FILE_REQUIRED"
    );
    let zip = STANDARD.decode(SAMPLE).unwrap();
    for (package, code) in [
        (vec![], "PACKAGE_EMPTY"),
        (vec![0; 65537], "PACKAGE_TOO_LARGE"),
        (zip[..zip.len() - 1].to_vec(), "PACKAGE_STRUCTURE_INVALID"),
    ] {
        assert_eq!(
            upload(&c, path, &package, S::BAD_REQUEST).await["error_code"],
            code
        );
    }
    assert_eq!(c.data(ROOT).await, json!([]));
    assert_eq!(
        upload(&c, path, &zip, S::OK).await["data"]["slug"],
        "offline-demo"
    );
    let mut changed = zip.clone();
    changed[30..33].copy_from_slice(b"../");
    upload(&c, path, &changed, S::BAD_REQUEST).await;
    assert_eq!(c.data(DEMO).await["version"], "1.0.0");
}

#[tokio::test]
async fn management_host_and_guestbook_forms_work_in_four_languages() {
    let c = Client::installed_owner().await;
    let (staff, _) = users::add(&c, "pluginstaff", "admin").await;
    let path = "/admin/system/plugins";
    let feed = "/admin/plugins/guestbook-rss/settings";
    let host = "/admin/plugins/offline-demo";
    c.visitor().get(path, S::SEE_OTHER).await;
    let placeholder = c.get(feed, S::OK).await;
    assert!(placeholder.contains("请先扫描清单"));
    staff
        .submit(path, &[("action", "scan")], S::SEE_OTHER)
        .await;
    staff
        .submit(
            path,
            &[("action", "activate"), ("slug", "offline-demo")],
            S::FORBIDDEN,
        )
        .await;
    assert!(!staff.get(path, S::OK).await.contains("value=\"market\""));
    let patch = [
        ("action", "patch"),
        ("slug", "offline-demo"),
        (
            "settings",
            r#"{"label":"</textarea><script>sample</script>"}"#,
        ),
    ];
    staff.submit(path, &patch, S::SEE_OTHER).await;
    for (prefix, label, rss, host_label) in [
        ("", "扫描合成清单", "保存设置", "在新标签打开设置"),
        (
            "/en",
            "Scan sample manifests",
            "Save settings",
            "Open settings in a new tab",
        ),
        ("/ja", "サンプルを検出", "設定を保存", "別タブで設定を表示"),
        ("/zh_Hant", "掃描合成清單", "儲存設定", "在新分頁開啟設定"),
    ] {
        let html = c.get(&format!("{prefix}{path}"), S::OK).await;
        assert!(
            html.contains(label)
                && html.contains("multipart/form-data")
                && html.contains(&format!("{prefix}{feed}"))
        );
        assert!(!html.contains("<script>sample</script>"));
        let detail = c.get(&format!("{prefix}{host}/settings"), S::OK).await;
        assert!(
            detail.contains(host_label)
                && detail.contains(SETTINGS)
                && !detail.contains("<iframe")
                && !detail.contains("<script>sample</script>")
        );
        let page = format!("{prefix}{feed}");
        let html = c.get(&page, S::OK).await;
        assert!(html.contains(rss) && html.contains("1.0.0"));
        let fields = [
            ("feed_title", "Sample & title"),
            ("feed_description", "Notes"),
            ("max_items", "8"),
            ("language", "ja-JP"),
            ("include_author_email", "on"),
        ];
        let response = staff.submit(&page, &fields, S::SEE_OTHER).await;
        assert_eq!(response.headers[header::LOCATION], page);
        assert!(c.get(&page, S::OK).await.contains("Sample &amp; title"));
    }
    let values = c.data("/api/admin/plugins/guestbook-rss/settings").await;
    assert_eq!(values["max_items"], 8);
    assert_eq!(values["include_author_email"], true);
    c.submit(feed, &[("max_items", "201")], S::UNPROCESSABLE_ENTITY)
        .await;
    assert!(c.get(host, S::OK).await.contains("未指定子路径"));
    assert!(
        c.get(&format!("{host}/sample/child"), S::OK)
            .await
            .contains("子页面不可用")
    );
    let bulk = [
        ("action", "bulk"),
        ("operation", "activate"),
        ("item.offline-demo", "on"),
        ("item.unknown", "on"),
    ];
    let reply = c.submit(path, &bulk, S::OK).await;
    assert!(reply.body.contains("未完成") && reply.body.contains("unknown"));
    assert_eq!(c.data(DEMO).await["status"], "active");
    c.submit(
        path,
        &[("action", "deactivate"), ("slug", "offline-demo")],
        S::SEE_OTHER,
    )
    .await;
    c.submit(path, &[("action", "market")], S::SEE_OTHER).await;
    c.submit(
        path,
        &[("action", "local"), ("slug", "guestbook-rss")],
        S::SEE_OTHER,
    )
    .await;
    c.submit(
        path,
        &[
            ("action", "remote"),
            ("url", "https://market.invalid/offline-demo.zip"),
        ],
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(c.data(DEMO).await["update_available"], true);
}
