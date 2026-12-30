use super::*;
use StatusCode as S;
const LIST: &str = "/api/admin/logs";
const EXPORT: &str = "/api/admin/logs/export";
const CLEAN: &str = "/api/admin/logs/retention";
const PAGE: &str = "/admin/tools/audit-logs";
async fn read(c: &Client, path: &str) -> Value {
    serde_json::from_str(&c.get(path, S::OK).await).unwrap()
}
async fn seed(c: &Client) {
    for mode in ["all", "post_list"] {
        c.post("/api/admin/cache/flush", &json!({"mode":mode}), S::OK)
            .await;
    }
    c.post("/api/admin/alembic/upgrade", &json!({}), S::OK)
        .await;
}

#[tokio::test]
async fn read_and_download_are_private_filter_identically_and_never_append() {
    let c = Client::installed_owner().await;
    assert_eq!(
        read(&c, LIST).await,
        json!({"page":1,"page_size":50,"total":0,"total_pages":0,"items":[]})
    );
    seed(&c).await;
    let all = read(&c, LIST).await;
    assert_eq!(all["total"], 3);
    assert_eq!(all["items"][0]["action"], "upgrade");
    let filter = "user_id=1&action=flush&resource_type=cache&status=success&q=DELETED_KEYS";
    let filtered = read(&c, &format!("{LIST}?{filter}")).await;
    assert_eq!(filtered["total"], 2);
    let second = read(&c, &format!("{LIST}?{filter}&page=2&page_size=1")).await;
    assert_eq!(second["total_pages"], 2);
    assert_eq!(second["items"][0], filtered["items"][1]);
    assert_eq!(second["items"][0]["user"]["username"], "staff-1");
    assert_eq!(second["items"][0].get("user_agent"), Some(&Value::Null));
    assert_eq!(second["items"][0].get("ip_address"), Some(&Value::Null));
    assert!(second["items"][0].get("at").is_none());
    for format in ["json", "csv"] {
        let reply = c
            .request(
                Method::GET,
                &format!("{EXPORT}?format={format}&{filter}&page_size=1"),
                None,
                None,
                S::OK,
            )
            .await;
        assert_eq!(
            reply.headers[header::CONTENT_DISPOSITION],
            format!("attachment; filename=operation_logs.{format}")
        );
        assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
        if format == "json" {
            assert_eq!(
                serde_json::from_str::<Value>(&reply.body).unwrap(),
                filtered["items"]
            );
        } else {
            assert!(
                reply.headers[header::CONTENT_TYPE]
                    .to_str()
                    .unwrap()
                    .starts_with("text/csv")
            );
            assert_eq!(reply.body.lines().count(), 3);
            assert!(reply.body.starts_with("ID,用户,操作"));
            assert!(reply.body.contains("POST /api/admin/cache/flush"));
            assert!(!reply.body.contains("upgrade"));
        }
    }
    assert_eq!(read(&c, EXPORT).await, all["items"]);
    for q in [
        "status=failed",
        "q=absent",
        "user_id=20",
        "from=9998-01-01",
        "to=1999-12-31",
    ] {
        assert_eq!(read(&c, &format!("{LIST}?{q}")).await["total_pages"], 0);
        assert_eq!(read(&c, &format!("{EXPORT}?{q}")).await, json!([]));
    }
    assert_eq!(read(&c, LIST).await, all);
    assert_eq!(
        read(&Client::installed_owner().await, LIST).await["total"],
        0
    );
}

#[tokio::test]
async fn staff_only_validation_and_retention_emit_the_legacy_shapes() {
    let c = Client::installed_owner().await;
    let (editor, _) = users::add(&c, "auditeditor", "editor").await;
    let (admin, _) = users::add(&c, "auditadmin", "admin").await;
    for (method, path) in [
        (Method::GET, LIST),
        (Method::GET, EXPORT),
        (Method::DELETE, CLEAN),
    ] {
        for (client, status) in [(&c.visitor(), S::UNAUTHORIZED), (&editor, S::FORBIDDEN)] {
            let reply = client
                .request(method.clone(), path, Some(ORIGIN), None, status)
                .await;
            assert_eq!(
                serde_json::from_str::<Value>(&reply.body).unwrap()["success"],
                false
            );
        }
    }
    for q in [
        "page=0",
        "page=-1",
        "page_size=201",
        "page_size=0",
        "page=x",
    ] {
        admin
            .get(&format!("{LIST}?{q}"), S::UNPROCESSABLE_ENTITY)
            .await;
    }
    for path in [LIST, EXPORT] {
        for q in ["status=bad", "user_id=bad"] {
            let r = admin
                .get(&format!("{path}?{q}"), S::UNPROCESSABLE_ENTITY)
                .await;
            assert!(r.contains("VALIDATION_FAILED"));
        }
    }
    admin
        .request(Method::DELETE, CLEAN, None, None, S::FORBIDDEN)
        .await;
    for d in ["0", "3651", "x"] {
        admin
            .request(
                Method::DELETE,
                &format!("{CLEAN}?days={d}"),
                Some(ORIGIN),
                None,
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
    }
    assert_eq!(read(&c, LIST).await["total"], 0);
    for (suffix, days) in [("", 7), ("?days=1", 1), ("?days=3650", 3650)] {
        let r = admin
            .request(
                Method::DELETE,
                &format!("{CLEAN}{suffix}"),
                Some(ORIGIN),
                None,
                S::OK,
            )
            .await;
        let result: Value = serde_json::from_str(&r.body).unwrap();
        assert_eq!(result.as_object().unwrap().len(), 2);
        assert_eq!(result["deleted_count"], 0);
        let list = read(&admin, LIST).await;
        assert_eq!(list["items"][0]["detail"]["days"], days);
        assert_eq!(list["items"][0]["detail"]["cutoff"], result["before"]);
    }
    assert_eq!(read(&c, LIST).await["total"], 3);
}

#[tokio::test]
async fn audit_forms_preserve_search_and_require_explicit_confirmation() {
    let c = Client::installed_owner().await;
    let (editor, _) = users::add(&c, "logeditor", "editor").await;
    seed(&c).await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let path = format!("{prefix}{PAGE}");
        c.visitor().get(&path, S::SEE_OTHER).await;
        editor.get(&path, S::SEE_OTHER).await;
        let r = c
            .request(
                Method::GET,
                &format!("{path}?q=deleted_keys&page_size=1&status=&user_id="),
                None,
                None,
                S::OK,
            )
            .await;
        assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
        for expected in [
            "noindex, follow",
            "rel=\"next\"",
            "POST /api/admin/cache/flush",
            "format=csv&amp;q=deleted_keys",
            "format=json&amp;q=deleted_keys",
        ] {
            assert!(r.body.contains(expected), "{expected}");
        }
        assert!(
            r.body
                .contains(&format!("{path}?page=2&amp;page_size=1&amp;q=deleted_keys"))
        );
        let r = c.get(&format!("{path}?q=%22%3E%3Cscript%3E"), S::OK).await;
        assert!(!r.contains("\"><script>"));
    }
    c.get(
        &format!("{PAGE}?from=2026-02-02&to=2026-02-01"),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    c.request(Method::POST, PAGE, None, None, S::FORBIDDEN)
        .await;
    c.submit(PAGE, &[("days", "7")], S::UNPROCESSABLE_ENTITY)
        .await;
    assert_eq!(read(&c, LIST).await["total"], 3);
    let result = c
        .submit(PAGE, &[("days", "90"), ("confirm", "清理日志")], S::OK)
        .await;
    assert!(result.body.contains("DELETE /api/admin/logs/retention"));
    assert_eq!(read(&c, LIST).await["total"], 4);
}
