use super::*;
use StatusCode as S;
use axum::{Extension, extract::ConnectInfo};
use std::net::SocketAddr;

const BOOK: &str = "/api/guestbook";
const ADMIN: &str = "/api/admin/guestbook";
const BATCH: &str = "/api/admin/guestbook/batch";

fn from_peer(c: &Client, group: u8) -> Client {
    let addr = SocketAddr::from(([127, group, 0, 1], 8187));
    Client {
        app: c.app.clone().layer(Extension(ConnectInfo(addr))),
        cookie: c.cookie.clone(),
    }
}
fn parse(body: &str) -> Value {
    serde_json::from_str(body).unwrap()
}
async fn get(c: &Client, path: &str) -> Value {
    parse(&c.get(path, S::OK).await)
}
async fn post(c: &Client, path: &str, data: Value, status: S) -> Value {
    parse(&c.post(path, &data, status).await.body)
}
async fn settings(c: &Client, group: &str, body: Value) {
    c.request(
        Method::PATCH,
        &format!("/api/settings/{group}"),
        Some(ORIGIN),
        Some(&body),
        S::OK,
    )
    .await;
}
async fn new(c: &Client, group: u8, content: &str) -> Value {
    post(
        &from_peer(c, group),
        BOOK,
        json!({"author_name":"Example","content":content}),
        S::CREATED,
    )
    .await
}
async fn change(c: &Client, id: i64, action: &str) -> Value {
    post(c, &format!("{ADMIN}/{id}/{action}"), json!({}), S::OK).await
}
async fn batch(c: &Client, ids: Value, action: &str) -> Value {
    post(c, BATCH, json!({"action":action,"ids":ids}), S::OK).await
}

#[tokio::test]
async fn approval_visibility_privacy_and_staff_permissions() {
    let owner = Client::installed_owner().await;
    let visitor = owner.visitor();
    let (member, _) = users::add(&owner, "reader01", "subscriber").await;
    let (admin, _) = users::add(&owner, "moderator", "admin").await;
    for (c, status) in [(&visitor, S::UNAUTHORIZED), (&member, S::FORBIDDEN)] {
        c.get(ADMIN, status).await;
        c.post(BATCH, &json!({"ids":[1],"action":"approve"}), status)
            .await;
        for action in ["pin", "feature", "approve", "reject", "spam"] {
            c.post(&format!("{ADMIN}/1/{action}"), &json!({}), status)
                .await;
        }
        c.request(
            Method::DELETE,
            &format!("{ADMIN}/1"),
            Some(ORIGIN),
            None,
            status,
        )
        .await;
    }
    settings(&owner, "comments", json!({"require_approval":true})).await;
    let row = post(
        &member,
        BOOK,
        json!({"content":"  unpublished  ","author_email":"private@example.test",
        "qq":"12345678","github":"sample-dev","author_website":"https://example.test/path"}),
        S::CREATED,
    )
    .await;
    assert_eq!(row["author_name"], "reader01");
    assert_eq!(row["content"], "unpublished");
    assert_eq!(row["status"], "pending");
    assert!(row["user_id"].is_number());
    let id = row["id"].as_i64().unwrap();
    let like = format!("{BOOK}/{id}/like");
    assert_eq!(
        get(&visitor, &format!("{BOOK}?status=all&include=trashed")).await["total"],
        0
    );
    assert_eq!(get(&member, BOOK).await["total"], 1);
    assert_eq!(get(&admin, BOOK).await["total"], 0);
    let staff = get(
        &admin,
        &format!("{ADMIN}?keyword=PRIVATE%40&status=pending"),
    )
    .await;
    assert_eq!(staff["items"][0], row);
    for secret in [
        "private@",
        "12345678",
        "sample-dev",
        "author_email",
        "network",
        "user_agent",
        "deleted_at",
        "captcha",
    ] {
        assert!(!staff.to_string().contains(secret));
    }
    assert_eq!(
        post(&visitor, &like, json!({}), S::NOT_FOUND).await["error_code"],
        "GUESTBOOK_ENTRY_NOT_FOUND"
    );
    assert_eq!(change(&admin, id, "reject").await["status"], "rejected");
    assert_eq!(get(&member, BOOK).await["total"], 1);
    assert_eq!(change(&admin, id, "spam").await["status"], "spam");
    assert_eq!(get(&member, BOOK).await["total"], 0);
    assert_eq!(change(&admin, id, "approve").await["status"], "approved");
    assert_eq!(get(&visitor, BOOK).await["total"], 1);
    assert_eq!(
        post(&visitor, &like, json!({}), S::OK).await,
        json!({"success":true,"likes_count":1})
    );
    owner.delete(&format!("{ADMIN}/{id}")).await;
    owner
        .request(
            Method::DELETE,
            &format!("{ADMIN}/{id}"),
            Some(ORIGIN),
            None,
            S::NOT_FOUND,
        )
        .await;
    admin
        .post(&format!("{ADMIN}/{id}/approve"), &json!({}), S::NOT_FOUND)
        .await;
    assert_eq!(
        get(&admin, &format!("{BOOK}?include=trashed")).await["total"],
        0
    );
}

#[tokio::test]
async fn batch_selection_sort_search_and_trash() {
    let c = Client::installed_owner().await;
    let v = c.visitor();
    let first = new(&v, 1, "First note").await["id"].as_i64().unwrap();
    let second = new(&v, 2, "Second note").await["id"].as_i64().unwrap();
    new(&v, 3, "Third note").await;
    assert_eq!(change(&c, first, "pin").await["is_pinned"], true);
    assert_eq!(change(&c, first, "pin").await["is_pinned"], false);
    assert_eq!(change(&c, second, "feature").await["is_featured"], true);
    assert_eq!(change(&c, second, "feature").await["is_featured"], false);
    for _ in 0..2 {
        assert_eq!(
            batch(&c, json!([first, first, 998]), "pin").await["message"],
            "已处理 1 条"
        );
        batch(&c, json!([second]), "feature").await;
    }
    let page = get(&v, &format!("{BOOK}?page_size=1&page=2")).await;
    assert_eq!(page["total_pages"], 3);
    assert_eq!(page["items"][0]["id"], second);
    assert_eq!(get(&v, BOOK).await["items"][0]["id"], first);
    assert_eq!(get(&c, &format!("{ADMIN}?keyword=FIRST")).await["total"], 1);
    assert_eq!(
        get(&c, &format!("{ADMIN}?keyword=example")).await["total"],
        3
    );
    for (op, state) in [
        ("reject", "rejected"),
        ("spam", "spam"),
        ("approve", "approved"),
        ("trash", "trashed"),
    ] {
        batch(&c, json!([first, second]), op).await;
        assert_eq!(
            get(&c, &format!("{ADMIN}?status={state}")).await["total"],
            if op == "approve" { 3 } else { 2 }
        );
    }
    assert_eq!(
        get(&v, &format!("{BOOK}?include=trashed")).await["total"],
        1
    );
    assert_eq!(
        get(&c, &format!("{BOOK}?include=trashed")).await["total"],
        3
    );
    v.post(&format!("{BOOK}/{first}/like"), &json!({}), S::NOT_FOUND)
        .await;
    batch(&c, json!([first]), "restore").await;
    batch(&c, json!([second]), "delete").await;
    assert_eq!(
        get(&c, &format!("{ADMIN}?status=trashed")).await["total"],
        0
    );
    assert_eq!(get(&v, BOOK).await["total"], 2);
    assert_eq!(
        get(&v, &format!("{BOOK}?page=99")).await["items"],
        json!([])
    );
}

#[tokio::test]
async fn settings_captcha_antispam_and_write_limits() {
    let c = Client::installed_owner().await;
    let v = c.visitor();
    assert_eq!(new(&v, 1, "hello there").await["status"], "approved");
    assert_eq!(new(&v, 2, "Click HERE").await["status"], "pending");
    assert_eq!(new(&v, 3, "casino").await["status"], "rejected");
    settings(
        &c,
        "comments",
        json!({"enable_antispam":false,"allow_guest":false}),
    )
    .await;
    assert_eq!(new(&v, 4, "casino").await["status"], "approved");
    let data = json!({"author_name":"Visitor","content":"hello there"});
    let dup = from_peer(&v, 1)
        .post(BOOK, &data, S::TOO_MANY_REQUESTS)
        .await;
    assert_eq!(dup.headers[header::RETRY_AFTER], "30");
    assert_eq!(parse(&dup.body)["error_code"], "TOO_FREQUENT_GUESTBOOK");
    settings(&c, "features", json!({"enable_guestbook":false})).await;
    assert_eq!(
        post(&c, BOOK, data.clone(), S::FORBIDDEN).await["error_code"],
        "GUESTBOOK_DISABLED"
    );
    assert_eq!(get(&v, BOOK).await["total"], 2);
    settings(
        &c,
        "features",
        json!({"enable_guestbook":true,"enable_captcha":true}),
    )
    .await;
    assert_eq!(
        post(&v, BOOK, data.clone(), S::BAD_REQUEST).await["error_code"],
        "CAPTCHA_REQUIRED"
    );
    let key = get(&v, "/api/captcha").await["key"].clone();
    let invalid = json!({"author_name":"Visitor","content":"hello there","captcha_key":key,"captcha_code":"?"});
    for code in ["CAPTCHA_INVALID", "CAPTCHA_EXPIRED"] {
        assert_eq!(
            post(&v, BOOK, invalid.clone(), S::BAD_REQUEST).await["error_code"],
            code
        );
    }
    assert_eq!(
        post(&c, BOOK, json!({"content":"signed member"}), S::CREATED).await["author_name"],
        "owner"
    );
    let other = from_peer(&v, 8);
    for _ in 0..10 {
        other.post(BOOK, &data, S::BAD_REQUEST).await;
    }
    let denied = other.post(BOOK, &data, S::TOO_MANY_REQUESTS).await;
    assert!(denied.headers.contains_key(header::RETRY_AFTER));
    assert_eq!(parse(&denied.body)["error_code"], "RATE_LIMIT_EXCEEDED");
    for i in 1..=30 {
        assert_eq!(
            post(&other, "/api/guestbook/1/like", json!({}), S::OK).await["likes_count"],
            i
        );
    }
    other
        .post("/api/guestbook/1/like", &json!({}), S::TOO_MANY_REQUESTS)
        .await;
}

#[tokio::test]
async fn invalid_data_never_changes_the_book() {
    let c = Client::installed_owner().await;
    let v = c.visitor();
    for path in [
        "?page=0",
        "?page_size=101",
        "?page=-1",
        "?page=9223372036854775807",
        "?page_size=0",
    ] {
        assert_eq!(
            parse(
                &v.get(&format!("{BOOK}{path}"), S::UNPROCESSABLE_ENTITY)
                    .await
            )["error_code"],
            "VALIDATION_ERROR"
        );
    }
    for (idx, bad) in [
        json!({"content":" "}),
        json!({"author_name":" "}),
        json!({"author_email":"broken"}),
        json!({"content":"文".repeat(3001)}),
        json!({"author_website":"javascript:void(0)"}),
        json!({"qq":"123"}),
        json!({"github":"--bad"}),
        json!({"status":"approved"}),
        json!({"user_id":1}),
        json!({"parent_id":1}),
        json!({"author_avatar_source":"file"}),
        json!({"author_name":"x"}),
        json!({"content":"a\u{0}b"}),
    ]
    .into_iter()
    .enumerate()
    {
        let mut data = json!({"author_name":"Visitor","content":"test message"});
        data.as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        let fail = post(
            &from_peer(&v, idx as u8),
            BOOK,
            data,
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert_eq!(fail["success"], false);
        assert!(fail["message"].is_string());
    }
    for bad in [
        json!({"ids":[],"action":"delete"}),
        json!({"ids":vec![2;501],"action":"delete"}),
        json!({"ids":[1],"action":"toggle"}),
        json!({"ids":[1],"action":"spam","extra":false}),
    ] {
        c.post(BATCH, &bad, S::UNPROCESSABLE_ENTITY).await;
    }
    v.request(
        Method::POST,
        BOOK,
        Some("https://other.invalid"),
        Some(&json!({"author_name":"Visitor","content":"blocked"})),
        S::FORBIDDEN,
    )
    .await;
    assert_eq!(
        get(&c, ADMIN).await,
        json!({"items":[],"total":0,"page":1,"page_size":12,"total_pages":0})
    );
}

const MANAGE: &str = "/admin/interaction/guestbook";

fn anonymous_forms(c: &Client) -> Client {
    let mut client = c.visitor();
    client.cookie = Some(String::new());
    client
}

#[tokio::test]
async fn native_forms_share_moderation_across_four_locales() {
    let c = Client::installed_owner().await;
    let v = anonymous_forms(&c);
    let invalid = v
        .submit(
            "/en/guestbook",
            &[("action", "publish"), ("content", "test")],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    assert!(invalid.body.contains("Enter your display name"));
    let reply = v
        .submit(
            "/ja/guestbook",
            &[
                ("action", "publish"),
                ("content", "first <b>tag</b>"),
                ("author_name", "My name"),
                ("author_email", "anon@example.test"),
                ("author_website", "https://example.test"),
            ],
            S::SEE_OTHER,
        )
        .await;
    assert_eq!(
        reply.headers[header::LOCATION],
        "/ja/guestbook?submitted=approved"
    );
    let like = v
        .submit(
            "/guestbook",
            &[("action", "like"), ("id", "1")],
            S::SEE_OTHER,
        )
        .await;
    assert_eq!(like.headers[header::LOCATION], "/guestbook");
    assert_eq!(get(&c, BOOK).await["items"][0]["likes_count"], 1);
    for (prefix, title, admin) in [
        ("", "留言板", "留言管理"),
        ("/en", "Guestbook", "Manage guestbook"),
        ("/ja", "ゲストブック", "ゲストブック管理"),
        ("/zh_Hant", "留言板", "留言管理"),
    ] {
        let path = format!("{prefix}/guestbook");
        let response = v.request(Method::GET, &path, None, None, S::OK).await;
        assert!(
            response.headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        let html = response.body;
        assert!(
            html.contains(title)
                && html.contains("name=\"author_name\"")
                && html.contains("first &lt;b")
        );
        assert!(
            html.contains("ugc nofollow noreferrer")
                && !html.contains("anon@example.test")
                && !html.contains("<b>tag")
        );
        let manage = format!("{prefix}{MANAGE}");
        v.get(&manage, S::SEE_OTHER).await;
        let page = c.get(&manage, S::OK).await;
        assert!(
            page.contains(admin)
                && page.contains("noindex, follow")
                && page.contains("form=\"guestbook-batch\"")
        );
        assert!(
            page.contains("value=\"feature\"")
                && page.contains("value=\"delete\"")
                && !page.contains("anon@example.test")
        );
    }
    let target = format!("/en{MANAGE}?status=all&keyword=My%20name");
    let updated = c
        .submit(&target, &[("action", "pin"), ("id", "1")], S::SEE_OTHER)
        .await;
    assert_eq!(updated.headers[header::LOCATION], target);
    assert_eq!(get(&v, BOOK).await["items"][0]["is_pinned"], true);
    new(&v, 8, "another").await;
    c.submit(
        MANAGE,
        &[
            ("batch", "1"),
            ("action", "trash"),
            ("id", "1"),
            ("id", "2"),
        ],
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(get(&v, BOOK).await["total"], 0);
    let trash = format!("{MANAGE}?status=trashed");
    let html = c.get(&trash, S::OK).await;
    assert!(html.contains("value=\"restore\"") && html.contains("删除后无法恢复"));
    c.submit(&trash, &[("action", "restore"), ("id", "1")], S::SEE_OTHER)
        .await;
    c.submit(&trash, &[("action", "delete"), ("id", "2")], S::SEE_OTHER)
        .await;
    assert_eq!(get(&v, BOOK).await["total"], 1);
    c.submit(
        MANAGE,
        &[("batch", "1"), ("action", "approve")],
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
}

#[tokio::test]
async fn page_links_challenges_and_closed_state() {
    let c = Client::installed_owner().await;
    let v = anonymous_forms(&c);
    for i in 1..=11 {
        new(&v, i, &format!("note-{i:02}")).await;
    }
    let path = "/en/guestbook";
    let first = v.get(path, S::OK).await;
    assert!(first.contains("/en/guestbook?page=2") && !first.contains("note-01"));
    let next = v.get("/en/guestbook?page=2", S::OK).await;
    assert!(
        next.contains("note-01")
            && next.contains("rel=\"prev\"")
            && next.contains("rel=\"canonical\"")
    );
    let out = v
        .request(
            Method::GET,
            "/ja/guestbook?page=3",
            None,
            None,
            S::MOVED_PERMANENTLY,
        )
        .await;
    assert_eq!(out.headers[header::LOCATION], "/ja/guestbook");
    settings(&c, "features", json!({"enable_captcha":true})).await;
    let page = v.get(path, S::OK).await;
    assert!(page.contains("name=\"captcha_key\"") && page.contains("/guestbook/captcha.js"));
    let script = v.get("/guestbook/captcha.js", S::OK).await;
    assert!(script.contains("/api/captcha"));
    let signed = c.get(path, S::OK).await;
    assert!(!signed.contains("name=\"author_name\"") && !signed.contains("captcha_key"));
    let fields = [
        ("action", "publish"),
        ("content", "simple"),
        ("author_name", "Guest"),
    ];
    let err = v.submit(path, &fields, S::BAD_REQUEST).await;
    assert!(err.body.contains("Enter the code in the image"));
    settings(&c, "comments", json!({"require_approval":true})).await;
    let sent = c
        .submit(
            path,
            &[("action", "publish"), ("content", "staff post")],
            S::SEE_OTHER,
        )
        .await;
    assert_eq!(
        sent.headers[header::LOCATION],
        "/en/guestbook?submitted=pending"
    );
    assert!(!v.get(path, S::OK).await.contains("staff post"));
    settings(&c, "features", json!({"enable_guestbook":false})).await;
    let closed = v.get(path, S::OK).await;
    assert!(
        closed.contains("guestbook is closed")
            && !closed.contains("name=\"content\"")
            && closed.contains("note-11")
    );
    v.submit(path, &fields, S::FORBIDDEN).await;
}
