use super::*;

const PUBLIC: &str = "/api/settings/public";
const COMMENTS: &str = "/api/posts/1/comments";
const V1: &str = "/api/v1/posts/note/comments";

fn body(reply: Reply) -> Value {
    serde_json::from_str(&reply.body).unwrap()
}

#[tokio::test]
async fn comment_switches_apply_to_warm_articles_discussions_and_both_writers() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    db.publish("note", "First", "Body").await.unwrap();
    let guest = c.visitor();
    let article = "/en/posts/note";
    let discussion = "/en/comments/note";
    // Each successful write needs a separate reader under the per-post cooldown.
    let (reviewed, _) = users::add(&c, "reviewed", "subscriber").await;
    let (respondent, _) = users::add(&c, "respondent", "subscriber").await;
    let draft = json!({"content":"example"});
    let root = body(c.post(COMMENTS, &draft, S::CREATED).await);
    assert_eq!(root["status"], "approved");
    assert!(
        guest
            .get(article, S::OK)
            .await
            .contains("/comments/note#write")
    );
    assert!(guest.get(discussion, S::OK).await.contains("guest-reply"));
    patch(&c, "comments", json!({"enable":false}), S::OK).await;
    patch(&c, "features", json!({"enable_comments":true}), S::OK).await;
    assert!(
        !guest
            .get(article, S::OK)
            .await
            .contains("/comments/note#write")
    );
    assert!(!c.get(article, S::OK).await.contains("id=\"comment-hint\""));
    let closed = guest.get(discussion, S::OK).await;
    assert!(!closed.contains("guest-comment") && closed.contains("example"));
    for client in [&guest, &c] {
        for path in [COMMENTS, V1] {
            assert_eq!(
                body(client.post(path, &draft, S::FORBIDDEN).await)["error_code"],
                "COMMENTS_DISABLED"
            );
        }
    }
    patch(
        &c,
        "comments",
        json!({"enable":true,"allow_guest":false,"max_length":100,"enable_nested":false}),
        S::OK,
    )
    .await;
    assert!(
        !guest
            .get(article, S::OK)
            .await
            .contains("/comments/note#write")
    );
    assert!(c.get(article, S::OK).await.contains("2–100 characters"));
    assert_eq!(
        body(guest.post(COMMENTS, &draft, S::FORBIDDEN).await)["error_code"],
        "COMMENT_GUEST_NOT_ALLOWED"
    );
    let reply = json!({"content":"reply","parent_id":root["id"]});
    assert_eq!(
        body(c.post(V1, &reply, S::UNPROCESSABLE_ENTITY).await)["error_code"],
        "COMMENT_NESTING_DISABLED"
    );
    let long = json!({"content":"字".repeat(101)});
    assert_eq!(
        body(c.post(COMMENTS, &long, S::UNPROCESSABLE_ENTITY).await)["error_code"],
        "COMMENT_TOO_LONG"
    );
    patch(
        &c,
        "comments",
        json!({"allow_guest":true,"require_approval":true}),
        S::OK,
    )
    .await;
    assert!(
        guest
            .get(article, S::OK)
            .await
            .contains("/comments/note#write")
    );
    let open = guest.get(discussion, S::OK).await;
    assert!(open.contains("guest-comment") && open.contains("2–100 characters"));
    assert!(!open.contains("guest-reply"));
    assert_eq!(
        body(
            reviewed
                .post(COMMENTS, &json!({"content":"字".repeat(100)}), S::CREATED)
                .await
        )["status"],
        "pending"
    );
    patch(
        &c,
        "comments",
        json!({"enable_nested":true,"require_approval":false,"max_length":5000}),
        S::OK,
    )
    .await;
    let form = guest.get(discussion, S::OK).await;
    assert!(form.contains("guest-reply") && form.contains("2–3000 characters"));
    assert_eq!(
        body(respondent.post(COMMENTS, &reply, S::CREATED).await)["status"],
        "approved"
    );
    c.post(
        COMMENTS,
        &json!({"content":"字".repeat(3001)}),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
}

#[tokio::test]
async fn captcha_gates_only_guest_writes_and_tracks_the_rendered_challenge() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    db.publish("note", "First", "Body").await.unwrap();
    let guest = c.visitor();
    let path = "/comments/note";
    assert!(!guest.get(path, S::OK).await.contains("captcha_key"));
    patch(&c, "features", json!({"enable_captcha":true}), S::OK).await;
    assert!(guest.get(path, S::OK).await.contains("captcha_key"));
    assert!(!c.get(path, S::OK).await.contains("captcha_key"));
    let draft = json!({"content":"example"});
    assert_eq!(
        body(guest.post(COMMENTS, &draft, S::BAD_REQUEST).await)["error_code"],
        "CAPTCHA_REQUIRED"
    );
    c.post(COMMENTS, &draft, S::CREATED).await;
    patch(&c, "features", json!({"enable_captcha":false}), S::OK).await;
    assert!(!guest.get(path, S::OK).await.contains("captcha_key"));
    guest.post(COMMENTS, &draft, S::UNPROCESSABLE_ENTITY).await;
}

#[tokio::test]
async fn defaults_and_public_whitelists_match_both_staff_views() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    let groups = read(&guest, PUBLIC).await["groups"].clone();
    assert_eq!(
        groups["features"],
        json!({
            "enable_registration":true,"enable_rss":true,"enable_search":true,
            "enable_sitemap":true,"enable_guestbook":true,"enable_dark_mode":true,
            "enable_like_button":true,"enable_share_buttons":true,
            "enable_reading_progress":true,"enable_captcha":false,"enable_friend_apply":false
        })
    );
    assert_eq!(
        groups["comments"],
        json!({
            "enable":true,"require_approval":false,"allow_guest":true,
            "max_length":3000,"enable_antispam":true,"enable_nested":true
        })
    );
    let mut staff = read(&c, "/api/settings").await["groups"].clone();
    assert_eq!(
        staff["basic"]
            .as_object_mut()
            .unwrap()
            .remove("about_page_html"),
        Some(json!(""))
    );
    assert_eq!(groups, staff);
    for group in ["features", "comments"] {
        let path = format!("/api/settings/{group}");
        assert_eq!(read(&c, &path).await["data"], groups[group]);
        let mut edits = groups[group].clone();
        for v in edits.as_object_mut().unwrap().values_mut() {
            *v = v.as_bool().map_or(json!(5000), |b| json!(!b));
        }
        let first = patch(&c, group, edits.clone(), S::OK).await;
        assert_eq!(
            first["changed"].as_array().unwrap().len(),
            edits.as_object().unwrap().len()
        );
        assert_eq!(first["data"], edits);
        assert_eq!(read(&guest, PUBLIC).await["groups"][group], edits);
        assert_eq!(read(&c, "/api/settings").await["groups"][group], edits);
        assert_eq!(read(&c, &path).await["data"], edits);
        assert_eq!(patch(&c, group, edits, S::OK).await["changed"], json!([]));
    }
}

#[tokio::test]
async fn stored_groups_and_field_overrides_are_filtered_independently_after_restart() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    seed(&db,&[
        ("ENABLE_RSS_FEED","false"),
        ("features",r#"{"enable_rss":false,"enable_comments":false,"enable_captcha":"true","extra":true}"#),
        ("features.enable_rss","true"),("features.enable_sitemap","0"),
        ("comments",r#"{"allow_guest":false,"max_length":99,"enable":"false","extra":false}"#),
        ("comments.allow_guest","null"),("comments.enable_nested","false"),
        ("comments.max_length","5001"),("comments.extra","true")
    ]).await;
    let guest = c.visitor();
    let initial = read(&guest, PUBLIC).await;
    let f = &initial["groups"]["features"];
    let m = &initial["groups"]["comments"];
    assert_eq!(f["enable_rss"], true);
    assert_eq!(f["enable_sitemap"], true);
    assert_eq!(f["enable_captcha"], false);
    assert!(f.get("enable_comments").is_none() && f.get("extra").is_none());
    assert!(m.get("extra").is_none());
    assert_eq!(m["allow_guest"], false);
    assert_eq!(m["enable_nested"], false);
    assert_eq!(m["max_length"], 3000);
    let cfg = read(&guest, CONFIG).await;
    assert_eq!(cfg["enable_comments"], true);
    assert_eq!(cfg["enable_rss"], true);
    assert_eq!(cfg["enable_rss_feed"], false);
    let (a, b, d) = tokio::join!(
        patch(
            &c,
            "comments",
            json!({"enable":false,"max_length":100}),
            S::OK
        ),
        patch(
            &c,
            "comments",
            json!({"allow_guest":true,"extra":true}),
            S::OK
        ),
        patch(
            &c,
            "features",
            json!({"enable_comments":true,"enable_rss":false,"enable_rss_feed":true}),
            S::OK
        )
    );
    assert_eq!(a["changed"], json!(["enable", "max_length"]));
    assert_eq!(b["changed"], json!(["allow_guest"]));
    assert_eq!(d["changed"], json!(["enable_rss"]));
    let live = read(&guest, PUBLIC).await;
    let m = &live["groups"]["comments"];
    assert_eq!(m["max_length"], 100);
    assert_eq!(m["allow_guest"], true);
    assert_eq!(m["enable_nested"], false);
    let cfg = read(&guest, CONFIG).await;
    assert_eq!(cfg["enable_comments"], false);
    assert_eq!(cfg["enable_rss"], false);
    assert!(cfg.get("enable_captcha").is_none() && cfg.get("max_length").is_none());
    let reopened = Client {
        app: rosetta::app(db, ORIGIN).await.unwrap(),
        ..guest
    };
    assert!(!reopened.get("/", S::OK).await.contains("/rss.xml"));
    assert_eq!(read(&reopened, PUBLIC).await, live);
    assert_eq!(read(&reopened, CONFIG).await, cfg);
}

#[tokio::test]
async fn group_permissions_types_and_length_boundaries_reject_whole_batches() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    let guest = c.visitor();
    let (editor, _) = users::add(&c, "groupeditor", "editor").await;
    let (admin, _) = users::add(&c, "groupadmin", "admin").await;
    let initial = read(&guest, PUBLIC).await;
    for (group, key) in [("features", "enable_captcha"), ("comments", "enable")] {
        let path = format!("/api/settings/{group}");
        let change = json!({(key):false});
        for (client, status) in [(&guest, S::UNAUTHORIZED), (&editor, S::FORBIDDEN)] {
            client.get(&path, status).await;
            patch(client, group, change.clone(), status).await;
        }
        c.request(Method::PATCH, &path, None, Some(&change), S::FORBIDDEN)
            .await;
        patch(&admin, group, json!([]), S::BAD_REQUEST).await;
        for bad in [Value::Null, json!("false"), json!(0), json!([])] {
            patch(
                &admin,
                group,
                json!({(key):bad,"enable_rss":false,"allow_guest":false}),
                S::BAD_REQUEST,
            )
            .await;
        }
        assert_eq!(
            patch(&admin, group, json!({"unknown":false}), S::OK).await["changed"],
            json!([])
        );
    }
    for bad in [
        json!(99),
        json!(5001),
        json!(true),
        json!(100.0),
        json!("100"),
        Value::Null,
    ] {
        patch(
            &admin,
            "comments",
            json!({"enable":false,"max_length":bad}),
            S::BAD_REQUEST,
        )
        .await;
    }
    assert_eq!(read(&guest, PUBLIC).await, initial);
    assert!(db.seo_settings().await.unwrap().is_empty());
    patch(&admin, "features", json!({"enable_search":false}), S::OK).await;
    patch(&admin, "comments", json!({"max_length":5000}), S::OK).await;
    assert_eq!(read(&guest, CONFIG).await["enable_search"], false);
    assert_eq!(
        read(&guest, PUBLIC).await["groups"]["comments"]["max_length"],
        5000
    );
}

#[tokio::test]
async fn disabled_feeds_block_warm_xml_and_hide_public_discovery_until_reenabled() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    c.post(TAGS, &json!({"slug":"field","name":"Field"}), S::CREATED)
        .await;
    let rss = ["/rss.xml", "/api/blog/rss?lang=en", "/rss.xml?tag=absent"];
    let pages = ["/", "/en/posts", "/tags/field", "/en/posts?tag=field"];
    let maps = [
        "/sitemap.xml",
        "/api/blog/sitemap.xml",
        "/api/seo/sitemap.xml",
        "/sitemap-pages.xml",
        "/api/blog/sitemap-pages.xml",
        "/sitemap-posts.xml",
        "/api/blog/sitemap-posts.xml?page=1",
        "/sitemap-taxonomies.xml",
        "/api/blog/sitemap-taxonomies.xml",
    ];
    for path in rss.into_iter().chain(maps) {
        guest.get(path, S::OK).await;
    }
    for path in pages {
        assert!(guest.get(path, S::OK).await.contains("/rss.xml"));
    }
    assert!(guest.get("/robots.txt", S::OK).await.contains("Sitemap:"));
    patch(&c, "features", json!({"enable_rss":false}), S::OK).await;
    guest.get("/sitemap.xml", S::OK).await;
    for path in pages {
        let page = guest.get(path, S::OK).await;
        assert!(!page.contains("/rss.xml") && !page.contains("application/rss+xml"));
    }
    patch(&c, "features", json!({"enable_sitemap":false}), S::OK).await;
    for (paths, code) in [
        (rss.as_slice(), "RSS_DISABLED"),
        (maps.as_slice(), "SITEMAP_DISABLED"),
    ] {
        for path in paths {
            let reply = guest
                .request(Method::GET, path, None, None, S::NOT_FOUND)
                .await;
            assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
            assert_eq!(body(reply)["error_code"], code);
        }
    }
    for path in ["/robots.txt", "/api/seo/robots.txt"] {
        assert!(!guest.get(path, S::OK).await.contains("Sitemap:"));
    }
    patch(
        &c,
        "features",
        json!({"enable_rss":true,"enable_sitemap":true}),
        S::OK,
    )
    .await;
    assert!(guest.get("/", S::OK).await.contains("/rss.xml"));
    assert!(guest.get("/robots.txt", S::OK).await.contains("Sitemap:"));
    for path in rss.into_iter().chain(maps) {
        guest.get(path, S::OK).await;
    }
}
