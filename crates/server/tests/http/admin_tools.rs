use super::*;
use StatusCode as S;

const STATUS: &str = "/api/admin/alembic/status";
const UPGRADE: &str = "/api/admin/alembic/upgrade";
const CACHE: &str = "/api/admin/cache/status";
const FLUSH: &str = "/api/admin/cache/flush";
const CACHE_PAGE: &str = "/admin/tools/cache";
const MIGRATIONS: &str = "/admin/tools/migrations";

fn parse(body: &str) -> Value {
    serde_json::from_str(body).unwrap()
}
async fn read(c: &Client, path: &str) -> Value {
    parse(&c.get(path, S::OK).await)
}
async fn flush(c: &Client, mode: &str) -> usize {
    let v = parse(&c.post(FLUSH, &json!({"mode":mode}), S::OK).await.body);
    assert_eq!(v["mode"], mode);
    assert!(v["message"].is_string());
    v["deleted_keys"].as_u64().unwrap() as usize
}

#[tokio::test]
async fn scoped_eviction_is_local_to_business_keys_and_retains_sessions() {
    let c = Client::installed_owner().await;
    let before = read(&c, CACHE).await;
    assert_eq!(
        before,
        json!({"backend":"memory","keys":0,"memory_used_bytes":null,"hit_rate":null})
    );
    c.post(
        POSTS,
        &json!({"slug":"test-cache","title":"Test cache","body":"Test"}),
        S::CREATED,
    )
    .await;
    // Signed-in article HTML contains private reading history, so it bypasses the public cache.
    let visitor = c.visitor();
    for path in ["/posts", "/rss.xml", "/posts/test-cache", "/sitemap.xml"] {
        visitor.get(path, S::OK).await;
    }
    let warm = read(&c, CACHE).await;
    assert!(warm["keys"].as_u64().unwrap() >= 4, "{warm}");
    for payload in [
        json!({"mode":"*"}),
        json!({"mode":null}),
        json!({"pattern":"*"}),
        json!(false),
    ] {
        let r = c.post(FLUSH, &payload, S::UNPROCESSABLE_ENTITY).await;
        assert_eq!(parse(&r.body)["error_code"], "VALIDATION_FAILED");
    }
    assert_eq!(warm, read(&c, CACHE).await);
    assert_eq!(flush(&c, "post_detail").await, 1);
    assert_eq!(flush(&c, "post_detail").await, 0);
    assert_eq!(flush(&c, "fragments").await, 1);
    assert_eq!(flush(&c, "post_list").await, 1);
    c.get("/posts", S::OK).await;
    assert_eq!(flush(&c, "settings").await, 1);
    let left = read(&c, CACHE).await;
    assert!(left["keys"].as_u64().unwrap() >= 1);
    let all = parse(&c.post(FLUSH, &json!({}), S::OK).await.body);
    assert_eq!(all["mode"], "all");
    assert_eq!(all["deleted_keys"], left["keys"]);
    assert_eq!(read(&c, CACHE).await, before);
    c.get("/posts", S::OK).await;
    assert_eq!(read(&c, CACHE).await["keys"], 1);
}

#[tokio::test]
async fn migration_rehearsal_is_idempotent_per_application() {
    let c = Client::installed_owner().await;
    let before = read(&c, STATUS).await;
    assert_eq!(before["is_latest"], false);
    assert_eq!(before["current_version"], "demo-index");
    assert_eq!(before["pending"][0]["version"], "demo-view");
    assert!(before["pending"][0].get("applied_at").is_none());
    assert_eq!(before["applied"][0].get("applied_at"), Some(&Value::Null));
    for _ in 0..2 {
        let r = parse(&c.post(UPGRADE, &json!({}), S::OK).await.body);
        assert_eq!(r["success"], true);
        assert!(r["message"].as_str().unwrap().contains("演练"));
        let v = read(&c, STATUS).await;
        assert_eq!(v["current_version"], v["latest_version"]);
        assert_eq!(v["is_latest"], true);
        assert_eq!(v["pending"], json!([]));
        assert_eq!(v["applied"].as_array().unwrap().len(), 4);
    }
    assert_eq!(read(&Client::installed_owner().await, STATUS).await, before);
}

#[tokio::test]
async fn tools_require_staff_and_confirmed_local_forms() {
    let c = Client::installed_owner().await;
    let (editor, _) = users::add(&c, "toolseditor", "editor").await;
    let (admin, _) = users::add(&c, "toolsadmin", "admin").await;
    for (method, path) in [
        (Method::GET, STATUS),
        (Method::GET, CACHE),
        (Method::POST, FLUSH),
        (Method::POST, UPGRADE),
    ] {
        for (user, status) in [(&c.visitor(), S::UNAUTHORIZED), (&editor, S::FORBIDDEN)] {
            let reply = user
                .request(method.clone(), path, Some(ORIGIN), Some(&json!({})), status)
                .await;
            assert_eq!(parse(&reply.body)["success"], false);
        }
        if method == Method::POST {
            c.request(method, path, None, Some(&json!({})), S::FORBIDDEN)
                .await;
        } else {
            admin.get(path, S::OK).await;
        }
    }
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        for path in [CACHE_PAGE, MIGRATIONS] {
            let url = format!("{prefix}{path}");
            c.visitor().get(&url, S::SEE_OTHER).await;
            editor.get(&url, S::SEE_OTHER).await;
            let r = admin.request(Method::GET, &url, None, None, S::OK).await;
            assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
            assert!(
                r.body.contains("noindex, follow") && r.body.contains(&format!("action=\"{url}\""))
            );
            c.request(Method::POST, &url, None, None, S::FORBIDDEN)
                .await;
        }
    }
    admin
        .submit(
            CACHE_PAGE,
            &[("mode", "all"), ("confirm", "flush")],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    admin
        .submit(
            CACHE_PAGE,
            &[("mode", "all"), ("confirm", "全部清退")],
            S::OK,
        )
        .await;
    admin
        .submit(
            CACHE_PAGE,
            &[("mode", "post_list"), ("confirm", "flush")],
            S::OK,
        )
        .await;
    admin
        .submit(MIGRATIONS, &[("confirm", "head")], S::UNPROCESSABLE_ENTITY)
        .await;
    let path = format!("/en{MIGRATIONS}");
    let r = admin
        .submit(&path, &[("confirm", "upgrade head")], S::SEE_OTHER)
        .await;
    assert_eq!(r.headers[header::LOCATION], path);
    let html = admin.get(&path, S::OK).await;
    assert!(html.contains("Up to date") && !html.contains("name=\"confirm\""));
}
