use super::*;
use crate::announcements::parse;

const BASE: &str = "/api/pages";
const PANEL: &str = "/admin/content/pages";
const TRASH: &str = "/api/admin/page-trash";

fn sample(slug: &str) -> Value {
    json!({"slug":slug,"title":{"zh":"独立页示例","en":"Notes"},"content":{"zh":"</textarea><script>fixture</script> [sample]","en":"English notes"}})
}

#[tokio::test]
async fn page_permissions_drafts_sorting_and_validation() {
    let owner = Client::installed_owner().await;
    let (admin, _) = users::add(&owner, "pageadmin", "admin").await;
    let (editor, _) = users::add(&owner, "pagewriter", "editor").await;
    let guest = owner.visitor();
    let mut draft = sample("hidden");
    draft["status"] = json!("draft");
    let created = parse(&admin.post(BASE, &draft, S::CREATED).await.body);
    let path = format!("{BASE}/{}", created["id"]);
    assert_eq!(created.as_object().unwrap().len(), 7);
    assert_eq!(parse(&owner.get("/api/pages/hidden", S::OK).await), created);
    for (client, status, code) in [
        (&guest, S::UNAUTHORIZED, "UNAUTHORIZED"),
        (&editor, S::FORBIDDEN, "FORBIDDEN"),
    ] {
        assert_eq!(parse(&client.get(BASE, S::OK).await)["total"], 0);
        assert_eq!(
            parse(&client.get("/api/pages/hidden", S::NOT_FOUND).await),
            parse(&client.get("/api/pages/absent", S::NOT_FOUND).await)
        );
        client.get(PANEL, S::SEE_OTHER).await;
        client.get(TRASH, status).await;
        for (m, url) in [
            (Method::POST, BASE),
            (Method::PUT, path.as_str()),
            (Method::DELETE, &path),
            (Method::POST, "/api/admin/page-trash/1/restore"),
        ] {
            let err = parse(
                &client
                    .request(m.clone(), url, Some(ORIGIN), Some(&draft), status)
                    .await
                    .body,
            );
            assert_eq!(err["error_code"], code);
            owner
                .request(
                    m,
                    url,
                    Some("https://other.invalid"),
                    Some(&draft),
                    S::FORBIDDEN,
                )
                .await;
        }
    }
    for url in ["/hidden", "/page/hidden", "/ja/hidden"] {
        guest.get(url, S::NOT_FOUND).await;
    }
    let live = parse(&owner.post(BASE, &sample("live"), S::CREATED).await.body);
    let list = parse(&owner.get("/api/pages?page_size=1", S::OK).await);
    assert_eq!(list["items"], json!([live]));
    assert_eq!(list["total_pages"], 2);
    assert_eq!(parse(&guest.get(BASE, S::OK).await)["total"], 1);
    assert_eq!(
        parse(&owner.get("/api/pages?page_size=1&page=2", S::OK).await)["items"][0],
        created
    );
    let err = parse(
        &owner
            .get("/api/pages?page=0&page_size=101", S::UNPROCESSABLE_ENTITY)
            .await,
    );
    assert_eq!(err["errors"].as_array().unwrap().len(), 2);
    for slug in [
        "",
        "A",
        "a/b",
        "a.b",
        "about",
        "guestbook",
        "admin",
        "en",
        "zh_Hant",
        "%2f",
        &"字".repeat(201),
    ] {
        let err = parse(
            &owner
                .post(BASE, &sample(slug), S::UNPROCESSABLE_ENTITY)
                .await
                .body,
        );
        assert_eq!(err["errors"][0]["field"], "body.slug");
        owner
            .put(&path, &json!({"slug":slug}), S::UNPROCESSABLE_ENTITY)
            .await;
    }
    for patch in [
        json!({"status":"private"}),
        json!({"title":null}),
        json!({"title":{"zh":123}}),
        json!({"x":0}),
    ] {
        owner.put(&path, &patch, S::UNPROCESSABLE_ENTITY).await;
    }
    assert_eq!(
        parse(&owner.post(BASE, &sample("live"), S::BAD_REQUEST).await.body)["error_code"],
        "BAD_REQUEST"
    );
    owner
        .put(&path, &json!({"slug":"live"}), S::BAD_REQUEST)
        .await;
    assert_eq!(parse(&owner.get("/api/pages/hidden", S::OK).await), created);
    owner
        .put("/api/pages/abc", &json!({}), S::UNPROCESSABLE_ENTITY)
        .await;
    owner.put("/api/pages/888", &json!({}), S::NOT_FOUND).await;
    owner
        .request(
            Method::DELETE,
            "/api/pages/888",
            Some(ORIGIN),
            None,
            S::NOT_FOUND,
        )
        .await;
}

#[tokio::test]
async fn custom_address_is_localized_escaped_and_tracks_visibility() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    let created = parse(
        &owner
            .post(BASE, &sample("page-test_1"), S::CREATED)
            .await
            .body,
    );
    let path = format!("{BASE}/{}", created["id"]);
    guest.get("/page-test_1", S::OK).await;
    owner
        .put(&path, &json!({"slug":"中文-test_1"}), S::OK)
        .await;
    guest.get("/page-test_1", S::NOT_FOUND).await;
    let slug = "%E4%B8%AD%E6%96%87-test_1";
    for prefix in ["", "/ja", "/en", "/zh_Hant"] {
        let dest = format!("{prefix}/{slug}");
        let html = guest.get(&dest, S::OK).await;
        if prefix == "/en" {
            assert!(html.contains("English notes"))
        } else {
            assert!(
                html.contains("&lt;script&gt;fixture")
                    && html.contains("[sample]")
                    && !html.contains("<script>fixture")
            );
        }
        let alias = guest
            .request(
                Method::GET,
                &format!("{prefix}/page/{slug}?a=1"),
                None,
                None,
                S::MOVED_PERMANENTLY,
            )
            .await;
        assert_eq!(alias.headers[header::LOCATION], format!("{dest}?a=1"));
    }
    let detail = parse(&guest.get(&format!("{BASE}/{slug}"), S::OK).await);
    assert_eq!(detail["content"], created["content"]);
    owner.put(&path, &json!({"status":"draft"}), S::OK).await;
    guest.get(&format!("/{slug}"), S::NOT_FOUND).await;
    owner.delete(&path).await;
    let trash = parse(&owner.get(TRASH, S::OK).await);
    let restore = format!("{TRASH}/{}/restore", trash[0]["id"]);
    let next = parse(
        &owner
            .post(BASE, &sample("中文-test_1"), S::CREATED)
            .await
            .body,
    );
    owner.post(&restore, &json!({}), S::BAD_REQUEST).await;
    owner
        .put(
            &format!("{BASE}/{}", next["id"]),
            &json!({"slug":"replacement"}),
            S::OK,
        )
        .await;
    let back = parse(&owner.post(&restore, &json!({}), S::OK).await.body);
    assert_eq!(back["status"], "draft");
    assert_eq!(back["content"], created["content"]);
    assert_ne!(back["id"], created["id"]);
    owner.post(&restore, &json!({}), S::NOT_FOUND).await;
    guest.get(&format!("{BASE}/{slug}"), S::NOT_FOUND).await;
}

#[tokio::test]
async fn page_forms_round_trip_and_reject_stale_writes() {
    let owner = Client::installed_owner().await;
    let fields = [
        ("action", "save"),
        ("slug", "form"),
        ("title_zh", "标题"),
        ("content_zh", "</textarea><script>fixture</script>"),
        ("status", "draft"),
    ];
    owner.submit(PANEL, &fields, S::SEE_OTHER).await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let url = format!("{prefix}{PANEL}");
        let html = owner.get(&url, S::OK).await;
        assert!(html.contains(&format!("action=\"{url}\"")) && html.contains("content_zh_Hant"));
        assert!(html.contains("&lt;/textarea&gt;") && !html.contains("<script>fixture"));
    }
    let mut edit = fields.to_vec();
    edit.extend([("id", "1"), ("revision", "1")]);
    edit[4] = ("status", "published");
    owner.submit(PANEL, &edit, S::SEE_OTHER).await;
    owner.submit(PANEL, &edit, S::CONFLICT).await;
    owner.visitor().get("/form", S::OK).await;
    owner
        .submit(
            PANEL,
            &[
                ("action", "delete"),
                ("id", "1"),
                ("revision", "2"),
                ("confirm", "yes"),
            ],
            S::SEE_OTHER,
        )
        .await;
    owner.get("/form", S::NOT_FOUND).await;
    owner
        .submit(PANEL, &[("action", "restore"), ("id", "1")], S::SEE_OTHER)
        .await;
    owner.get("/form", S::OK).await;
}
