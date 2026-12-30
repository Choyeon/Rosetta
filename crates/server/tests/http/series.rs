use super::*;
use StatusCode as S;

const ADMIN: &str = "/api/admin/series";
const LIST: &str = "/api/series";
const DETAIL: &str = "/api/series/guides";
const COMPLETE: &str = "/api/post_series/complete";

fn parse(body: &str) -> Value {
    serde_json::from_str(body).unwrap()
}
async fn get(c: &Client, path: &str) -> Value {
    parse(&c.get(path, S::OK).await)
}
async fn create(c: &Client) -> i64 {
    let body = json!({"title":{"zh":"指南","en":"Guides","ja":"ガイド","zh_Hant":"指南集"},
        "description":{"zh":"入门","en":"Start","ja":"入門","zh_Hant":"開始"},"slug":"guides","sort_order":3});
    let reply = parse(&c.post(ADMIN, &body, S::CREATED).await.body);
    assert_eq!(reply["post_count"], 0);
    assert_eq!(reply["description"]["ja"], "入門");
    reply["id"].as_i64().unwrap()
}

#[tokio::test]
async fn series_admin_permissions_and_partial_updates() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    let (reader, _) = users::add(&c, "bookreader", "subscriber").await;
    let (admin, _) = users::add(&c, "bookstaff", "admin").await;
    let data = json!({"title":"Other","slug":"other"});
    for (who, status) in [(&guest, S::UNAUTHORIZED), (&reader, S::FORBIDDEN)] {
        who.get(ADMIN, status).await;
        who.post(ADMIN, &data, status).await;
        who.put("/api/admin/series/1", &data, status).await;
        who.put("/api/admin/series/1/toggle", &json!({}), status)
            .await;
        who.request(
            Method::DELETE,
            "/api/admin/series/1",
            Some(ORIGIN),
            None,
            status,
        )
        .await;
    }
    c.request(Method::POST, ADMIN, None, Some(&data), S::FORBIDDEN)
        .await;
    let id = create(&admin).await;
    let path = format!("/api/v1/admin/series/{id}");
    c.post("/api/v1/admin/series", &data, S::CREATED).await;
    let conflict = parse(&c.post(ADMIN, &data, S::BAD_REQUEST).await.body);
    assert_eq!(conflict["error_code"], "SLUG_TAKEN");
    assert_eq!(conflict["success"], false);
    c.put(&path, &json!({"slug":"other"}), S::BAD_REQUEST).await;
    let change =
        json!({"description":{"en":"New"},"cover_image":"/media/a","title":{"ja":"手引き"}});
    let changed = parse(&admin.put(&path, &change, S::OK).await.body);
    assert_eq!(changed["title"]["zh"], "指南");
    assert_eq!(changed["title"]["ja"], "手引き");
    assert_eq!(changed["description"]["zh"], "入门");
    let cleared = parse(
        &c.put(
            &path,
            &json!({"cover_image":null,"description":null}),
            S::OK,
        )
        .await
        .body,
    );
    assert!(cleared["description"].is_null() && cleared["cover_image"].is_null());
    for bad in [
        json!({"slug":" "}),
        json!({"sort_order":-1}),
        json!({"title":{"zh":"<bad>"}}),
        json!({"cover_image":"x".repeat(501)}),
    ] {
        let error = parse(&c.put(&path, &bad, S::UNPROCESSABLE_ENTITY).await.body);
        assert_eq!(error["error_code"], "VALIDATION_FAILED");
    }
    assert_eq!(get(&guest, LIST).await, json!([]));
    assert_eq!(get(&guest, DETAIL).await["posts"], json!([]));
    let toggle = format!("{path}/toggle");
    assert_eq!(
        parse(&c.put(&toggle, &json!({}), S::OK).await.body)["is_active"],
        false
    );
    let filtered = get(&c, "/api/admin/series?is_active=false").await;
    assert_eq!(filtered.as_array().unwrap().len(), 1);
    assert_eq!(filtered[0]["id"], id);
    assert_eq!(
        get(&c, "/api/v1/admin/series?is_active=true").await[0]["slug"],
        "other"
    );
    guest.get(DETAIL, S::NOT_FOUND).await;
    admin.delete(&path).await;
    c.put(&path, &json!({"title":{"zh":"Missing"}}), S::NOT_FOUND)
        .await;
    c.put(&toggle, &json!({}), S::NOT_FOUND).await;
    c.request(Method::DELETE, &path, Some(ORIGIN), None, S::NOT_FOUND)
        .await;
}

#[tokio::test]
async fn series_chapters_publication_and_atomic_edits() {
    let c = Client::installed_owner().await;
    let id = create(&c).await;
    let guest = c.visitor();
    for p in [CATEGORIES, TAGS] {
        c.post(p, &json!({"slug":"field","name":"Field"}), S::CREATED)
            .await;
    }
    let mut item = json!({"slug":"first-post","title":"Chapter one","body":"Text","series_id":id,"series_order":3,"category":"field","tags":["field"]});
    c.post("/api/v1/drafts", &item, S::CREATED).await;
    let stored = c.data("/api/v1/drafts/first-post").await;
    assert_eq!(stored["series_id"], id);
    assert_eq!(get(&c, ADMIN).await[0]["post_count"], 1);
    assert_eq!(get(&guest, LIST).await, json!([]));
    c.post(
        "/api/v1/drafts/first-post/publish",
        &json!({"version":stored["version"]}),
        S::OK,
    )
    .await;
    item["slug"] = json!("next");
    item["series_order"] = json!(2);
    c.post(POSTS, &item, S::CREATED).await;
    c.put(
        ARTICLE,
        &json!({"title":"No","body":"No","series_id":999}),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(c.data(ARTICLE).await["title"], "Chapter one");
    c.put(ARTICLE, &json!({"title":"Updated","body":"Text"}), S::OK)
        .await;
    let article = c.data(ARTICLE).await;
    assert_eq!(article["category"]["slug"], "field");
    assert_eq!(article["tags"][0]["slug"], "field");
    let listing = get(&guest, "/api/v1/series").await;
    assert_eq!(listing[0]["post_count"], 2);
    let detail = get(&guest, "/api/v1/series/guides").await;
    assert_eq!(detail["post_count"], 2);
    assert!(detail.get("is_active").is_none());
    assert_eq!(detail["posts"][0]["slug"], "next");
    let last = &detail["posts"][1];
    assert_eq!(last["title"]["zh"], "Updated");
    assert_eq!(last["reading_time"], 1);
    assert_eq!(last["is_password_protected"], false);
    assert!(last.get("body").is_none());
    c.put(
        ARTICLE,
        &json!({"title":"Updated","body":"Text","series_id":null}),
        S::OK,
    )
    .await;
    assert_eq!(get(&guest, DETAIL).await["post_count"], 1);
    c.delete(&format!("{ADMIN}/{id}")).await;
    guest.get(DETAIL, S::NOT_FOUND).await;
    assert_eq!(c.data("/api/v1/posts/next").await["title"], "Chapter one");
}

#[tokio::test]
async fn series_completion_uses_category_and_title_fallbacks_without_duplicates() {
    let c = Client::installed_owner().await;
    let id = create(&c).await;
    c.post(
        CATEGORIES,
        &json!({"slug":"field","name":"Guides"}),
        S::CREATED,
    )
    .await;
    c.post(
        POSTS,
        &json!({"slug":"topic","title":"Guides","category":"field","body":"Text","series_id":id}),
        S::CREATED,
    )
    .await;
    c.post(
        POSTS,
        &json!({"slug":"other","title":"Category","category":"field","body":"Text"}),
        S::CREATED,
    )
    .await;
    for i in 0..9 {
        c.post(
            POSTS,
            &json!({"slug":format!("post-{i}"),"title":"Guides","body":"Text"}),
            S::CREATED,
        )
        .await;
    }
    let guest = c.visitor();
    let rows = parse(
        &guest
            .post(COMPLETE, &json!({"query":" GUIDES "}), S::OK)
            .await
            .body,
    );
    let values = rows.as_array().unwrap();
    assert_eq!(values.len(), 8);
    assert_eq!(values[0]["slug"], "topic");
    assert_eq!(values[1]["slug"], "other");
    assert_eq!(values.iter().filter(|v| v["slug"] == "topic").count(), 1);
    assert_eq!(values[0].as_object().unwrap().len(), 3);
    for q in [String::new(), "x".repeat(101)] {
        guest
            .post(COMPLETE, &json!({"query":q}), S::UNPROCESSABLE_ENTITY)
            .await;
    }
    assert_eq!(
        parse(
            &guest
                .post(
                    "/api/v1/post_series/complete",
                    &json!({"query":"  "}),
                    S::OK
                )
                .await
                .body
        ),
        json!([])
    );
}

#[tokio::test]
async fn series_detail_shares_localized_chapters_across_slug_views_and_cache_hits() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    let id = create(&c).await;
    let guest = c.visitor();
    for (slug, title, order) in [
        ("first-post", "Middle", 2),
        ("last", "Final", 3),
        ("start", "Start & end", 1),
    ] {
        c.post(POSTS,&json!({"slug":slug,"title":title,"body":"Chapter","series_id":id,"series_order":order}),S::CREATED).await;
    }
    let legacy = "/api/blog/posts/first-post";
    for (lang, prefix, title) in [
        ("zh", "", "指南"),
        ("en", "/en", "Guides"),
        ("ja", "/ja", "ガイド"),
        ("zh_Hant", "/zh_Hant", "指南集"),
    ] {
        let info = json!({"id":id,"slug":"guides","title":title,"position":2,"post_count":3,
            "prev":{"slug":"start","title":"Start & end"},"next":{"slug":"last","title":"Final"}});
        assert_eq!(
            get(&guest, &format!("{legacy}?lang={lang}")).await["series"],
            info
        );
        assert_eq!(
            guest.data(&format!("{ARTICLE}?lang={lang}")).await["series"],
            info
        );
        let html = guest
            .get(&format!("{prefix}/posts/first-post"), S::OK)
            .await;
        let nav = html
            .split_once("class=\"chapter-navigation\"")
            .unwrap()
            .1
            .split_once("</nav>")
            .unwrap()
            .0;
        assert!(nav.contains(title) && nav.contains("Start &amp; end"));
        for path in ["/series/guides", "/posts/start", "/posts/last"] {
            assert!(nav.contains(&format!("href=\"{prefix}{path}\"")));
        }
        assert!(html.contains("class=\"post-navigation\""));
    }
    assert!(c.data("/api/v1/posts/start").await["series"]["prev"].is_null());
    assert!(c.data("/api/v1/posts/last").await["series"]["next"].is_null());
    // Bypass router invalidation to exercise the anonymous cache key itself.
    db.set_post_series("last", Some(id), 0).await.unwrap();
    let moved = get(&guest, legacy).await;
    assert_eq!(moved["series"]["position"], 3);
    assert!(moved["series"]["next"].is_null());
    db.withdraw("start", "base", None).await.unwrap();
    let reduced = get(&guest, legacy).await;
    assert_eq!(reduced["series"]["post_count"], 2);
    assert_eq!(reduced["series"]["prev"]["slug"], "last");
    db.toggle_series(id).await.unwrap();
    assert_eq!(get(&guest, legacy).await.get("series"), Some(&Value::Null));
    assert!(
        !guest
            .get("/posts/first-post", S::OK)
            .await
            .contains("chapter-navigation")
    );
    db.toggle_series(id).await.unwrap();
    db.set_post_series("first-post", None, 0).await.unwrap();
    assert_eq!(guest.data(ARTICLE).await.get("series"), Some(&Value::Null));
}

#[tokio::test]
async fn series_localized_pages_expose_only_active_chapters() {
    let c = Client::installed_owner().await;
    let id = create(&c).await;
    let guest = c.visitor();
    c.post(
        POSTS,
        &json!({"slug":"first-post","title":"Chapter","body":"Text","series_id":id}),
        S::CREATED,
    )
    .await;
    for (prefix, heading, title, desc) in [
        ("", "文章系列", "指南", "入门"),
        ("/en", "Article series", "Guides", "Start"),
        ("/ja", "記事シリーズ", "ガイド", "入門"),
        ("/zh_Hant", "文章系列", "指南集", "開始"),
    ] {
        let home = guest.get(&format!("{prefix}/posts"), S::OK).await;
        assert!(home.contains(&format!("href=\"{prefix}/series\"")));
        let list = guest.get(&format!("{prefix}/series"), S::OK).await;
        assert!(list.contains(heading) && list.contains(title) && list.contains(desc));
        assert!(list.contains(&format!("href=\"{prefix}/series/guides\"")));
        let page = guest.get(&format!("{prefix}/series/guides"), S::OK).await;
        assert!(page.contains(title) && page.contains(desc));
        assert!(page.contains(&format!("href=\"{prefix}/posts/first-post\"")));
        assert!(page.contains("canonical") && page.contains("hreflang"));
        guest
            .get(&format!("{prefix}/series/missing"), S::NOT_FOUND)
            .await;
        guest
            .get(&format!("{prefix}/admin/content/series"), S::SEE_OTHER)
            .await;
        let admin = c
            .get(&format!("{prefix}/admin/content/series"), S::OK)
            .await;
        assert!(admin.contains(&format!("{prefix}/admin/content/series/{id}/edit")));
        assert!(admin.contains("description_zh_hant") && admin.contains(title));
    }
    c.put(&format!("{ADMIN}/{id}/toggle"), &json!({}), S::OK)
        .await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        assert!(
            !guest
                .get(&format!("{prefix}/series"), S::OK)
                .await
                .contains("/series/guides")
        );
        let missing = guest
            .get(&format!("{prefix}/series/guides"), S::NOT_FOUND)
            .await;
        assert!(missing.contains("noindex") && !missing.contains("rel=\"canonical\""));
    }
}

#[tokio::test]
async fn series_native_management_and_editor_forms_round_trip() {
    let c = Client::installed_owner().await;
    let path = "/en/admin/content/series";
    let mut fields = vec![
        ("title", "阅读"),
        ("title_en", "Reading"),
        ("description_ja", "読書"),
        ("slug", "reading"),
        ("is_active", "1"),
    ];
    c.submit(path, &fields, S::SEE_OTHER).await;
    let dup = c.submit(path, &fields, S::BAD_REQUEST).await;
    assert!(dup.body.contains("This series slug is taken.") && dup.body.contains("読書"));
    let row = &get(&c, ADMIN).await[0];
    assert_eq!(row["is_active"], true);
    let id = row["id"].as_i64().unwrap().to_string();
    let edit = format!("{path}/{id}/edit");
    let page = c.get(&edit, S::OK).await;
    assert!(page.contains("読書") && page.contains("Reading"));
    fields.pop();
    fields[1].1 = "Read";
    c.submit(&edit, &fields, S::SEE_OTHER).await;
    assert_eq!(get(&c, ADMIN).await[0]["is_active"], false);
    c.submit(&format!("{path}/{id}/toggle"), &[], S::SEE_OTHER)
        .await;
    let new = c.get("/en/admin/posts/new", S::OK).await;
    assert!(new.contains("series_id") && new.contains("Read"));
    let post = [
        ("title", "Article"),
        ("body", "Text"),
        ("intent", "draft"),
        ("slug", "first-post"),
        ("series_id", id.as_str()),
        ("series_order", "7"),
    ];
    c.submit("/admin/posts/new", &post, S::SEE_OTHER).await;
    let draft = c.data("/api/v1/drafts/first-post").await;
    assert_eq!(draft["series_order"], 7);
    let editor = c.get("/en/admin/drafts/first-post/edit", S::OK).await;
    assert!(editor.contains("Read") && editor.contains("series_order"));
    c.post(
        "/api/v1/drafts/first-post/publish",
        &json!({"version":draft["version"]}),
        S::OK,
    )
    .await;
    assert_eq!(
        get(&c, "/api/series/reading").await["posts"][0]["series_order"],
        7
    );
    c.submit(&format!("{path}/{id}/delete"), &[], S::SEE_OTHER)
        .await;
    assert_eq!(get(&c, ADMIN).await, json!([]));
    c.get(ARTICLE, S::OK).await;
}

#[tokio::test]
async fn series_sitemap_children_are_disjoint_and_follow_visibility() {
    let c = Client::installed_owner().await;
    let id = create(&c).await;
    let guest = c.visitor();
    let terms = "/api/blog/sitemap-taxonomies.xml";
    assert!(!guest.get(terms, S::OK).await.contains("/series"));
    for path in [CATEGORIES, TAGS] {
        c.post(path, &json!({"slug":"field","name":"Field"}), S::CREATED)
            .await;
    }
    c.post(POSTS,&json!({"slug":"first-post","title":"Post","body":"Text","category":"field","tags":["field"],"series_id":id}),S::CREATED).await;
    let mut urls = std::collections::HashSet::new();
    for kind in ["pages", "posts", "taxonomies"] {
        let path = format!("/sitemap-{kind}.xml");
        let reply = guest
            .request(Method::GET, &format!("/api/blog{path}"), None, None, S::OK)
            .await;
        assert!(
            reply.headers[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("application/xml")
        );
        assert_eq!(reply.body, guest.get(&path, S::OK).await);
        let doc = roxmltree::Document::parse(&reply.body).unwrap();
        for row in doc.root_element().children().filter(|n| n.is_element()) {
            let loc = row.first_element_child().unwrap().text().unwrap();
            assert!(urls.insert(loc.to_string()));
            assert_eq!(
                row.children()
                    .filter(|n| n.attribute("hreflang").is_some())
                    .count(),
                5
            );
        }
        match kind {
            "pages" => assert!(reply.body.contains("/en/archive/")),
            "posts" => assert_eq!(reply.body.matches("<loc>").count(), 4),
            _ => {
                for path in [
                    "/en/series/guides",
                    "/ja/categories/field",
                    "/zh_Hant/tags/field",
                    "/authors/",
                ] {
                    assert!(reply.body.contains(path), "{path}");
                }
            }
        }
    }
    let main = guest.get("/sitemap.xml", S::OK).await;
    for loc in &urls {
        assert!(main.contains(&format!("<loc>{loc}</loc>")));
    }
    guest
        .get(
            "/api/blog/sitemap-posts.xml?page=0",
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    assert!(
        !guest
            .get("/sitemap-posts.xml?page=2", S::OK)
            .await
            .contains("<loc>")
    );
    c.put(&format!("{ADMIN}/{id}/toggle"), &json!({}), S::OK)
        .await;
    for path in [terms, "/sitemap.xml"] {
        assert!(!guest.get(path, S::OK).await.contains("/series/guides"));
    }
}
