use super::*;
use StatusCode as S;

const MAP: &str = "/api/seo/sitemap.xml";
const SCORES: &str = "/api/seo/scores";
const REFRESH: &str = "/api/seo/sitemap/generate";

async fn meta(c: &Client, path: &str) -> Value {
    let response = c
        .request(Method::GET, &format!("/api/seo/{path}"), None, None, S::OK)
        .await;
    assert_eq!(response.headers[header::CACHE_CONTROL], "no-store, private");
    serde_json::from_str(&response.body).unwrap()
}

#[tokio::test]
async fn open_graph_and_schema_describe_one_visitor_view_with_clean_text_and_local_urls() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    c.post(
        CATEGORIES,
        &json!({"slug":"field","name":"Field"}),
        S::CREATED,
    )
    .await;
    c.post(
        POSTS,
        &json!({"slug":"hot","title":"News","category":"field",
        "body":"看图 <p>[gallery ids=\"1,2\"]</p>   这是纯文本摘要\n[code] Y [/code]"}),
        S::CREATED,
    )
    .await;
    let og = meta(&guest, "open-graph/article/1").await;
    assert_eq!(og, meta(&c, "open-graph/post/01").await);
    let schema = meta(&guest, "schema/article/1").await;
    assert_eq!(schema, meta(&c, "schema/post/1").await);
    assert_eq!(og["og:url"], format!("{ORIGIN}/posts/slug/hot"));
    assert_eq!(og["og:description"], "看图 这是纯文本摘要 Y");
    assert_eq!(og["twitter:description"], og["og:description"]);
    assert_eq!(og["og:image"], format!("{ORIGIN}/og-default.png"));
    assert_eq!(og["twitter:image"], og["og:image"]);
    assert_eq!(og["og:site_name"], "Field notes");
    assert_eq!(og["article:author"], format!("{ORIGIN}/authors/owner"));
    assert_eq!(schema["@type"], "Article");
    assert_eq!(schema["author"]["url"], og["article:author"]);
    assert_eq!(schema["mainEntityOfPage"]["@id"], og["og:url"]);
    assert_eq!(schema["description"], og["og:description"]);
    assert_eq!(schema["image"], og["og:image"]);
    assert_eq!(schema["articleSection"], "Field");
    assert_eq!(schema["datePublished"], og["article:published_time"]);
    assert_eq!(schema["dateModified"], og["article:modified_time"]);
    for key in ["datePublished", "dateModified"] {
        assert!(schema[key].as_str().unwrap().ends_with('Z'));
    }
    let image = guest
        .request(Method::HEAD, "/og-default.png", None, None, S::OK)
        .await;
    assert_eq!(image.headers[header::CONTENT_TYPE], "image/png");
    c.put(
        "/api/users/me/preferences",
        &json!({"public_profile":false}),
        S::OK,
    )
    .await;
    for client in [&c, &guest] {
        let hidden = meta(client, "schema/article/1").await;
        assert_eq!(
            hidden["author"],
            json!({"@type":"Person","name":"Anonymous","url":null})
        );
        assert!(meta(client, "open-graph/article/1").await["article:author"].is_null());
    }
}

#[tokio::test]
async fn public_metadata_never_discloses_draft_or_withdrawn_content_even_to_its_owner() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    c.post(
        "/api/v1/drafts",
        &json!({"slug":"private","title":"Draft","body":"Secret"}),
        S::CREATED,
    )
    .await;
    for kind in ["open-graph", "schema"] {
        assert_eq!(
            meta(&c, &format!("{kind}/article/1")).await,
            json!({"error":"Article not found"})
        );
        assert_eq!(
            meta(&c, &format!("{kind}/unknown/1")).await,
            json!({"error":"Unsupported resource type"})
        );
        c.get(
            &format!("/api/seo/{kind}/article/not-an-id"),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    db.publish("first", "Public", "Body").await.unwrap();
    assert_eq!(meta(&c, "open-graph/post/1").await["og:title"], "Public");
    db.withdraw("first", "base", None).await.unwrap();
    for kind in ["open-graph", "schema"] {
        let missing = meta(&c, &format!("{kind}/post/999")).await;
        assert_eq!(missing, json!({"error":"Article not found"}));
        assert_eq!(meta(&c, &format!("{kind}/post/1")).await, missing);
        assert_eq!(
            meta(&c.visitor(), &format!("{kind}/article/1")).await,
            missing
        );
    }
}

#[tokio::test]
async fn person_schema_respects_social_and_profile_privacy_and_only_returns_public_fields() {
    let c = Client::installed_owner().await;
    c.put("/api/admin/users/1",&json!({"nickname":"Writer","bio":"About","website":"https://example.test","github":"https://github.com/author"}),S::OK).await;
    let prefs = "/api/users/me/preferences";
    c.put(
        prefs,
        &json!({"show_social_links":false,"show_email":true}),
        S::OK,
    )
    .await;
    let person = meta(&c, "schema/person/1").await;
    assert_eq!(
        person,
        json!({"@context":"https://schema.org","@type":"Person","name":"Writer","description":"About","image":null,"sameAs":[],"url":format!("{ORIGIN}/authors/owner")})
    );
    c.put(prefs, &json!({"show_social_links":true}), S::OK)
        .await;
    assert_eq!(
        meta(&c.visitor(), "schema/person/1").await["sameAs"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    c.put(prefs, &json!({"public_profile":false}), S::OK).await;
    for client in [&c, &c.visitor()] {
        assert_eq!(
            meta(client, "schema/person/1").await,
            json!({"error":"Person not found"})
        );
    }
    assert_eq!(
        meta(&c, "open-graph/person/1").await,
        json!({"error":"Unsupported resource type"})
    );
}

#[tokio::test]
async fn website_and_breadcrumb_use_the_installed_origin_and_site() {
    let guest = Client::installed_owner().await.visitor();
    let site = meta(&guest, "schema/website/1").await;
    assert_eq!(site["@type"], "WebSite");
    assert_eq!(site["url"], ORIGIN);
    assert_eq!(site["name"], "Field notes");
    let crumbs = meta(&guest, "schema/breadcrumb/1").await;
    assert_eq!(crumbs["@type"], "BreadcrumbList");
    assert_eq!(crumbs["itemListElement"][0]["item"], ORIGIN);
}

#[tokio::test]
async fn refresh_expires_both_map_variants_but_not_rss_and_requires_origin_and_staff() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    let (reader, _) = users::add(&c, "refreshreader", "editor").await;
    let (staff, _) = users::add(&c, "refreshadmin", "admin").await;
    let guest = c.visitor();
    db.publish("old", "Old", "Body").await.unwrap();
    let paths = ["/sitemap.xml", "/api/blog/sitemap.xml", MAP];
    for path in paths {
        assert!(guest.get(path, S::OK).await.contains("/posts/old"));
    }
    let rss = guest.get("/rss.xml", S::OK).await;
    // Bypass the HTTP write notification to model an external import.
    db.publish("fresh", "New", "Body").await.unwrap();
    c.request(Method::POST, REFRESH, None, None, S::FORBIDDEN)
        .await;
    guest
        .request(Method::POST, REFRESH, Some(ORIGIN), None, S::UNAUTHORIZED)
        .await;
    reader
        .request(Method::POST, REFRESH, Some(ORIGIN), None, S::FORBIDDEN)
        .await;
    c.get(REFRESH, S::METHOD_NOT_ALLOWED).await;
    for path in paths {
        assert!(!guest.get(path, S::OK).await.contains("/posts/fresh"));
    }
    assert!(
        guest
            .get("/sitemap-posts.xml", S::OK)
            .await
            .contains("/posts/fresh")
    );
    let reply = staff
        .request(Method::POST, REFRESH, Some(ORIGIN), None, S::OK)
        .await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    assert_eq!(
        serde_json::from_str::<Value>(&reply.body).unwrap(),
        json!({"success":true,"message":"Sitemap 缓存已清除，下次访问将重新生成"})
    );
    // Refresh must not eagerly rebuild either representation.
    db.withdraw("old", "base", None).await.unwrap();
    for path in paths {
        let body = guest.get(path, S::OK).await;
        assert!(!body.contains("/posts/old"));
        assert!(body.contains("/posts/fresh"));
        assert_eq!(body.contains("/archive"), path != MAP);
    }
    assert_eq!(guest.get("/rss.xml", S::OK).await, rss);
    c.request(Method::POST, REFRESH, Some(ORIGIN), None, S::OK)
        .await;
}

#[tokio::test]
async fn scores_are_private_and_validate_the_legacy_window_after_authorization() {
    let c = Client::installed_owner().await;
    let (reader, _) = users::add(&c, "scorereader", "subscriber").await;
    c.visitor().get(SCORES, S::UNAUTHORIZED).await;
    reader.get(SCORES, S::FORBIDDEN).await;
    let invalid = format!("{SCORES}?page=-1&page_size=101");
    reader.get(&invalid, S::FORBIDDEN).await;
    let errors: Value =
        serde_json::from_str(&c.get(&invalid, S::UNPROCESSABLE_ENTITY).await).unwrap();
    assert_eq!(errors["errors"].as_array().unwrap().len(), 2);
    for q in ["page=0", "page_size=0", "page=bad"] {
        c.get(&format!("{SCORES}?{q}"), S::UNPROCESSABLE_ENTITY)
            .await;
    }
    let reply = c.request(Method::GET, SCORES, None, None, S::OK).await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    assert_eq!(
        serde_json::from_str::<Value>(&reply.body).unwrap(),
        json!({"items":[],"page":1,"page_size":20,"total":0,"total_pages":0})
    );
}

#[tokio::test]
async fn scores_only_expose_current_published_diagnostics_to_staff() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    let (admin, _) = users::add(&c, "scoreadmin", "admin").await;
    c.post(
        "/api/v1/drafts",
        &json!({"slug":"private","title":"Draft","body":"Secret"}),
        S::CREATED,
    )
    .await;
    db.publish("short", "Hello", "Content").await.unwrap();
    db.publish("long", "Hello World", &"界".repeat(299))
        .await
        .unwrap();
    let get = async |q: &str| {
        serde_json::from_str::<Value>(&admin.get(&format!("{SCORES}?{q}"), S::OK).await).unwrap()
    };
    let page = get("page_size=1&page=2&page=1").await;
    assert_eq!(
        page,
        json!({"page":1,"page_size":1,"total":2,"total_pages":2,
        "items":[{"id":1,"slug":"short","title":"Hello","score":30,
            "suggestions":["标题长度建议控制在 10–60 字符","添加封面图以提升点击率","正文过短，建议不少于 300 字","为文章添加至少一个标签"]}]})
    );
    assert_eq!(get("page=2&page_size=1").await["items"][0]["score"], 55);
    db.withdraw("short", "base", None).await.unwrap();
    assert_eq!(get("").await["total"], 1);
    assert_eq!(get("page=2").await["items"], json!([]));
}

#[tokio::test]
async fn seo_check_is_staff_only_uncached_and_counts_beyond_the_diagnostic_limit() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    let (reader, _) = users::add(&c, "mapreader", "subscriber").await;
    let (staff, _) = users::add(&c, "mapstaff", "admin").await;
    let path = "/api/seo/sitemap-check";
    c.visitor().get(path, S::UNAUTHORIZED).await;
    reader.get(path, S::FORBIDDEN).await;
    assert_eq!(
        c.data(path).await,
        json!({"ok":true,"url_count":0,"errors":[]})
    );
    for id in 1..=52 {
        db.publish(&format!("post-{id}"), "Title", "Text")
            .await
            .unwrap();
    }
    let result = staff.data(path).await;
    assert_eq!(result["url_count"], 52);
    assert_eq!(result["ok"], false);
    let errors = result["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 50);
    assert_eq!(errors[0], "文章 #52 缺少封面图");
    db.withdraw("post-52", "base", None).await.unwrap();
    assert_eq!(staff.data(path).await["url_count"], 51);
}

#[tokio::test]
async fn seo_sitemap_publishes_only_articles_and_terms_with_four_locales() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    assert!(!guest.get(MAP, S::OK).await.contains("<url>"));
    for path in [CATEGORIES, TAGS] {
        c.post(path, &json!({"slug":"field","name":"Field"}), S::CREATED)
            .await;
    }
    c.post(
        "/api/v1/drafts",
        &json!({"slug":"hidden","title":"Draft","body":"Secret"}),
        S::CREATED,
    )
    .await;
    c.post(
        POSTS,
        &json!({"slug":"first-post","title":"Notes","body":"Content"}),
        S::CREATED,
    )
    .await;
    let reply = guest.request(Method::GET, MAP, None, None, S::OK).await;
    assert!(
        reply.headers[header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("application/xml")
    );
    let doc = roxmltree::Document::parse(&reply.body).unwrap();
    let mut seen = std::collections::HashSet::new();
    for url in doc.root_element().children().filter(|n| n.is_element()) {
        let field = |key: &str| {
            url.children()
                .find(|n| n.tag_name().name() == key)
                .and_then(|n| n.text())
        };
        let loc = field("loc").unwrap();
        assert!(seen.insert(loc));
        assert_eq!(
            url.children()
                .filter(|n| n.attribute("hreflang").is_some())
                .count(),
            5
        );
        if loc.ends_with("/posts/first-post") {
            assert!(field("lastmod").unwrap().ends_with('Z'));
            assert_eq!(field("priority"), Some("0.8"));
        } else if loc.ends_with("/tags/field") {
            assert_eq!(field("changefreq"), Some("monthly"));
        } else {
            assert!(loc.ends_with("/categories/field"));
            assert_eq!(field("priority"), Some("0.6"));
        }
    }
    assert_eq!(seen.len(), 12);
    assert!(guest.get("/sitemap.xml", S::OK).await.contains("/archive"));
    assert_eq!(guest.get(MAP, S::OK).await, reply.body);
    let edit = c.data("/api/v1/posts/first-post/edit").await;
    c.post(
        "/api/v1/posts/first-post/withdraw",
        &json!({"version":edit["version"]}),
        S::OK,
    )
    .await;
    assert!(!guest.get(MAP, S::OK).await.contains("first-post"));
}

#[tokio::test]
async fn config_omits_unset_and_private_or_invalid_stored_fields_for_every_visitor() {
    let c = Client::installed_owner().await;
    assert_eq!(meta(&c.visitor(), "config").await, json!({}));
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    let rows = [
        ("SEO_TITLE", "Title"),
        ("SEO_DESCRIPTION", ""),
        ("SEO_AUTHOR", "private@example.test"),
        (
            "SEO_STRUCTURED_DATA",
            r#"{"@type":"Person","email":"private"}"#,
        ),
        ("SEO_IMAGE", "https://example.test/path?key=private"),
        ("SEO_ROBOTS", "User-agent: *\nDisallow: /old"),
        ("SEO_PRIVATE", "private"),
        ("indexnow_key", "private"),
        ("email", "private"),
    ]
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .into_iter()
    .collect();
    db.save_seo_settings(&rows).await.unwrap();
    let expected = json!({"SEO_TITLE":"Title","SEO_DESCRIPTION":"","SEO_ROBOTS":"User-agent: *\nDisallow: /old"});
    assert_eq!(meta(&c.visitor(), "config").await, expected);
    assert_eq!(meta(&c, "config").await, expected);
    for url in ["/robots.txt", "/api/seo/robots.txt"] {
        assert_eq!(
            c.visitor().get(url, S::OK).await,
            "User-agent: *\nDisallow: /old"
        );
    }
}

const CONFIG: &str = "/api/seo/config";

#[tokio::test]
async fn config_write_requires_same_origin_and_current_staff_and_validates_before_mutation() {
    let c = Client::installed_owner().await;
    let (editor, _) = users::add(&c, "seowriter", "editor").await;
    let first = json!({"SEO_TITLE":"Original"});
    c.visitor().put(CONFIG, &first, S::UNAUTHORIZED).await;
    editor.put(CONFIG, &first, S::FORBIDDEN).await;
    for origin in [None, Some("https://other.test")] {
        c.request(Method::PUT, CONFIG, origin, Some(&first), S::FORBIDDEN)
            .await;
    }
    assert_eq!(meta(&c, "config").await, json!({}));
    c.put(CONFIG, &first, S::OK).await;
    for bad in [
        json!([]),
        json!({"SEO_TITLE":"changed","SEO_KEYWORDS":1}),
        json!({"SEO_TITLE":"changed","SEO_ROBOTS":false}),
        json!({"SEO_IMAGE":"//external.test/cover"}),
        json!({"SEO_IMAGE":"https:relative"}),
        json!({"SEO_AUTHOR":"private@example.test"}),
        json!({"SEO_DESCRIPTION":"<b>unsafe</b>"}),
        json!({"SEO_CANONICAL":"https://example.test/?token=private"}),
        json!({"SEO_STRUCTURED_DATA":r#"{"@graph":[{"email":"private"}]}"#}),
        json!({"SEO_STRUCTURED_DATA":r#"{"name":"private\u0040example.test"}"#}),
        json!({"SEO_STRUCTURED_DATA":"{not JSON"}),
        json!({"SEO_TWITTER_SITE":"@not valid"}),
        json!({"SEO_ROBOTS":"x".repeat(16385)}),
    ] {
        c.put(CONFIG, &bad, S::UNPROCESSABLE_ENTITY).await;
    }
    assert_eq!(meta(&c.visitor(), "config").await, first);
}

#[tokio::test]
async fn config_patch_merges_all_public_keys_clears_with_null_and_refreshes_robots_and_maps() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    let (staff, _) = users::add(&c, "seoadmin", "admin").await;
    let guest = c.visitor();
    assert_eq!(meta(&guest, "config").await, json!({}));
    let default = guest.get("/robots.txt", S::OK).await;
    assert!(default.contains("/zh_Hant/admin/"));
    let map = guest.get(MAP, S::OK).await;
    let rss = guest.get("/rss.xml", S::OK).await;
    db.publish("added", "Added", "text").await.unwrap();
    assert_eq!(guest.get(MAP, S::OK).await, map);
    let expected = json!({
        "SEO_TITLE":"新标题","SEO_DESCRIPTION":"Summary","SEO_AUTHOR":"Editor",
        "SEO_KEYWORDS":"article","SEO_IMAGE":"/cover.png","SEO_OG_SITE_NAME":"Site",
        "SEO_CANONICAL":"https://example.test/","SEO_TWITTER_SITE":"@site",
        "SEO_ROBOTS":"User-agent: *\nDisallow: /hidden",
        "SEO_STRUCTURED_DATA":r#"{"@context":"https://schema.org","@type":"WebSite","name":"Site"}"#
    });
    let mut input = expected.clone();
    input["indexnow_key"] = json!("private");
    input["SEO_UNKNOWN"] = json!("private");
    input["email"] = json!("private");
    let reply = staff.put(CONFIG, &input, S::OK).await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    assert_eq!(
        serde_json::from_str::<Value>(&reply.body).unwrap(),
        json!({"success":true,"message":"SEO 配置已更新","data":expected})
    );
    assert_eq!(db.seo_settings().await.unwrap().len(), 10);
    assert_eq!(meta(&guest, "config").await, expected);
    for path in ["/robots.txt", "/api/seo/robots.txt"] {
        let robots = guest.request(Method::GET, path, None, None, S::OK).await;
        assert_eq!(
            robots.headers[header::CONTENT_TYPE],
            "text/plain; charset=utf-8"
        );
        assert_eq!(robots.body, expected["SEO_ROBOTS"]);
    }
    assert!(guest.get(MAP, S::OK).await.contains("/posts/added"));
    assert_eq!(guest.get("/rss.xml", S::OK).await, rss);
    let reply = c
        .put(
            CONFIG,
            &json!({"SEO_TITLE":"Second","SEO_ROBOTS":null}),
            S::OK,
        )
        .await;
    let mut merged = expected;
    merged["SEO_TITLE"] = json!("Second");
    merged["SEO_ROBOTS"] = json!("");
    assert_eq!(
        serde_json::from_str::<Value>(&reply.body).unwrap()["data"],
        merged
    );
    assert_eq!(meta(&guest, "config").await, merged);
    assert_eq!(guest.get("/robots.txt", S::OK).await, default);
}

const GROUP: &str = "/api/settings/seo";

#[tokio::test]
async fn seo_group_merges_defaults_and_is_staff_only() {
    let c = Client::installed_owner().await;
    let (reader, _) = users::add(&c, "seoreader", "subscriber").await;
    c.visitor().get(GROUP, S::UNAUTHORIZED).await;
    reader.get(GROUP, S::FORBIDDEN).await;
    c.get("/api/settings/unknown", S::NOT_FOUND).await;
    let group: Value = serde_json::from_str(&c.get(GROUP, S::OK).await).unwrap();
    assert_eq!(
        group,
        json!({"group":"seo","data":{
            "default_title":"","default_description":"","default_keywords":"","og_image":"",
            "default_og_image":"/og-default.png","twitter_handle":"","robots_txt":"User-agent: *\nAllow: /"
        }})
    );
    assert_eq!(meta(&c, "config").await, json!({}));
}

async fn patch_group(c: &Client, payload: Value, expected: S) -> Value {
    let reply = c
        .request(Method::PATCH, GROUP, Some(ORIGIN), Some(&payload), expected)
        .await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    serde_json::from_str(&reply.body).unwrap()
}

#[tokio::test]
async fn group_patch_overrides_flat_robots_and_updates_metadata_without_leaking_admin_settings() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    db.publish("blog", "Blog", "Body").await.unwrap();
    let guest = c.visitor();
    let (staff, _) = users::add(&c, "groupadmin", "admin").await;
    let (editor, _) = users::add(&c, "groupeditor", "editor").await;
    let flat = json!({"SEO_ROBOTS":"User-agent: *\nDisallow: /one"});
    c.put(CONFIG, &flat, S::OK).await;
    assert_eq!(guest.get("/robots.txt", S::OK).await, flat["SEO_ROBOTS"]);
    let patch = json!({"robots_txt":"User-agent: *\nDisallow: /two","default_og_image":"/share.png",
        "default_description":"Description","twitter_handle":"blog","indexnow_key":"private","email":"private"});
    patch_group(&guest, patch.clone(), S::UNAUTHORIZED).await;
    patch_group(&editor, patch.clone(), S::FORBIDDEN).await;
    c.request(Method::PATCH, GROUP, None, Some(&patch), S::FORBIDDEN)
        .await;
    c.request(
        Method::PATCH,
        "/api/settings/unknown",
        Some(ORIGIN),
        Some(&patch),
        S::NOT_FOUND,
    )
    .await;
    patch_group(&c, json!([]), S::BAD_REQUEST).await;
    for value in [
        json!(false),
        json!("javascript:bad"),
        json!("https://example.test/?key=private"),
    ] {
        patch_group(
            &c,
            json!({"default_og_image":value,"robots_txt":"bad"}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    }
    assert_eq!(guest.get("/robots.txt", S::OK).await, flat["SEO_ROBOTS"]);
    let result = patch_group(&staff, patch.clone(), S::OK).await;
    assert_eq!(result["success"], true);
    assert_eq!(result["group"], "seo");
    assert_eq!(
        result["changed"],
        json!([
            "default_description",
            "default_og_image",
            "robots_txt",
            "twitter_handle"
        ])
    );
    assert!(!result.to_string().contains("private"));
    assert_eq!(db.seo_settings().await.unwrap().len(), 5);
    assert_eq!(
        patch_group(&c, patch.clone(), S::OK).await["changed"],
        json!([])
    );
    assert_eq!(meta(&guest, "config").await, flat);
    assert_eq!(
        guest.get("/api/seo/robots.txt", S::OK).await,
        patch["robots_txt"]
    );
    let og = meta(&guest, "open-graph/article/1").await;
    assert_eq!(og["og:image"], format!("{ORIGIN}/share.png"));
    assert_eq!(og["twitter:image"], og["og:image"]);
    assert_eq!(og["twitter:site"], "@blog");
    assert_eq!(
        meta(&guest, "schema/article/1").await["image"],
        og["og:image"]
    );
    assert_eq!(
        meta(&guest, "schema/website/1").await["description"],
        "Description"
    );
    let new_flat = json!({"SEO_ROBOTS":"User-agent: *\nDisallow: /three"});
    c.put(CONFIG, &new_flat, S::OK).await;
    assert_eq!(guest.get("/robots.txt", S::OK).await, patch["robots_txt"]);
    for fallback in [" ", "User-agent: *\nAllow: /", "User-agent: *\r\nAllow: /"] {
        patch_group(
            &c,
            json!({"robots_txt":fallback,"default_og_image":""}),
            S::OK,
        )
        .await;
        assert_eq!(
            guest.get("/robots.txt", S::OK).await,
            new_flat["SEO_ROBOTS"]
        );
    }
    assert_eq!(
        meta(&guest, "schema/article/1").await["image"],
        format!("{ORIGIN}/og-default.png")
    );
}

#[tokio::test]
async fn public_settings_whitelist_is_independent_of_staff_status_and_follows_patch() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    db.save_seo_settings(
        &[
            ("indexnow_key".into(), "hidden".into()),
            ("email".into(), "hidden".into()),
            ("SEO_AUTHOR".into(), "Not a group key".into()),
            ("default_description".into(), "hidden@example.test".into()),
        ]
        .into(),
    )
    .await
    .unwrap();
    let guest = c.visitor();
    let url = "/api/settings/public";
    let first: Value = serde_json::from_str(&guest.get(url, S::OK).await).unwrap();
    assert_eq!(first["groups"]["seo"]["default_description"], "");
    assert!(!first.to_string().contains("hidden"));
    let payload = json!({"default_title":"Public","default_keywords":"rust","og_image":"/preview.png",
        "indexnow_key":"hidden","email":"hidden","twitter_handle":"@sample"});
    patch_group(&c, payload, S::OK).await;
    let mut basic: Value =
        serde_json::from_str(&c.get("/api/settings/basic", S::OK).await).unwrap();
    assert_eq!(
        basic["data"]
            .as_object_mut()
            .unwrap()
            .remove("about_page_html"),
        Some(json!(""))
    );
    let expected = json!({"groups":{"basic":basic["data"],
        "features":first["groups"]["features"],"comments":first["groups"]["comments"],"seo":{
        "default_title":"Public","default_keywords":"rust","og_image":"/preview.png",
        "twitter_handle":"@sample","default_description":"","default_og_image":"/og-default.png",
        "robots_txt":"User-agent: *\nAllow: /"
    }}});
    for client in [&guest, &c] {
        let data: Value = serde_json::from_str(&client.get(url, S::OK).await).unwrap();
        assert_eq!(data, expected);
    }
}

#[tokio::test]
async fn all_settings_requires_staff_and_matches_single_group_after_writes() {
    let c = Client::installed_owner().await;
    let (staff, _) = users::add(&c, "settingsadmin", "admin").await;
    let (editor, _) = users::add(&c, "settingseditor", "editor").await;
    let path = "/api/settings";
    c.visitor().get(path, S::UNAUTHORIZED).await;
    editor.get(path, S::FORBIDDEN).await;
    patch_group(
        &staff,
        json!({"default_title":"Site","email":"hidden","indexnow_key":"hidden"}),
        S::OK,
    )
    .await;
    let group: Value = serde_json::from_str(&staff.get(GROUP, S::OK).await).unwrap();
    assert_eq!(group["data"]["default_title"], "Site");
    let basic: Value = serde_json::from_str(&c.get("/api/settings/basic", S::OK).await).unwrap();
    let public: Value = serde_json::from_str(&c.get("/api/settings/public", S::OK).await).unwrap();
    for client in [&staff, &c] {
        let reply = client.request(Method::GET, path, None, None, S::OK).await;
        assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
        assert!(!reply.body.contains("hidden"));
        assert_eq!(
            serde_json::from_str::<Value>(&reply.body).unwrap(),
            json!({"groups":{"basic":basic["data"],"seo":group["data"],
                "features":public["groups"]["features"],"comments":public["groups"]["comments"]}})
        );
    }
}

#[tokio::test]
async fn simultaneous_group_and_flat_updates_keep_both_committed_views() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await;
    let guest = c.visitor();
    assert_eq!(meta(&guest, "config").await, json!({}));
    let flat = json!({"SEO_TITLE":"Flat","SEO_ROBOTS":"User-agent: *\nDisallow: /flat"});
    let group = json!({"default_title":"Grouped","robots_txt":"User-agent: *\nDisallow: /group"});
    let (_, saved) = tokio::join!(
        c.put(CONFIG, &flat, S::OK),
        patch_group(&c, group.clone(), S::OK)
    );
    assert_eq!(saved["data"]["default_title"], "Grouped");
    assert_eq!(meta(&guest, "config").await, flat);
    assert_eq!(guest.get("/robots.txt", S::OK).await, group["robots_txt"]);
    let settings: Value =
        serde_json::from_str(&guest.get("/api/settings/public", S::OK).await).unwrap();
    assert_eq!(settings["groups"]["seo"], saved["data"]);
    assert_eq!(db.seo_settings().await.unwrap().len(), 4);
}
