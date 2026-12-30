use super::announcements::parse;
use super::*;
use StatusCode as S;

const BASE: &str = "/api/admin/themes";
const ACTIVE: &str = "/api/themes/active";
const MODS: &str = "/api/admin/themes/linen-day/mods";
const SCAN: &str = "/api/admin/themes/scan";
const ACTIVATE: &str = "/api/admin/themes/linen-day/activate";

async fn read(c: &Client, path: &str) -> Value {
    let result = parse(&c.get(path, S::OK).await);
    assert_eq!(result["success"], true);
    result["data"].clone()
}

#[tokio::test]
async fn staff_and_origin_protect_every_write() {
    let c = Client::installed_owner().await;
    let (user, _) = users::add(&c, "themesreader", "subscriber").await;
    let (admin, _) = users::add(&c, "themeadmin", "admin").await;
    let anon = c.visitor();
    for path in [
        BASE,
        MODS,
        "/api/admin/themes/market",
        "/api/admin/themes/linen-day",
    ] {
        assert_eq!(
            parse(&anon.get(path, S::UNAUTHORIZED).await)["error_code"],
            "UNAUTHORIZED"
        );
        assert_eq!(
            parse(&user.get(path, S::FORBIDDEN).await)["error_code"],
            "FORBIDDEN"
        );
    }
    for (method, path) in [
        (Method::POST, BASE),
        (Method::POST, SCAN),
        (Method::POST, "/api/admin/themes/market/mist-blue/install"),
        (Method::POST, "/api/admin/themes/linen-day/upgrade"),
        (Method::DELETE, "/api/admin/themes/linen-day"),
        (Method::PUT, ACTIVATE),
        (Method::PUT, MODS),
        (Method::PATCH, MODS),
    ] {
        for (who, origin, status) in [
            (&anon, Some(ORIGIN), S::UNAUTHORIZED),
            (&user, Some(ORIGIN), S::FORBIDDEN),
            (&c, None, S::FORBIDDEN),
        ] {
            who.request(
                method.clone(),
                path,
                origin,
                Some(&json!({"mods":{}})),
                status,
            )
            .await;
        }
    }
    assert_eq!(read(&c, BASE).await, json!([]));
    admin.post(SCAN, &json!({}), S::OK).await;
    assert_eq!(read(&admin, BASE).await.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn local_inventory_switch_delete_public_preview_and_filters() {
    let c = Client::installed_owner().await;
    let anon = c.visitor();
    let empty = parse(&anon.get(ACTIVE, S::OK).await);
    assert!(empty["data"].is_null());
    assert_eq!(empty["message"], "未启用自定义主题");
    assert_eq!(
        parse(&c.post(SCAN, &json!({}), S::OK).await.body)["data"]["added"],
        2
    );
    assert_eq!(
        parse(&c.post(SCAN, &json!({}), S::OK).await.body)["data"],
        json!({"added":0,"refreshed":0,"removed":[]})
    );
    let first = parse(&c.put(ACTIVATE, &json!({}), S::OK).await.body)["data"].clone();
    assert_eq!(first["is_active"], true);
    assert_eq!(
        first,
        parse(&c.put(ACTIVATE, &json!({}), S::OK).await.body)["data"]
    );
    let projection = read(&anon, ACTIVE).await;
    for k in [
        "folder",
        "id",
        "error_message",
        "source",
        "updated_at",
        "actor_id",
        "activated_at",
        "installed_at",
    ] {
        assert!(projection.get(k).is_none());
    }
    assert_eq!(projection["slug"], "linen-day");
    assert_eq!(
        projection,
        read(&c, "/api/themes/active?preview=missing").await
    );
    let preview = read(&anon, "/api/themes/active?preview=cedar-ink").await;
    assert_eq!(preview["mods"]["layout_width"], 880);
    assert_eq!(preview["is_active"], false);
    assert_eq!(read(&anon, ACTIVE).await, projection);
    anon.get(
        &format!("{ACTIVE}?preview={}", "x".repeat(81)),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    let first_page = parse(
        &c.get("/api/admin/themes?per_page=1&status=installed", S::OK)
            .await,
    );
    assert_eq!(first_page["total_pages"], 2);
    assert_eq!(first_page["has_next"], true);
    assert_eq!(first_page["data"][0], first);
    assert_eq!(
        read(&c, "/api/admin/themes?search=CEDAR&status=inactive").await[0]["slug"],
        "cedar-ink"
    );
    assert_eq!(
        read(&c, "/api/admin/themes?search=offline")
            .await
            .as_array()
            .unwrap()
            .len(),
        2
    );
    c.get("/api/admin/themes?per_page=201", S::UNPROCESSABLE_ENTITY)
        .await;
    let fail = c
        .request(
            Method::DELETE,
            "/api/admin/themes/linen-day",
            Some(ORIGIN),
            None,
            S::CONFLICT,
        )
        .await;
    assert_eq!(parse(&fail.body)["error_code"], "THEME_ALREADY_ACTIVE");
    c.put("/api/admin/themes/cedar-ink/activate", &json!({}), S::OK)
        .await;
    assert_eq!(
        read(&c, "/api/admin/themes?status=active")
            .await
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(read(&anon, ACTIVE).await["slug"], "cedar-ink");
    assert_eq!(
        read(&c, "/api/admin/themes/linen-day").await["status"],
        "installed"
    );
    c.delete("/api/admin/themes/linen-day").await;
    assert_eq!(
        parse(&c.get(MODS, S::NOT_FOUND).await)["error_code"],
        "THEME_NOT_FOUND"
    );
    assert_eq!(
        read(&anon, "/api/themes/active?preview=linen-day").await["slug"],
        "cedar-ink"
    );
}

#[tokio::test]
async fn customizer_patch_replace_rejection_and_cleanup() {
    let c = Client::installed_owner().await;
    c.post(BASE, &json!({"slug":"linen-day"}), S::OK).await;
    c.put(ACTIVATE, &json!({}), S::OK).await;
    let start = read(&c, MODS).await;
    assert_eq!(
        start["mods_schema"]["properties"]["layout_width"]["maximum"],
        1200
    );
    let patch = json!({"mods":{"layout_width":800,"accent_color":"#B3ff00","unknown":"hidden"}});
    let data = parse(
        &c.request(Method::PATCH, MODS, Some(ORIGIN), Some(&patch), S::OK)
            .await
            .body,
    )["data"]
        .clone();
    assert_eq!(data["layout_width"], 800);
    assert!(data.get("unknown").is_none());
    assert_eq!(read(&c.visitor(), ACTIVE).await["mods"], data);
    for value in [
        json!({"show_sidebar":"yes"}),
        json!({"layout_width":1201}),
        json!({"sidebar_position":"bottom"}),
        json!({"primary_color":"url(script)","layout_width":950}),
    ] {
        let fail = c.put(MODS, &json!({"mods":value}), S::BAD_REQUEST).await;
        assert_eq!(parse(&fail.body)["error_code"], "MODS_SCHEMA_VIOLATION");
        assert_eq!(read(&c, MODS).await["mods"], data);
    }
    c.put(MODS, &json!({"mods":[]}), S::UNPROCESSABLE_ENTITY)
        .await;
    let replaced = parse(
        &c.put(MODS, &json!({"mods":{"show_sidebar":false}}), S::OK)
            .await
            .body,
    );
    assert_eq!(replaced["data"]["show_sidebar"], false);
    assert_eq!(replaced["data"]["layout_width"], 1080);
    c.put("/api/admin/themes/cedar-ink/activate", &json!({}), S::OK)
        .await;
    c.delete("/api/admin/themes/linen-day").await;
    c.post(SCAN, &json!({}), S::OK).await;
    assert_eq!(read(&c, MODS).await, start);
}

#[tokio::test]
async fn offline_index_checksum_and_upgrade() {
    let c = Client::installed_owner().await;
    let market = read(&c, "/api/admin/themes/market?force=true").await;
    assert_eq!(market["index"]["items"], market["items"]);
    assert_eq!(market["total"], 2);
    let remote = "/api/admin/themes?source=remote";
    for (payload, error) in [
        (json!({}), "REMOTE_INFO_MISSING"),
        (
            json!({"remote":{"url":"https://outside.invalid/theme.zip"}}),
            "REMOTE_URL_NOT_ALLOWED",
        ),
        (
            json!({"remote":{"url":market["items"][1]["zip_url"],"checksum_sha256":"wrong"}}),
            "PACKAGE_CHECKSUM_MISMATCH",
        ),
    ] {
        assert_eq!(
            parse(&c.post(remote, &payload, S::BAD_REQUEST).await.body)["error_code"],
            error
        );
    }
    c.post(
        "/api/admin/themes/market/absent/install",
        &json!({}),
        S::NOT_FOUND,
    )
    .await;
    c.post(BASE, &json!({"slug":"../mist"}), S::UNPROCESSABLE_ENTITY)
        .await;
    c.post(BASE, &json!({"slug":"absent"}), S::NOT_FOUND).await;
    assert_eq!(read(&c, BASE).await, json!([]));
    let item = &market["items"][1];
    c.post(
        remote,
        &json!({"remote":{"url":item["zip_url"],"checksum_sha256":item["checksum_sha256"]}}),
        S::OK,
    )
    .await;
    let path = "/api/admin/themes/market/linen-day/install";
    let installed = parse(&c.post(path, &json!({}), S::OK).await.body);
    assert_eq!(installed["data"]["update_available"], true);
    c.put(ACTIVATE, &json!({}), S::OK).await;
    assert_eq!(
        parse(&c.post(path, &json!({}), S::CONFLICT).await.body)["error_code"],
        "PACKAGE_ALREADY_ACTIVE"
    );
    let updated = parse(
        &c.post("/api/admin/themes/linen-day/upgrade", &json!({}), S::OK)
            .await
            .body,
    );
    assert_eq!(updated["data"]["version"], "1.2.0");
    assert_eq!(updated["data"]["update_available"], false);
    assert_eq!(read(&c.visitor(), ACTIVE).await["version"], "1.2.0");
    c.put("/api/admin/themes/mist-blue/activate", &json!({}), S::OK)
        .await;
    assert_eq!(
        parse(&c.post(path, &json!({}), S::CONFLICT).await.body)["error_code"],
        "THEME_INCOMPATIBLE"
    );
}

#[tokio::test]
async fn upload_stored_zip_via_multipart() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    // Independent Python zipfile ZIP_STORED sample, two static entries under sky-blue/.
    let zip=STANDARD.decode("UEsDBBQAAAAAAMKhnl2ftn2uMgAAADIAAAAbAAAAc2t5LWJsdWUvcm9zZXR0YS10aGVtZS5qc29ueyJuYW1lIjoiU2t5Iiwic2x1ZyI6InNreS1ibHVlIiwidmVyc2lvbiI6IjEuMi4zIn1QSwMEFAAAAAAAwqGeXTiPWsUuAAAALgAAABIAAABza3ktYmx1ZS9zdHlsZS5jc3NbZGF0YS10aGVtZT0ic2t5LWJsdWUiXSB7IC0tYWNjZW50OiAjNjU0MzIxOyB9UEsBAhQAFAAAAAAAwqGeXZ+2fa4yAAAAMgAAABsAAAAAAAAAAAAAAIABAAAAAHNreS1ibHVlL3Jvc2V0dGEtdGhlbWUuanNvblBLAQIUABQAAAAAAMKhnl04j1rFLgAAAC4AAAASAAAAAAAAAAAAAACAAWsAAABza3ktYmx1ZS9zdHlsZS5jc3NQSwUGAAAAAAIAAgCJAAAAyQAAAAAA").unwrap();
    let c = Client::installed_owner().await;
    let path = "/api/admin/themes?source=upload";
    for (file, data, status) in [
        ("../bad.zip", zip.as_slice(), S::BAD_REQUEST),
        ("bad.zip", &zip[..24], S::BAD_REQUEST),
        ("sky-blue.zip", zip.as_slice(), S::OK),
    ] {
        let mut body=format!("--v67\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file}\"\r\nContent-Type: application/zip\r\n\r\n").into_bytes();
        body.extend(data);
        body.extend(b"\r\n--v67--\r\n");
        let request = Request::builder()
            .method(Method::POST)
            .uri(path)
            .header(header::ORIGIN, ORIGIN)
            .header(header::COOKIE, c.cookie.as_ref().unwrap())
            .header(header::CONTENT_TYPE, "multipart/form-data; boundary=v67")
            .body(Body::from(body))
            .unwrap();
        let res = c.app.clone().oneshot(request).await.unwrap();
        assert_eq!(res.status(), status);
    }
    c.post(SCAN, &json!({}), S::OK).await;
    assert_eq!(
        read(&c, "/api/admin/themes/sky-blue").await["version"],
        "1.2.3"
    );
}

#[tokio::test]
async fn localized_native_forms_and_settings_roundtrip() {
    const PAGE: &str = "/admin/system/themes";
    let c = Client::installed_owner().await;
    let (user, _) = users::add(&c, "themereader", "subscriber").await;
    for who in [&c.visitor(), &user] {
        who.get(PAGE, S::SEE_OTHER).await;
        who.get("/admin/system/themes?export=linen-day", S::SEE_OTHER)
            .await;
    }
    c.submit(PAGE, &[("action", "scan")], S::SEE_OTHER).await;
    for (prefix, label) in [
        ("", "主题管理"),
        ("/en", "Offline catalog"),
        ("/ja", "テーマ管理"),
        ("/zh_Hant", "主題管理"),
    ] {
        let path = format!("{prefix}{PAGE}");
        let html = c.get(&path, S::OK).await;
        for text in [
            label,
            "Linen Day",
            "Cedar Ink",
            "type=\"color\"",
            "value=\"activate\"",
            "value=\"upgrade\"",
            "name=\"confirm\"",
            "/api/themes/active?preview=linen-day",
        ] {
            assert!(html.contains(text), "{path} missing {text}");
        }
        assert!(html.contains(&format!("{path}?export=linen-day")));
        assert!(!html.contains("themes.test"));
        let reply = c
            .submit(
                &path,
                &[("action", "activate"), ("slug", "linen-day")],
                S::SEE_OTHER,
            )
            .await;
        assert_eq!(reply.headers[header::LOCATION], path);
    }
    let slug = ("slug", "linen-day");
    c.submit(
        PAGE,
        &[
            slug,
            ("action", "save"),
            ("accent_color", "#236745"),
            ("layout_width", "770"),
        ],
        S::SEE_OTHER,
    )
    .await;
    let path = "/admin/system/themes?export=linen-day";
    let exported = c.get(path, S::OK).await;
    assert_eq!(parse(&exported)["layout_width"], 770);
    c.submit(PAGE, &[slug, ("action", "reset")], S::SEE_OTHER)
        .await;
    assert_ne!(parse(&c.get(path, S::OK).await), parse(&exported));
    c.submit(
        PAGE,
        &[slug, ("action", "import"), ("settings", &exported)],
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(parse(&c.get(path, S::OK).await), parse(&exported));
    let error = c
        .submit(
            PAGE,
            &[slug, ("action", "import"), ("settings", "[]")],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    assert!(error.body.contains("role=\"alert\""));
    c.submit(
        PAGE,
        &[slug, ("action", "delete"), ("confirm", "on")],
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    c.submit(
        PAGE,
        &[("slug", "cedar-ink"), ("action", "delete")],
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    c.submit(
        PAGE,
        &[
            ("slug", "cedar-ink"),
            ("action", "delete"),
            ("confirm", "on"),
        ],
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(read(&c, BASE).await.as_array().unwrap().len(), 1);
}
