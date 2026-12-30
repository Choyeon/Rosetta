//! Exercise the real HTTP stack against a fresh, isolated installation.

#[path = "http/activities.rs"]
mod activities;
#[path = "http/adjacent.rs"]
mod adjacent;
#[path = "http/admin_tools.rs"]
mod admin_tools;
#[path = "http/announcements.rs"]
mod announcements;
#[path = "http/audit_logs.rs"]
mod audit_logs;
#[path = "http/author_archive.rs"]
mod author_archive;
#[path = "http/batch.rs"]
mod batch;
#[path = "http/by_id.rs"]
mod by_id;
#[path = "http/content_types.rs"]
mod content_types;
#[path = "http/docs.rs"]
mod docs;
#[path = "http/drafts.rs"]
mod drafts;
#[path = "http/friend_links.rs"]
mod friend_links;
#[path = "http/gallery.rs"]
mod gallery;
#[path = "http/guestbook.rs"]
mod guestbook;
#[path = "http/hero.rs"]
mod hero;
#[path = "http/hot.rs"]
mod hot;
#[path = "http/import_export.rs"]
mod import_export;
#[path = "http/media.rs"]
mod media;
#[path = "http/navigation.rs"]
mod navigation;
#[path = "http/pages.rs"]
mod pages;
#[path = "http/plugins.rs"]
mod plugins;
#[path = "http/recommended.rs"]
mod recommended;
#[path = "http/runtime.rs"]
mod runtime;
#[path = "http/schedule.rs"]
mod schedule;
#[path = "http/search_placeholders.rs"]
mod search_placeholders;
#[path = "http/seo.rs"]
mod seo;
#[path = "http/series.rs"]
mod series;
#[path = "http/settings.rs"]
mod settings;
#[path = "http/similar.rs"]
mod similar;
#[path = "http/site_stats.rs"]
mod site_stats;
#[path = "http/sponsors.rs"]
mod sponsors;
#[path = "http/themes.rs"]
mod themes;
#[path = "http/trash.rs"]
mod trash;
#[path = "http/users.rs"]
mod users;
#[path = "http/voting.rs"]
mod voting;
#[path = "http/webhooks.rs"]
mod webhooks;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{HeaderMap, Method, Request, StatusCode, header},
};
use rosetta_database::Database;
use serde_json::{Value, json};
use tower::ServiceExt;

const ORIGIN: &str = "http://127.0.0.1:8187";
const POSTS: &str = "/api/v1/posts";
const ARTICLE: &str = "/api/v1/posts/first-post";
const CATEGORIES: &str = "/api/v1/categories";
const TAGS: &str = "/api/v1/tags";
const CATEGORY: &str = "/api/v1/categories/field";
const TAG: &str = "/api/v1/tags/field";
const REVISIONS: &str = "/api/v1/posts/first-post/revisions";

#[tokio::test]
async fn only_the_owner_can_compare_and_restore_text_without_changing_taxonomy() {
    use StatusCode as S;
    let client = Client::installed_owner().await;
    let reader = Client {
        app: client.app.clone(),
        cookie: None,
    };
    let original = json!({"title":"Old title","body":"\n原文 & <sample>\n\n**Old text**", "slug":"first-post"});
    client.post(POSTS, &original, S::CREATED).await;
    let published = client.data(ARTICLE).await;
    client
        .post(TAGS, &json!({"name":"Trail","slug":"field"}), S::CREATED)
        .await;
    let mut tagged = original.clone();
    tagged["tags"] = json!(["field"]);
    client.put(ARTICLE, &tagged, S::OK).await;
    assert_eq!(client.data(REVISIONS).await["items"], json!([]));
    client
        .put(
            ARTICLE,
            &json!({"title":"Edited","body":"In progress"}),
            S::OK,
        )
        .await;
    let rows = client.data(REVISIONS).await;
    let first = &rows["items"][0];
    assert_eq!(first["title"], "Old title");
    assert!(first.get("body").is_none());
    let id = first["id"].as_i64().unwrap();
    let path = format!("{REVISIONS}/{id}");
    let action = format!("{path}/restore");
    let snapshot = client.data(&path).await;
    assert_eq!(snapshot["body"], original["body"]);
    let stale = json!({"version":snapshot["version"]});
    reader.get(REVISIONS, S::UNAUTHORIZED).await;
    reader.get(&path, S::UNAUTHORIZED).await;
    reader.post(&action, &stale, S::UNAUTHORIZED).await;
    client
        .request(Method::POST, &action, None, Some(&stale), S::FORBIDDEN)
        .await;
    client
        .post(&action, &json!({}), S::UNPROCESSABLE_ENTITY)
        .await;
    client
        .put(
            ARTICLE,
            &json!({"title":"Published","body":"Final text here"}),
            S::OK,
        )
        .await;
    let current = client.data(ARTICLE).await;
    let conflict = client.post(&action, &stale, S::CONFLICT).await;
    assert!(conflict.body.contains("POST_CHANGED"));
    assert_eq!(client.data(ARTICLE).await, current);
    let second = client.data(REVISIONS).await["items"][0]["id"]
        .as_i64()
        .unwrap();
    let pair = format!("{REVISIONS}/compare?rev1={id}&rev2={second}");
    reader.get(&pair, S::UNAUTHORIZED).await;
    let result = client.data(&pair).await;
    assert_eq!(result["revision1"]["body"], original["body"]);
    assert_eq!(result["revision2"]["body"], "In progress");
    client
        .post(
            POSTS,
            &json!({"slug":"other","title":"Two","body":"Other"}),
            S::CREATED,
        )
        .await;
    let foreign = format!("{POSTS}/other/revisions/{id}");
    client.get(&foreign, S::NOT_FOUND).await;
    client
        .post(&format!("{foreign}/restore"), &stale, S::NOT_FOUND)
        .await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let manage = format!("{prefix}/admin/posts/first-post/revisions");
        reader.get(&manage, S::SEE_OTHER).await;
        let review = client
            .request(Method::GET, &format!("{manage}/{id}"), None, None, S::OK)
            .await;
        assert!(
            review.headers[header::CACHE_CONTROL]
                .to_str()
                .unwrap()
                .contains("no-store")
        );
        assert!(review.body.contains("noindex, follow"));
        assert!(review.body.contains(&format!("{manage}/{id}/restore")));
        let compare = client
            .get(&format!("{manage}/{id}?compare={second}"), S::OK)
            .await;
        assert!(!compare.contains("/restore"));
        assert!(!compare.contains("<sample>"));
    }
    let affected = [
        "/",
        "/rss.xml",
        "/en/posts",
        "/tags/field",
        "/archive",
        "/posts/first-post",
    ];
    for url in affected {
        assert!(reader.get(url, S::OK).await.contains("Published"), "{url}");
    }
    let version = client.data(&path).await["version"].clone();
    client
        .post(&action, &json!({"version":version}), S::OK)
        .await;
    let restored = client.data(ARTICLE).await;
    for key in ["title", "body", "word_count", "published_at"] {
        assert_eq!(restored[key], published[key]);
    }
    assert_eq!(restored["tags"], current["tags"]);
    let history = client.data(REVISIONS).await;
    assert_eq!(history["items"][0]["revision_number"], 3);
    assert_eq!(history["items"][0]["title"], "Published");
    for url in affected {
        assert!(reader.get(url, S::OK).await.contains("Old title"), "{url}");
    }
    client.delete(ARTICLE).await;
    client.get(REVISIONS, S::NOT_FOUND).await;
    client.post(POSTS, &original, S::CREATED).await;
    client
        .put(ARTICLE, &json!({"title":"New","body":"Text"}), S::OK)
        .await;
    client.get(&path, S::NOT_FOUND).await;
}

#[tokio::test]
async fn revision_pages_keep_a_selected_comparison_across_pages_and_locales() {
    use StatusCode as S;
    let client = Client::installed_owner().await;
    client
        .post(
            POSTS,
            &json!({"slug":"first-post","title":"Start","body":"Draft"}),
            S::CREATED,
        )
        .await;
    for n in 1..=21 {
        client
            .put(
                ARTICLE,
                &json!({"title":format!("Change {n}"),"body":"Draft"}),
                S::OK,
            )
            .await;
    }
    let first = client.data(REVISIONS).await;
    assert_eq!(first["items"].as_array().unwrap().len(), 20);
    assert_eq!(first["more"], true);
    let selected = first["items"][0]["id"].as_i64().unwrap();
    let last = client.data(&format!("{REVISIONS}?page=2")).await;
    assert_eq!(last["items"][0]["title"], "Start");
    assert_eq!(last["more"], false);
    client
        .get(&format!("{REVISIONS}?page=3"), S::NOT_FOUND)
        .await;
    let base = "/admin/posts/first-post/revisions";
    let html = client
        .get(&format!("/en{base}?compare={selected}&page=2"), S::OK)
        .await;
    assert!(html.contains(&format!("/ja{base}?compare={selected}&amp;page=2")));
    assert!(html.contains(&format!(
        "/en{base}/{selected}?compare={}",
        last["items"][0]["id"]
    )));
}

struct Client {
    app: Router,
    cookie: Option<String>,
}

struct Reply {
    headers: HeaderMap,
    body: String,
}

impl Client {
    async fn installed_owner() -> Self {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        Self::install_on(db).await
    }

    async fn install_on(db: Database) -> Self {
        Self::install_router(rosetta::app(db, ORIGIN).await.unwrap()).await
    }

    async fn install_router(app: Router) -> Self {
        let client = Self { app, cookie: None };
        let password = format!("Aa9!{:032x}", rand::random::<u128>());
        let setup = json!({"site_name":"Field notes","username":"owner","password":password});
        client
            .post("/api/v1/setup", &setup, StatusCode::CREATED)
            .await;
        client.login_as("owner", &password).await
    }

    async fn login_as(&self, username: &str, password: &str) -> Self {
        let mut client = Self {
            app: self.app.clone(),
            cookie: None,
        };
        let login = json!({"username":username,"password":password});
        let reply = client
            .post("/api/v1/auth/login", &login, StatusCode::OK)
            .await;
        let cookie = reply.headers[header::SET_COOKIE].to_str().unwrap();
        client.cookie = Some(cookie.split_once(';').unwrap().0.to_owned());
        client
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        origin: Option<&str>,
        payload: Option<&Value>,
        expected: StatusCode,
    ) -> Reply {
        let mut req = Request::builder()
            .method(method.clone())
            .uri(path)
            .header(header::HOST, "127.0.0.1:8187");
        if let Some(origin) = origin {
            req = req.header(header::ORIGIN, origin);
        }
        if let Some(cookie) = &self.cookie {
            req = req.header(header::COOKIE, cookie);
        }
        let body = if let Some(value) = payload {
            req = req.header(header::CONTENT_TYPE, "application/json");
            Body::from(value.to_string())
        } else {
            Body::empty()
        };
        let response = self
            .app
            .clone()
            .oneshot(req.body(body).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), expected, "{method} {path}");
        let (parts, body) = response.into_parts();
        let bytes = to_bytes(body, 2 * 1024 * 1024).await.unwrap();
        Reply {
            headers: parts.headers,
            body: String::from_utf8(bytes.to_vec()).unwrap(),
        }
    }

    async fn get(&self, path: &str, expected: StatusCode) -> String {
        self.request(Method::GET, path, None, None, expected)
            .await
            .body
    }

    async fn data(&self, path: &str) -> Value {
        let mut result: Value =
            serde_json::from_str(&self.get(path, StatusCode::OK).await).unwrap();
        assert_eq!(result["success"], true, "{path}");
        result["data"].take()
    }

    async fn put(&self, path: &str, payload: &Value, expected: StatusCode) -> Reply {
        self.request(Method::PUT, path, Some(ORIGIN), Some(payload), expected)
            .await
    }

    async fn delete(&self, path: &str) {
        self.request(Method::DELETE, path, Some(ORIGIN), None, StatusCode::OK)
            .await;
    }

    async fn post(&self, path: &str, payload: &Value, expected: StatusCode) -> Reply {
        self.request(Method::POST, path, Some(ORIGIN), Some(payload), expected)
            .await
    }

    async fn check_public_pages(&self, title: &str, text: &str) {
        for prefix in ["", "/en", "/ja", "/zh_Hant"] {
            let path = format!("{prefix}/posts/first-post");
            let html = self.get(&path, StatusCode::OK).await;
            assert!(html.contains(title), "missing title on {path}");
            assert!(html.contains(&format!("<strong>{text}</strong>")), "{path}");
            assert!(html.contains("rel=\"canonical\""), "{path}");
            assert!(html.contains(&format!("{ORIGIN}{path}")), "{path}");
            for lang in ["zh-CN", "en", "ja", "zh-Hant", "x-default"] {
                assert!(
                    html.contains(&format!("hreflang=\"{lang}\"")),
                    "{path} / {lang}"
                );
            }
        }
        for path in ["/", "/posts", "/rss.xml"] {
            assert!(
                self.get(path, StatusCode::OK).await.contains(title),
                "{path}"
            );
        }
    }
}

#[tokio::test]
async fn installation_publishing_and_revocation_work_through_http() {
    use StatusCode as S;
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let mut client = Client {
        app: rosetta::app(db, ORIGIN).await.unwrap(),
        cookie: None,
    };
    let home = client
        .app
        .clone()
        .oneshot(
            Request::get("/")
                .header(header::HOST, "127.0.0.1:8187")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(home.status().is_redirection());
    assert_eq!(home.headers()[header::LOCATION], "/setup");
    client.get(POSTS, S::SERVICE_UNAVAILABLE).await;

    let password = format!("Aa9!{:032x}", rand::random::<u128>());
    let setup = json!({"site_name":"Test journal","username":"owner","password":password});
    let login = json!({"username":"owner","password":password});
    for origin in [None, Some("http://127.0.0.1:8188")] {
        client
            .request(
                Method::POST,
                "/api/v1/setup",
                origin,
                Some(&setup),
                S::FORBIDDEN,
            )
            .await;
    }
    client.post("/api/v1/setup", &setup, S::CREATED).await;
    client.post("/api/v1/setup", &setup, S::CONFLICT).await;
    let article = json!({"slug":"first-post","title":"First headline","body":"**Original**"});
    client.post(POSTS, &article, S::UNAUTHORIZED).await;
    let incorrect = json!({"username":"owner","password":format!("{password}b")});
    client
        .post("/api/v1/auth/login", &incorrect, S::UNAUTHORIZED)
        .await;
    let signed_in = client.post("/api/v1/auth/login", &login, S::OK).await;
    let cookie = signed_in.headers[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.to_ascii_lowercase().contains("httponly"));
    client.cookie = Some(cookie.split_once(';').unwrap().0.to_owned());

    // Prime the public responses before mutating the database.
    for path in ["/", "/posts", "/rss.xml", "/sitemap.xml"] {
        assert!(!client.get(path, S::OK).await.contains("first-post"));
    }
    client.get("/posts/first-post", S::NOT_FOUND).await;
    client
        .request(
            Method::POST,
            POSTS,
            Some("https://other.example"),
            Some(&article),
            S::FORBIDDEN,
        )
        .await;
    client.post(POSTS, &article, S::CREATED).await;
    client.post(POSTS, &article, S::CONFLICT).await;
    let result = client.data(ARTICLE).await;
    for field in ["slug", "body", "title"] {
        assert_eq!(result[field], article[field]);
    }
    client
        .check_public_pages("First headline", "Original")
        .await;
    let sitemap = client.get("/sitemap.xml", S::OK).await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        assert!(sitemap.contains(&format!("<loc>{ORIGIN}{prefix}/posts/first-post</loc>")));
    }

    let update = json!({"title":"Second headline","body":"**Updated**"});
    client.put(ARTICLE, &update, S::OK).await;
    client
        .check_public_pages("Second headline", "Updated")
        .await;
    client.delete(ARTICLE).await;
    client.get(ARTICLE, S::NOT_FOUND).await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        client
            .get(&format!("{prefix}/posts/first-post"), S::NOT_FOUND)
            .await;
    }
    for path in ["/", "/posts", "/rss.xml", "/sitemap.xml"] {
        assert!(
            !client.get(path, S::OK).await.contains("first-post"),
            "{path}"
        );
    }

    client
        .request(
            Method::POST,
            "/api/v1/auth/logout",
            Some(ORIGIN),
            None,
            S::OK,
        )
        .await;
    // Deliberately keep the old cookie to verify server-side revocation.
    client.post(POSTS, &article, S::UNAUTHORIZED).await;
}

#[tokio::test]
async fn post_terms_are_atomic_and_omitted_fields_survive_independent_edits() {
    use StatusCode as S;
    let client = Client::installed_owner().await;
    for path in [CATEGORIES, TAGS] {
        let term = json!({"slug":"field","name":"Field"});
        client.post(path, &term, S::CREATED).await;
        client.post(path, &term, S::CONFLICT).await;
    }
    let mut post = json!({"slug":"first-post","title":"Trail","body":"Walk",
                         "category":"field","tags":["field","absent"]});
    let reply = client.post(POSTS, &post, S::UNPROCESSABLE_ENTITY).await;
    let failure: Value = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(failure["error_code"], "UNKNOWN_TERM");
    client.get(ARTICLE, S::NOT_FOUND).await;
    post["tags"] = json!(["field"]);
    client.post(POSTS, &post, S::CREATED).await;
    let original = client.data(ARTICLE).await;
    assert_eq!(original["category"]["slug"], "field");
    assert_eq!(original["tags"][0]["slug"], "field");

    let bad_edit = json!({"title":"Changed","body":"Changed","category":"","tags":["absent"]});
    client
        .put(ARTICLE, &bad_edit, S::UNPROCESSABLE_ENTITY)
        .await;
    assert_eq!(client.data(ARTICLE).await, original);
    let mut edit = json!({"title":"Journal","body":"Day one"});
    client.put(ARTICLE, &edit, S::OK).await;
    let updated = client.data(ARTICLE).await;
    assert_eq!(updated["title"], "Journal");
    assert_eq!(updated["category"], original["category"]);
    assert_eq!(updated["tags"], original["tags"]);

    for (slug, category, tags) in [
        ("category-only", "field", vec![]),
        ("tag-only", "", vec!["field"]),
    ] {
        let item = json!({"slug":slug,"title":slug,"body":"Note","category":category,"tags":tags});
        client.post(POSTS, &item, S::CREATED).await;
    }
    for path in [CATEGORY, TAG] {
        assert_eq!(client.data(path).await["count"], 2);
    }
    let page = client.data("/api/v1/posts?category=field&tag=field").await;
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["slug"], "first-post");
    assert_eq!(page["items"][0]["tags"], original["tags"]);
    assert_eq!(page["items"][0]["category"], original["category"]);

    edit["category"] = json!("");
    client.put(ARTICLE, &edit, S::OK).await;
    let uncategorized = client.data(ARTICLE).await;
    assert_eq!(uncategorized.get("category"), Some(&Value::Null));
    assert_eq!(uncategorized["tags"], original["tags"]);
    let edit = json!({"title":"Journal","body":"Day two","tags":[]});
    client.put(ARTICLE, &edit, S::OK).await;
    assert_eq!(client.data(ARTICLE).await["tags"], json!([]));
    for path in [CATEGORIES, TAGS] {
        assert_eq!(client.data(path).await[0]["count"], 1);
    }
}

#[tokio::test]
async fn term_changes_refresh_public_pages_and_sitemap_without_deleting_the_post() {
    use StatusCode as S;
    let client = Client::installed_owner().await;
    let reader = Client {
        app: client.app.clone(),
        cookie: None,
    };
    let category = json!({"slug":"field","name":"野外","name_en":"Outdoors",
                          "name_ja":"野外活動","name_zh_hant":"戶外"});
    let tag = json!({"slug":"field","name":"徒步"});
    reader.post(CATEGORIES, &category, S::UNAUTHORIZED).await;
    client
        .post(
            TAGS,
            &json!({"slug":"field","name":"Safe","name_ja":"<b>"}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    client.post(CATEGORIES, &category, S::CREATED).await;
    client.post(TAGS, &tag, S::CREATED).await;
    reader.put(CATEGORY, &tag, S::UNAUTHORIZED).await;
    reader
        .request(Method::DELETE, TAG, Some(ORIGIN), None, S::UNAUTHORIZED)
        .await;
    let post = json!({"slug":"first-post","title":"Trail","body":"Day one",
                      "category":"field","tags":["field"]});
    client.post(POSTS, &post, S::CREATED).await;
    let published = reader.data(ARTICLE).await;
    let date = published["published_at"].as_str().unwrap();
    let year = format!("/archive/{}", &date[..4]);
    let month = format!("{year}/{}", &date[5..7]);
    let sitemap = reader.get("/sitemap.xml", S::OK).await;
    for (prefix, name) in [
        ("", "野外"),
        ("/en", "Outdoors"),
        ("/ja", "野外活動"),
        ("/zh_Hant", "戶外"),
    ] {
        let detail = reader
            .get(&format!("{prefix}/posts/first-post"), S::OK)
            .await;
        for (directory, label) in [("categories", name), ("tags", "徒步")] {
            let index = format!("{prefix}/{directory}");
            let path = format!("{index}/field");
            let link = format!(r#"href="{path}""#);
            assert!(detail.contains(&link) && detail.contains(label), "{path}");
            let listing = reader.get(&index, S::OK).await;
            assert!(
                listing.contains(&link) && listing.contains(label),
                "{index}"
            );
            let archive = reader.get(&path, S::OK).await;
            assert!(
                archive.contains(label) && archive.contains("Trail"),
                "{path}"
            );
            for url in [&index, &path] {
                assert!(
                    sitemap.contains(&format!("<loc>{ORIGIN}{url}</loc>")),
                    "{url}"
                );
            }
        }
        for path in ["/archive", &year, &month] {
            let url = format!("{prefix}{path}");
            let html = reader.get(&url, S::OK).await;
            assert!(
                html.contains(&format!(r#"href="{prefix}/posts/first-post""#)),
                "{url}"
            );
            assert!(
                sitemap.contains(&format!("<loc>{ORIGIN}{url}</loc>")),
                "{url}"
            );
        }
    }
    reader.get(&format!("{year}/13"), S::NOT_FOUND).await;
    reader.get(&format!("{month}?page=2"), S::NOT_FOUND).await;
    client
        .put(CATEGORY, &json!({"name":"山林","name_en":"Woods"}), S::OK)
        .await;
    for path in [
        "/en/categories",
        "/en/categories/field",
        "/en/posts/first-post",
    ] {
        let html = reader.get(path, S::OK).await;
        assert!(
            html.contains("Woods") && !html.contains("Outdoors"),
            "{path}"
        );
    }
    client.delete(TAG).await;
    reader.get(TAG, S::NOT_FOUND).await;
    reader.get("/zh_Hant/tags/field", S::NOT_FOUND).await;
    assert!(!reader.get("/tags", S::OK).await.contains("徒步"));
    let detail = reader.get("/en/posts/first-post", S::OK).await;
    assert!(!detail.contains("/tags/field"));
    assert!(detail.contains("Woods"));
    let updated = reader.get("/sitemap.xml", S::OK).await;
    assert!(!updated.contains("/tags/field"));
    assert!(updated.contains("/categories/field"));
    client.delete(CATEGORY).await;
    reader.get("/categories/field", S::NOT_FOUND).await;
    assert_eq!(reader.data(ARTICLE).await["body"], "Day one");
}

#[tokio::test]
async fn term_pages_have_locale_aware_pagination_and_expire_when_the_last_item_is_deleted() {
    use StatusCode as S;
    let client = Client::installed_owner().await;
    for path in [CATEGORIES, TAGS] {
        client
            .post(path, &json!({"slug":"field","name":"Notes"}), S::CREATED)
            .await;
    }
    for i in 0..21 {
        let item = json!({"slug":format!("note-{i}"),"title":format!("Note {i}"),"body":"x",
                          "category":"field","tags":["field"]});
        client.post(POSTS, &item, S::CREATED).await;
    }
    client
        .post(
            POSTS,
            &json!({"slug":"other","title":"Unrelated","body":"x"}),
            S::CREATED,
        )
        .await;
    let query = "category=field&tag=field";
    let filtered = client.get(&format!("/en/posts?{query}"), S::OK).await;
    assert!(!filtered.contains("Unrelated"));
    assert!(
        filtered.contains(r#"rel="next" href="/en/posts?category=field&amp;tag=field&amp;page=2""#)
    );
    let second = client
        .get(&format!("/en/posts?{query}&page=2"), S::OK)
        .await;
    for link in [
        r#"rel="prev" href="/en/posts?category=field&amp;tag=field""#,
        r#"href="/ja/posts?category=field&amp;tag=field&amp;page=2""#,
        r#"href="/en/posts?category=field""#,
        r#"href="/en/posts?tag=field""#,
        r#"href="/en/posts/note-0""#,
        r#"href="/rss.xml?category=field&amp;tag=field&amp;lang=en""#,
    ] {
        assert!(second.contains(link), "missing {link}");
    }
    assert!(second.contains(&format!(
        r#"rel="canonical" href="{ORIGIN}/en/posts?page=2""#
    )));
    assert_eq!(second.matches(r#"value="field" selected"#).count(), 2);
    assert!(
        client
            .get("/en/posts?category=&tag=", S::OK)
            .await
            .contains("Unrelated")
    );
    client.get("/en/posts?category=absent", S::NOT_FOUND).await;
    let rss = client.get(&format!("/rss.xml?{query}"), S::OK).await;
    assert_eq!(rss.matches("<item>").count(), 20);
    assert!(!rss.contains("Unrelated") && !rss.contains("/note-0<"));
    for directory in ["categories", "tags"] {
        for prefix in ["", "/en", "/ja", "/zh_Hant"] {
            let path = format!("{prefix}/{directory}/field");
            let first = client.get(&path, S::OK).await;
            assert!(
                first.contains(&format!(r#"rel="next" href="{path}?page=2""#)),
                "{path}"
            );
            assert!(!first.contains("Unrelated") && !first.contains("/posts/note-0\""));
            let second = client.get(&format!("{path}?page=2"), S::OK).await;
            assert!(second.contains(&format!(r#"rel="canonical" href="{ORIGIN}{path}?page=2""#)));
            assert!(second.contains(&format!(r#"rel="prev" href="{path}""#)));
            assert!(second.contains(&format!(r#"href="{prefix}/posts/note-0""#)));
            assert!(!second.contains("Unrelated") && !second.contains("rel=\"next\""));
            let missing = client.get(&format!("{path}?page=3"), S::NOT_FOUND).await;
            assert!(missing.contains("noindex") && !missing.contains("canonical"));
        }
    }
    client.delete("/api/v1/posts/note-0").await;
    client
        .get(&format!("/en/posts?{query}&page=2"), S::NOT_FOUND)
        .await;
    client
        .get("/ja/categories/field?page=2", S::NOT_FOUND)
        .await;
    client.get("/en/tags/field?page=2", S::NOT_FOUND).await;
    assert!(
        !client
            .get("/categories/field", S::OK)
            .await
            .contains("rel=\"next\"")
    );
}

#[tokio::test]
async fn archive_routes_validate_dates_and_drop_empty_periods_from_cached_documents() {
    use StatusCode as S;
    let client = Client::installed_owner().await;
    assert_eq!(client.data("/api/v1/archive/stats").await, json!([]));
    assert!(
        client
            .get("/en/archive", S::OK)
            .await
            .contains("Nothing to archive")
    );
    for suffix in [
        "0000", "abcd", "10000", "2024/00", "2024/13", "2024/001", "2024/no",
    ] {
        let html = client
            .get(&format!("/ja/archive/{suffix}"), S::NOT_FOUND)
            .await;
        assert!(html.contains("ページが見つかりません") && !html.contains("canonical"));
        let body = client
            .get(&format!("/api/v1/archive/{suffix}"), S::NOT_FOUND)
            .await;
        assert_eq!(
            serde_json::from_str::<Value>(&body).unwrap()["error_code"],
            "NOT_FOUND"
        );
    }
    let short = client
        .request(
            Method::GET,
            "/ja/archive/2024/2?page=2",
            None,
            None,
            S::PERMANENT_REDIRECT,
        )
        .await;
    assert_eq!(
        short.headers[header::LOCATION],
        "/ja/archive/2024/02?page=2"
    );
    assert!(
        short.headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    let article = json!({"slug":"first-post","title":"Original","body":"First"});
    client.post(POSTS, &article, S::CREATED).await;
    let article = client.data(ARTICLE).await;
    let date = article["published_at"].as_str().unwrap();
    let year = format!("/archive/{}", &date[..4]);
    let month = format!("{year}/{}", &date[5..7]);
    for path in ["/archive", &year, &month] {
        assert!(
            client
                .get(&format!("/en{path}"), S::OK)
                .await
                .contains("Original")
        );
        let api = client.data(&format!("/api/v1{path}")).await;
        assert_eq!(api["items"][0]["slug"], "first-post");
        assert_eq!(api["years"][0]["months"][0]["count"], 1);
        assert_eq!(api["more"], false);
        client
            .get(&format!("/api/v1{path}?page=2"), S::NOT_FOUND)
            .await;
        client.get(&format!("{path}?page=0"), S::NOT_FOUND).await;
    }
    let sitemap = client.get("/sitemap.xml", S::OK).await;
    assert!(sitemap.contains(&month));
    client.delete(ARTICLE).await;
    for path in [&year, &month] {
        client.get(&format!("/en{path}"), S::NOT_FOUND).await;
        client.get(&format!("/api/v1{path}"), S::NOT_FOUND).await;
    }
    assert!(!client.get("/en/archive", S::OK).await.contains("Original"));
    assert!(!client.get("/sitemap.xml", S::OK).await.contains(&year));
}

#[tokio::test]
async fn filtered_feeds_distinguish_namespaces_languages_and_intersections() {
    use StatusCode as S;
    let client = Client::installed_owner().await;
    let absent = client
        .request(Method::GET, "/rss.xml?tag=field", None, None, S::OK)
        .await;
    assert!(
        absent.headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    assert!(!absent.body.contains("<item>"));
    for path in [CATEGORIES, TAGS] {
        client
            .post(
                path,
                &json!({"slug":"field","name":"春","name_en":"Spring & Sea"}),
                S::CREATED,
            )
            .await;
    }
    for (slug, category, tags) in [
        ("first-post", "field", vec!["field"]),
        ("only-category", "field", vec![]),
        ("only-tag", "", vec!["field"]),
    ] {
        client
            .post(
                POSTS,
                &json!({"slug":slug,"title":slug,"body":"x","category":category,"tags":tags}),
                S::CREATED,
            )
            .await;
    }
    let plain = client.get("/rss.xml", S::OK).await;
    assert_eq!(plain.matches("<item>").count(), 3);
    for (query, path, expected) in [
        ("tag=field", "/tags/field", vec!["only-tag", "first-post"]),
        (
            "category=field",
            "/categories/field",
            vec!["only-category", "first-post"],
        ),
        (
            "category=field&tag=field",
            "/posts?category=field&tag=field",
            vec!["first-post"],
        ),
    ] {
        for (code, prefix, suffix) in [
            ("en", "/en", "Latest posts"),
            ("ja", "/ja", "最新記事"),
            ("zh_Hant", "/zh_Hant", "最新文章"),
        ] {
            let url = format!("/rss.xml?{query}&lang={code}");
            let xml = client.get(&url, S::OK).await;
            let document = roxmltree::Document::parse(&xml).unwrap();
            let channel = document.root_element().first_element_child().unwrap();
            let field = |name: &str| {
                channel
                    .children()
                    .find(|n| n.has_tag_name(name))
                    .unwrap()
                    .text()
                    .unwrap()
            };
            assert!(field("description").ends_with(suffix));
            assert_ne!(field("title"), "Field notes");
            assert_eq!(field("link"), format!("{ORIGIN}{prefix}{path}"));
            let atom = channel
                .children()
                .find(|n| n.has_tag_name(("http://www.w3.org/2005/Atom", "link")))
                .unwrap();
            assert_eq!(atom.attribute("href").unwrap(), format!("{ORIGIN}{url}"));
            let titles: Vec<_> = channel
                .children()
                .filter(|n| n.has_tag_name("item"))
                .map(|n| n.first_element_child().unwrap().text().unwrap())
                .collect();
            assert_eq!(titles, expected);
            assert!(xml.contains(&format!("<link>{ORIGIN}{prefix}/posts/first-post</link>")));
            let html = client.get(&format!("{prefix}{path}"), S::OK).await;
            assert!(html.contains(&format!(
                r#"type="application/rss+xml" href="{}""#,
                url.replace('&', "&amp;")
            )));
        }
    }
    for query in ["category=a%3Cb", "tag=UPPER", "lang=fr"] {
        client
            .get(&format!("/rss.xml?{query}"), S::UNPROCESSABLE_ENTITY)
            .await;
    }
    client.delete(TAG).await;
    let xml = client.get("/rss.xml?tag=field&lang=en", S::OK).await;
    assert!(!xml.contains("<item>"));
    assert!(
        client
            .get("/rss.xml?category=field&lang=en", S::OK)
            .await
            .contains("first-post")
    );
}
