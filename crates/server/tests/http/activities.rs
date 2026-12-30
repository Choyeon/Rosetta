use super::announcements::parse;
use super::*;
use StatusCode as S;
const PUBLIC: &str = "/api/activities";
const ADMIN: &str = "/api/admin/activities";
const PAGE: &str = "/admin/interaction/activities";

#[tokio::test]
async fn timeline_respects_ownership_filters_and_draft_visibility() {
    let c = Client::installed_owner().await;
    let (user, _) = users::add(&c, "timelineuser", "subscriber").await;
    let anon = c.visitor();
    let input = json!({"content":{"zh":"动态","en":"update"},"type":"notice","is_published":false});
    assert_eq!(
        parse(&anon.post(PUBLIC, &input, S::UNAUTHORIZED).await.body)["error_code"],
        "AUTH_REQUIRED"
    );
    assert_eq!(
        parse(&user.post(ADMIN, &input, S::FORBIDDEN).await.body)["error_code"],
        "FORBIDDEN"
    );
    assert_eq!(
        parse(&anon.get(ADMIN, S::UNAUTHORIZED).await)["error_code"],
        "UNAUTHORIZED"
    );
    let row = parse(&user.post(PUBLIC, &input, S::CREATED).await.body);
    assert_eq!(row["author"]["username"], "timelineuser");
    assert_eq!(row["author"].as_object().unwrap().len(), 3);
    let item = format!("{ADMIN}/{}", row["id"]);
    let like = format!("{PUBLIC}/{}/like", row["id"]);
    anon.post(&like, &json!({}), S::NOT_FOUND).await;
    assert_eq!(parse(&anon.get(PUBLIC, S::OK).await)["total"], 0);
    assert_eq!(
        parse(
            &c.get(&format!("{ADMIN}?is_published=false&type=notice"), S::OK)
                .await
        )["items"][0],
        row
    );
    for (m, path) in [
        (Method::PUT, item.clone()),
        (Method::PUT, format!("{item}/toggle")),
        (Method::DELETE, item.clone()),
    ] {
        user.request(m, &path, Some(ORIGIN), Some(&input), S::FORBIDDEN)
            .await;
    }
    let edit = parse(
        &c.put(&item, &json!({"is_published":true}), S::OK)
            .await
            .body,
    );
    assert_eq!(edit["author"], row["author"]);
    assert_eq!(edit["content"], input["content"]);
    let (a, b) = tokio::join!(
        anon.request(Method::POST, &like, Some(ORIGIN), None, S::OK),
        anon.request(Method::POST, &like, Some(ORIGIN), None, S::OK)
    );
    assert_eq!(parse(&a.body)["success"], true);
    assert_eq!(parse(&b.body)["message"], "点赞成功");
    let en = parse(&anon.get("/api/activities?lang=en&type=notice", S::OK).await);
    assert_eq!(en["items"][0]["content"], "update");
    assert_eq!(en["items"][0]["likes_count"], 2);
    assert_eq!(
        parse(
            &anon
                .get("/api/activities?lang=ja&type=unknown", S::OK)
                .await
        )["items"][0]["content"],
        "动态"
    );
    c.post(ADMIN, &json!({"content":{"ja":"二"}}), S::CREATED)
        .await;
    let second = parse(&anon.get("/api/activities?page_size=1&page=2", S::OK).await);
    assert_eq!(second["total_pages"], 2);
    assert_eq!(second["items"][0]["id"], row["id"]);
    assert_eq!(
        parse(
            &c.put(&format!("{item}/toggle"), &json!({}), S::OK)
                .await
                .body
        )["is_published"],
        false
    );
    c.delete(&item).await;
    assert_eq!(
        parse(&c.put(&item, &input, S::NOT_FOUND).await.body)["error_code"],
        "NOT_FOUND"
    );
}

#[tokio::test]
async fn invalid_writes_and_bad_paging_do_not_change_activity() {
    let c = Client::installed_owner().await;
    for value in [
        json!({"content":{"zh":"one"},"author_id":1}),
        json!({"content":{"zh":"one"},"type":"video"}),
        json!({"content":{"en":"文".repeat(1001)}}),
        json!({"content":null}),
        json!({"content":{}}),
    ] {
        let e = parse(&c.post(PUBLIC, &value, S::UNPROCESSABLE_ENTITY).await.body);
        assert_eq!(e["error_code"], "VALIDATION_ERROR");
    }
    for url in [
        "/api/activities?page=0",
        "/api/activities?page_size=101",
        "/api/admin/activities?type=unknown",
        "/api/admin/activities?is_published=wrong",
    ] {
        let e = parse(&c.get(url, S::UNPROCESSABLE_ENTITY).await);
        assert_eq!(e["error_code"], "VALIDATION_ERROR");
        assert!(e["errors"].is_array());
    }
    assert_eq!(parse(&c.get(ADMIN, S::OK).await)["total"], 0);
    let row = parse(
        &c.post(
            PUBLIC,
            &json!({"content":{"zh":"文".repeat(1000)}}),
            S::CREATED,
        )
        .await
        .body,
    );
    assert_eq!(row["type"], "say");
    assert_eq!(row["is_published"], true);
}

#[tokio::test]
async fn four_languages_and_native_activity_forms_share_the_api() {
    let c = Client::installed_owner().await;
    let anon = c.visitor();
    let admin = format!("/en{PAGE}");
    c.submit(
        &admin,
        &[
            ("action", "save"),
            ("type", "link"),
            ("zh", "简体"),
            ("en", "</textarea><b>unsafe</b>"),
            ("ja", "日本語"),
            ("zh_Hant", "繁體"),
            ("is_published", "on"),
        ],
        S::SEE_OTHER,
    )
    .await;
    let row = &parse(&c.get(ADMIN, S::OK).await)["items"][0];
    let id = row["id"].to_string();
    for (prefix, text) in [
        ("", "简体"),
        ("/en", "unsafe"),
        ("/ja", "日本語"),
        ("/zh_Hant", "繁體"),
    ] {
        let path = format!("{prefix}/activity");
        let html = anon.get(&path, S::OK).await;
        assert!(html.contains(text) && html.contains(&format!("{path}?type=link")));
        assert!(!html.contains("<b>unsafe") && !html.contains("value=\"publish\""));
        let manage = c.get(&format!("{prefix}{PAGE}"), S::OK).await;
        assert!(manage.contains("name=\"zh_Hant\"") && !manage.contains("<b>unsafe"));
        anon.get(&format!("{prefix}{PAGE}"), S::SEE_OTHER).await;
    }
    let redir = anon
        .request(
            Method::GET,
            "/ja/activity?type=link&page=9",
            None,
            None,
            S::MOVED_PERMANENTLY,
        )
        .await;
    assert_eq!(redir.headers[header::LOCATION], "/ja/activity?type=link");
    c.submit(
        "/ja/activity",
        &[("action", "like"), ("id", &id)],
        S::SEE_OTHER,
    )
    .await;
    c.submit(
        &admin,
        &[
            ("action", "save"),
            ("id", &id),
            ("type", "update"),
            ("en", "edited"),
        ],
        S::SEE_OTHER,
    )
    .await;
    c.submit(&admin, &[("action", "toggle"), ("id", &id)], S::SEE_OTHER)
        .await;
    let item = &parse(&c.get(PUBLIC, S::OK).await)["items"][0];
    assert_eq!(item["content"], "edited");
    assert_eq!(item["likes_count"], 1);
    c.submit(&admin, &[("action", "delete"), ("id", &id)], S::SEE_OTHER)
        .await;
    c.submit(
        "/ja/activity",
        &[("action", "publish"), ("content", "投稿")],
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(
        parse(&c.get(ADMIN, S::OK).await)["items"][0]["content"],
        json!({"ja":"投稿"})
    );
}
