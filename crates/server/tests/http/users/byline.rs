//! The article never inherits the profile viewer's privileges.
use super::*;
use std::collections::BTreeSet;

const HTML: &str = "/posts/first-post";
const OLD: &str = "/api/blog/posts/first-post";
const NUMBERED: &str = "/api/blog/posts/id/1";
const PREFS: &str = "/api/users/me/preferences";
const TITLE: &str = "/api/admin/titles";

async fn publish(c: &Client) {
    c.post(
        POSTS,
        &json!({"slug":"first-post","title":"Field report","body":"Public body"}),
        S::CREATED,
    )
    .await;
}

async fn byline(c: &Client) -> Value {
    let mut current = Value::Null;
    for path in [ARTICLE, OLD, NUMBERED] {
        let r = c.request(Method::GET, path, None, None, S::OK).await;
        assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
        let result = value(r);
        let data = if path == ARTICLE {
            assert_eq!(result["success"], true);
            assert_eq!(result["data"]["body"], "Public body");
            &result["data"]
        } else {
            assert_eq!(
                result["id"],
                if path == OLD {
                    json!("first-post")
                } else {
                    json!(1)
                }
            );
            assert_eq!(result["content"], "Public body");
            assert!(result.get("body").is_none());
            &result
        };
        for key in [
            "author_id",
            "generation",
            "version",
            "withdrawn",
            "revision",
        ] {
            assert!(data.get(key).is_none());
        }
        let a = data.get("author").unwrap();
        if path == ARTICLE {
            current = a.clone();
        } else {
            assert_eq!(*a, current);
        }
    }
    current
}

async fn anonymous(c: &Client) {
    assert!(byline(c).await.is_null());
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let page = c.get(&format!("{prefix}{HTML}"), S::OK).await;
        assert!(page.contains("Public body"));
        assert!(page.contains(if prefix == "/en" {
            "Anonymous"
        } else {
            "匿名"
        }));
        for text in [
            "rel=\"author\"",
            "article:author",
            "name=\"author\"",
            "/authors/",
            "title-badge",
            "/media/avatars/",
            "BylineName",
            "BylineTitle",
        ] {
            assert!(!page.contains(text), "{prefix} leaked {text}");
        }
    }
}

#[tokio::test]
async fn exact_public_byline_and_badge_across_locales_and_viewers() {
    let owner = Client::installed_owner().await;
    let (writer, _) = add(&owner, "A/B ?#二", "admin").await;
    let guest = writer.visitor();
    publish(&writer).await;
    let avatar = avatars::stage(&writer).await;
    owner.put("/api/admin/users/2",&json!({
        "nickname":"BylineName & Co","bio":"private-bio","email":"private@example.test",
        "qq":"94239711","website":"https://site.example.test","github":"https://git.example.test",
        "cover_image":"/media/hidden-cover.jpg"
    }),S::OK).await;
    writer
        .put("/api/users/me/avatar", &json!({"avatar":avatar}), S::OK)
        .await;
    writer
        .put(
            PREFS,
            &json!({"show_posts":false,"show_email":true,"show_social_links":true}),
            S::OK,
        )
        .await;
    let name = json!({"zh":"署名","en":"BylineTitle","ja":"執筆者","zh_Hant":"撰稿人"});
    let t = value(owner.post(TITLE,&json!({"name":name,"icon":"star","color":"#ABC","description":{"en":"Hint & details"}}),S::OK).await);
    owner
        .post(
            "/api/admin/titles/assign",
            &json!({"user_id":2,"title_id":t["id"]}),
            S::OK,
        )
        .await;
    for c in [&owner, &writer, &guest] {
        let a = byline(c).await;
        let keys = |obj: &Value| {
            obj.as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(
            keys(&a),
            [
                "id",
                "username",
                "nickname",
                "avatar",
                "created_at",
                "resolved_avatar_url",
                "title"
            ]
            .map(String::from)
            .into()
        );
        assert_eq!(a["id"], 2);
        assert_eq!(a["username"], "A/B ?#二");
        assert!(a["avatar"].is_null());
        assert_eq!(a["resolved_avatar_url"], avatar);
        assert_eq!(
            keys(&a["title"]),
            ["id", "name", "icon", "description", "color"]
                .map(String::from)
                .into()
        );
        assert_eq!(a["title"]["name"], name);
        for (prefix, key) in [
            ("", "zh"),
            ("/en", "en"),
            ("/ja", "ja"),
            ("/zh_Hant", "zh_Hant"),
        ] {
            let r = c
                .request(Method::GET, &format!("{prefix}{HTML}"), None, None, S::OK)
                .await;
            assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
            let page = r.body;
            let url = format!("{prefix}/authors/A%2FB%20%3F%23%E4%BA%8C");
            assert!(page.contains(&format!("href=\"{url}\"")));
            assert!(page.contains("article:author") && page.contains(&format!("{ORIGIN}{url}")));
            assert!(page.contains("BylineName &amp; Co") && page.contains(&avatar));
            assert!(page.contains(name[key].as_str().unwrap()) && page.contains('★'));
            for secret in [
                "94239711",
                "private-bio",
                "example.test",
                "hidden-cover.jpg",
            ] {
                assert!(!page.contains(secret));
            }
        }
    }
    for path in ["/", "/posts", POSTS, "/rss.xml", "/sitemap.xml"] {
        let body = guest.get(path, S::OK).await;
        assert!(
            !body.contains("BylineName")
                && !body.contains("BylineTitle")
                && !body.contains(&avatar)
        );
    }
    writer
        .put(PREFS, &json!({"public_profile":false}), S::OK)
        .await;
    for c in [&owner, &writer, &guest] {
        anonymous(c).await;
    }
    writer
        .put(PREFS, &json!({"public_profile":true}), S::OK)
        .await;
    assert_eq!(byline(&guest).await["id"], 2);
    for status in [
        json!({"is_banned":true}),
        json!({"is_banned":false,"is_active":false}),
    ] {
        owner.put("/api/admin/users/2", &status, S::OK).await;
        anonymous(&guest).await;
    }
    owner
        .put("/api/admin/users/2", &json!({"is_active":true}), S::OK)
        .await;
    assert_eq!(byline(&guest).await["id"], 2);
}

#[tokio::test]
async fn warm_details_follow_another_router_without_receiving_its_events() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("site.db").display());
    let owner = Client::install_on(Database::connect(&url).await.unwrap()).await;
    let (writer, _) = add(&owner, "editor", "admin").await;
    publish(&writer).await;
    let guest = Client {
        app: rosetta::app(Database::connect(&url).await.unwrap(), ORIGIN)
            .await
            .unwrap(),
        cookie: None,
    };
    assert_eq!(byline(&guest).await["username"], "editor");
    assert!(guest.get(HTML, S::OK).await.contains("/authors/editor"));
    owner
        .put(
            "/api/admin/users/2",
            &json!({"username":"..","nickname":"New writer"}),
            S::OK,
        )
        .await;
    assert!(guest.get(HTML, S::OK).await.contains("/authors/id/2"));
    assert_eq!(byline(&guest).await["nickname"], "New writer");
    writer
        .put("/api/users/me", &json!({"nickname":"Latest writer"}), S::OK)
        .await;
    let avatar = avatars::stage(&writer).await;
    assert!(byline(&guest).await["resolved_avatar_url"].is_null());
    writer
        .put("/api/users/me/avatar", &json!({"avatar":avatar}), S::OK)
        .await;
    assert_eq!(byline(&guest).await["resolved_avatar_url"], avatar);
    assert!(guest.get(HTML, S::OK).await.contains(&avatar));
    writer
        .put("/api/users/me", &json!({"avatar_source":"github"}), S::OK)
        .await;
    assert!(byline(&guest).await["resolved_avatar_url"].is_null());
    assert!(!guest.get(HTML, S::OK).await.contains(&avatar));
    let grant = "/api/admin/titles/assign";
    let title = value(
        owner
            .post(TITLE, &json!({"name":{"en":"First badge"}}), S::OK)
            .await,
    );
    let id = title["id"].as_i64().unwrap();
    let assignment = json!({"title_id":id,"user_id":2});
    owner.post(grant, &assignment, S::OK).await;
    for text in ["First badge", "Edited badge"] {
        if text == "Edited badge" {
            owner
                .put(
                    &format!("{TITLE}/{id}"),
                    &json!({"name":{"en":text}}),
                    S::OK,
                )
                .await;
        }
        assert_eq!(byline(&guest).await["title"]["name"]["en"], text);
        assert!(guest.get(HTML, S::OK).await.contains(text));
    }
    writer
        .put(PREFS, &json!({"public_profile":false}), S::OK)
        .await;
    anonymous(&guest).await;
    writer
        .put(PREFS, &json!({"public_profile":true}), S::OK)
        .await;
    assert!(guest.get(HTML, S::OK).await.contains("Edited badge"));
    owner.delete("/api/admin/users/2/title").await;
    assert!(byline(&guest).await["title"].is_null());
    assert!(!guest.get(HTML, S::OK).await.contains("title-badge"));
    owner.post(grant, &assignment, S::OK).await;
    assert!(guest.get(HTML, S::OK).await.contains("Edited badge"));
    owner
        .request(
            Method::DELETE,
            &format!("{TITLE}/{id}"),
            Some(ORIGIN),
            None,
            S::NO_CONTENT,
        )
        .await;
    assert!(byline(&guest).await["title"].is_null());
    assert!(!guest.get(HTML, S::OK).await.contains("title-badge"));
    writer.delete(ARTICLE).await;
    for path in [ARTICLE, OLD, NUMBERED, HTML] {
        guest.get(path, S::NOT_FOUND).await;
    }
    publish(&owner).await;
    assert_eq!(byline(&guest).await["id"], 1);
    let page = guest.get(HTML, S::OK).await;
    assert!(page.contains("/authors/owner") && !page.contains("Latest writer"));
}

#[tokio::test]
async fn localized_detail_errors_never_cache_missing_articles() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    for (prefix, lang, message) in [
        ("", "zh", "找不到这项内容。"),
        ("/en", "en", "Content not found."),
        ("/ja", "ja", "コンテンツが見つかりません。"),
        ("/zh_Hant", "zh_Hant", "找不到這項內容。"),
    ] {
        let page = guest.get(&format!("{prefix}{HTML}"), S::NOT_FOUND).await;
        assert!(page.contains("noindex") && !page.contains("rel=\"author\""));
        for path in [ARTICLE, OLD] {
            let r = guest
                .request(
                    Method::GET,
                    &format!("{path}?lang={lang}"),
                    None,
                    None,
                    S::NOT_FOUND,
                )
                .await;
            assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
            let v = value(r);
            assert_eq!(v["error_code"], "NOT_FOUND");
            assert_eq!(v["message"], message);
        }
    }
    publish(&owner).await;
    assert_eq!(byline(&guest).await["username"], "owner");
    assert!(guest.get(HTML, S::OK).await.contains("rel=\"author\""));
}
