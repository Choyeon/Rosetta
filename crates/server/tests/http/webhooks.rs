use super::announcements::parse;
use super::*;
use StatusCode as S;

const API: &str = "/api/webhooks";
const PAGE: &str = "/admin/system/webhooks";
const DUMMY: &str = "synthetic-key-for-test";

fn input() -> Value {
    json!({"name":"Paper & ink","url":"https://receiver.test/hook","events":["post.created","photo.deleted"],"secret":DUMMY})
}
fn masked(body: &str) {
    for marker in [
        DUMMY,
        "\"secret\":",
        "secret_digest",
        "sha256=",
        "X-Rosetta-Signature",
        "\"payload\":",
    ] {
        assert!(!body.contains(marker), "sensitive webhook field exposed");
    }
}

#[tokio::test]
async fn public_catalog_staff_controls_and_same_origin() {
    let c = Client::installed_owner().await;
    let (user, _) = users::add(&c, "whreader", "subscriber").await;
    let (admin, _) = users::add(&c, "whadmin", "admin").await;
    let anon = c.visitor();
    let events = parse(&anon.get("/api/webhooks/events", S::OK).await);
    let catalog = events["events"].as_array().unwrap();
    assert_eq!(catalog.len(), 19);
    assert_eq!(catalog[0]["type"], "post.created");
    assert_eq!(catalog[18]["description"], "公告删除");
    let html = c.get(PAGE, S::OK).await;
    for e in catalog {
        assert!(html.contains(&format!("name=\"event.{}\"", e["type"].as_str().unwrap())));
    }
    for path in [API, "/api/webhooks/1/deliveries"] {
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
        (Method::POST, API),
        (Method::PUT, "/api/webhooks/1"),
        (Method::DELETE, "/api/webhooks/1"),
        (Method::POST, "/api/webhooks/1/test"),
        (Method::POST, "/api/webhooks/1/regenerate-secret"),
        (Method::POST, "/api/webhooks/deliveries/1/retry"),
    ] {
        for (client, origin, status) in [
            (&anon, Some(ORIGIN), S::UNAUTHORIZED),
            (&user, Some(ORIGIN), S::FORBIDDEN),
            (&c, None, S::FORBIDDEN),
        ] {
            let reply = client
                .request(method.clone(), path, origin, Some(&input()), status)
                .await;
            masked(&reply.body);
        }
    }
    anon.get(PAGE, S::SEE_OTHER).await;
    user.get(PAGE, S::SEE_OTHER).await;
    c.post(API, &input(), S::OK).await;
    let data = parse(
        &admin
            .put("/api/webhooks/1", &json!({"active":false}), S::OK)
            .await
            .body,
    );
    assert_eq!(data["active"], false);
    admin.post("/api/webhooks/1/test", &json!({}), S::OK).await;
    admin
        .post("/api/webhooks/1/regenerate-secret", &json!({}), S::OK)
        .await;
    admin.delete("/api/webhooks/1").await;
}

#[tokio::test]
async fn validation_error_shapes_and_atomic_edits() {
    let c = Client::installed_owner().await;
    c.post(API, &input(), S::OK).await;
    for patch in [
        json!({"name":" "}),
        json!({"name":"x".repeat(101)}),
        json!({"secret":"x".repeat(101)}),
        json!({"url":"short"}),
        json!({"events":[]}),
        json!({"events":["post.created","unknown"]}),
        json!({"provider":"other"}),
        json!({"active":1}),
        json!({"has_secret":false}),
    ] {
        let reply = c
            .put("/api/webhooks/1", &patch, S::UNPROCESSABLE_ENTITY)
            .await;
        let body = parse(&reply.body);
        assert_eq!(body["error_code"], "VALIDATION_ERROR");
        assert!(body["errors"][0]["field"].is_string());
        masked(&reply.body);
    }
    for url in [
        "file:///local",
        "https://localhost/hook",
        "http://127.0.0.1/",
        "http://[::1]/",
        "http://192.168.1.10/",
        "https://user@receiver.test/x",
        "https://receiver.test/?secret=synthetic-key-for-test",
        "https://receiver.test/#secret",
        "https://receiver.test.invalid",
        "https://receiver.test:0/hook",
    ] {
        let reply = c
            .put(
                "/api/webhooks/1",
                &json!({"active":false,"url":url}),
                S::BAD_REQUEST,
            )
            .await;
        masked(&reply.body);
        assert_eq!(parse(&reply.body)["error_code"], "BAD_REQUEST");
    }
    c.post(API, &json!({"name":"missing"}), S::UNPROCESSABLE_ENTITY)
        .await;
    for query in [
        "page=0",
        "page_size=101",
        "page_size=0",
        "page=9223372036854775807",
    ] {
        c.get(&format!("{API}?{query}"), S::UNPROCESSABLE_ENTITY)
            .await;
        c.get(
            &format!("{API}/1/deliveries?{query}"),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    let result = parse(&c.get(API, S::OK).await);
    assert_eq!(result["total"], 1);
    assert_eq!(result["items"][0]["active"], true);
    assert_eq!(result["items"][0]["name"], "Paper & ink");
    c.get("/api/webhooks/bad/deliveries", S::UNPROCESSABLE_ENTITY)
        .await;
    for path in [
        "/api/webhooks/42/test",
        "/api/webhooks/42/regenerate-secret",
        "/api/webhooks/deliveries/42/retry",
    ] {
        assert_eq!(
            parse(&c.post(path, &json!({}), S::NOT_FOUND).await.body)["error_code"],
            "NOT_FOUND"
        );
    }
}

#[tokio::test]
async fn configuration_pagination_and_one_time_rotation() {
    let c = Client::installed_owner().await;
    let reply = c.post(API, &input(), S::OK).await;
    masked(&reply.body);
    let row = parse(&reply.body);
    assert_eq!(row["has_secret"], true);
    assert_eq!(row["provider"], "generic");
    assert_eq!(row["active"], true);
    assert!(row["last_triggered_at"].is_null());
    for provider in ["github", "feishu", "email"] {
        let mut data = input();
        data["provider"] = json!(provider);
        c.post(API, &data, S::OK).await;
    }
    let list = parse(&c.get("/api/webhooks?page_size=1&page=2", S::OK).await);
    assert_eq!(list.as_object().unwrap().len(), 4);
    assert_eq!(list["items"][0]["id"], 3);
    assert_eq!(list["total"], 4);
    for (patch, expected) in [
        (json!({"active":false}), true),
        (json!({"secret":null}), true),
        (json!({"secret":""}), false),
        (json!({"secret":DUMMY}), true),
    ] {
        let edit = c.put("/api/webhooks/1", &patch, S::OK).await;
        masked(&edit.body);
        let row = parse(&edit.body);
        assert_eq!(row["has_secret"], expected);
        assert_eq!(row["active"], false);
        assert_eq!(row["events"], input()["events"]);
    }
    let mut prior = String::new();
    for _ in 0..2 {
        let rotation = c
            .post("/api/webhooks/1/regenerate-secret", &json!({}), S::OK)
            .await;
        assert!(
            rotation.headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        let data = parse(&rotation.body);
        let one_time = data["data"]["secret"].as_str().unwrap();
        assert!(
            one_time.len() == 64
                && one_time.bytes().all(|c| c.is_ascii_hexdigit())
                && one_time != prior
        );
        for body in [c.get(API, S::OK).await, c.get(PAGE, S::OK).await] {
            masked(&body);
            assert!(!body.contains(one_time));
        }
        prior = one_time.to_owned();
    }
}

#[tokio::test]
async fn synthetic_failure_retry_in_place_and_delete() {
    let c = Client::installed_owner().await;
    let mut data = input();
    data["url"] = json!("https://failure.test/hook");
    c.post(API, &data, S::OK).await;
    c.post(API, &input(), S::OK).await;
    let history = "/api/webhooks/1/deliveries";
    for _ in 0..2 {
        let reply = c.post("/api/webhooks/1/test", &json!({}), S::OK).await;
        let result = parse(&reply.body);
        assert_eq!(result["success"], false);
        assert_eq!(result["status_code"], 503);
    }
    let page = parse(&c.get(&format!("{history}?page_size=1&page=2"), S::OK).await);
    assert_eq!(page["total"], 2);
    let first = &page["items"][0];
    assert_eq!(first["id"], 1);
    assert_eq!(first["error"], "HTTP 503");
    assert_eq!(first["event_type"], "test");
    assert_eq!(
        parse(&c.get("/api/webhooks/2/deliveries", S::OK).await)["total"],
        0
    );
    let retry = "/api/webhooks/deliveries/1/retry";
    assert_eq!(
        parse(&c.post(retry, &json!({}), S::OK).await.body)["success"],
        false
    );
    c.put(
        "/api/webhooks/1",
        &json!({"url":"https://ok.test/","active":false}),
        S::OK,
    )
    .await;
    assert_eq!(
        parse(&c.post(retry, &json!({}), S::OK).await.body)["success"],
        true
    );
    let body = c.get(history, S::OK).await;
    masked(&body);
    let result = parse(&body);
    assert_eq!(result["total"], 2);
    assert_eq!(result["items"][0]["id"], 2);
    let updated = &result["items"][1];
    assert_eq!(updated["id"], 1);
    assert_eq!(updated["status_code"], 202);
    assert!(updated["error"].is_null());
    assert_eq!(updated["created_at"], first["created_at"]);
    assert_eq!(
        parse(&c.get(API, S::OK).await)["items"][1]["last_triggered_at"],
        updated["delivered_at"]
    );
    c.delete("/api/webhooks/1").await;
    c.get(history, S::NOT_FOUND).await;
    c.post(retry, &json!({}), S::NOT_FOUND).await;
    c.request(
        Method::DELETE,
        "/api/webhooks/1",
        Some(ORIGIN),
        None,
        S::NOT_FOUND,
    )
    .await;
}

#[tokio::test]
async fn four_languages_native_forms_and_subscription_filter() {
    let c = Client::installed_owner().await;
    let path = format!("/en{PAGE}");
    let fields = [
        ("action", "save"),
        ("name", "Paper & ink"),
        ("url", "https://ok.test/hook"),
        ("provider", "email"),
        ("secret", DUMMY),
        ("event.post.created", "on"),
        ("active", "on"),
    ];
    c.submit(&path, &fields, S::SEE_OTHER).await;
    for (prefix, label) in [
        ("", "新增 Webhook"),
        ("/en", "New webhook"),
        ("/ja", "Webhook を追加"),
        ("/zh_Hant", "新增 Webhook"),
    ] {
        let html = c.get(&format!("{prefix}{PAGE}"), S::OK).await;
        masked(&html);
        assert!(html.contains(label) && html.contains("Paper &amp; ink"));
        assert!(
            html.contains("/api/webhooks/1/regenerate-secret") && html.contains("name=\"clear\"")
        );
        assert!(html.contains(&format!("{prefix}{PAGE}?endpoint=1")));
    }
    let post = |action| [("action", action), ("id", "1")];
    let event = |name| [("action", "simulate"), ("id", "1"), ("event", name)];
    c.submit(&path, &event("post.deleted"), S::UNPROCESSABLE_ENTITY)
        .await;
    c.submit(&path, &post("toggle"), S::SEE_OTHER).await;
    c.submit(&path, &event("post.created"), S::UNPROCESSABLE_ENTITY)
        .await;
    c.submit(&path, &post("toggle"), S::SEE_OTHER).await;
    let reply = c.submit(&path, &event("post.created"), S::SEE_OTHER).await;
    let history = format!("{path}?endpoint=1&page=1");
    assert_eq!(reply.headers[header::LOCATION], history);
    let html = c.get(&history, S::OK).await;
    assert!(html.contains("Delivery history") && html.contains("post.created"));
    c.submit(&history, &post("retry"), S::SEE_OTHER).await;
    c.submit(&path, &post("test"), S::SEE_OTHER).await;
    assert_eq!(
        parse(&c.get("/api/webhooks/1/deliveries", S::OK).await)["total"],
        2
    );
    let mut edit = fields.to_vec();
    edit[4] = ("secret", "");
    edit.extend([("id", "1"), ("clear", "on")]);
    c.submit(&path, &edit, S::SEE_OTHER).await;
    assert_eq!(
        parse(&c.get(API, S::OK).await)["items"][0]["has_secret"],
        false
    );
    c.submit(&path, &post("delete"), S::UNPROCESSABLE_ENTITY)
        .await;
    c.submit(
        &path,
        &[("action", "delete"), ("id", "1"), ("confirm", "on")],
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(parse(&c.get(API, S::OK).await)["total"], 0);
}
