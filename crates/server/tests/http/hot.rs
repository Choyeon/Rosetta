use super::*;
use StatusCode as S;

const HOT: &str = "/api/blog/posts/hot";
const V1: &str = "/api/v1/hot-posts";

async fn array(c: &Client, path: &str) -> Value {
    let r = c.request(Method::GET, path, None, None, S::OK).await;
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
    let rows: Value = serde_json::from_str(&r.body).unwrap();
    assert!(rows.is_array());
    rows
}

#[tokio::test]
async fn hot_parameters_match_legacy_limits_and_localize_both_errors() {
    let owner = Client::installed_owner().await;
    let c = owner.visitor();
    assert_eq!(array(&c, HOT).await, json!([]));
    for (prefix, lang, empty, msg) in [
        ("", "zh", "还没有发布文章。", "请求参数验证失败"),
        ("/en", "en", "No posts yet.", "Request validation failed"),
        (
            "/ja",
            "ja",
            "まだ記事はありません。",
            "リクエストパラメータの検証に失敗しました",
        ),
        (
            "/zh_Hant",
            "zh_Hant",
            "還沒有發佈文章。",
            "請求參數驗證失敗",
        ),
    ] {
        let page = c.get(&format!("{prefix}/posts/hot"), S::OK).await;
        assert!(page.contains(empty));
        assert!(!page.contains("/posts/slug/hot"));
        let err: Value = serde_json::from_str(
            &c.get(
                &format!("{HOT}?days=366&lang={lang}&limit=0"),
                S::UNPROCESSABLE_ENTITY,
            )
            .await,
        )
        .unwrap();
        assert_eq!(err["error_code"], "VALIDATION_ERROR");
        assert_eq!(err["message"], msg);
        assert_eq!(err["errors"][0]["field"], "query.limit");
        assert_eq!(err["errors"][0]["type"], "greater_than_equal");
        assert_eq!(err["errors"][1]["field"], "query.days");
        assert_eq!(err["errors"][1]["type"], "less_than_equal");
    }
    for q in [
        "days=1&days=a",
        "limit=1&limit=0",
        "limit=51",
        "days=0",
        "limit=1.9",
        "days=",
    ] {
        for (path, code) in [(HOT, "VALIDATION_ERROR"), (V1, "VALIDATION_FAILED")] {
            let err: Value =
                serde_json::from_str(&c.get(&format!("{path}?{q}"), S::UNPROCESSABLE_ENTITY).await)
                    .unwrap();
            assert_eq!(err["error_code"], code);
        }
    }
    for q in [
        "limit=0&limit=1",
        "limit=1.0&days=3_0",
        "limit=50&days=365",
        "days=%2B1",
    ] {
        assert_eq!(array(&c, &format!("{HOT}?{q}")).await, json!([]));
    }
}

#[tokio::test]
async fn hot_slug_has_dedicated_links_and_only_html_gets_count() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let c = owner.visitor();
    db.publish("first", "First", "Public").await?;
    db.publish("hot", "<em>Hot</em>", "**Second**").await?;
    db.publish("slug", "Third", "Third").await?;
    let initial = array(&c, HOT).await;
    assert_eq!(initial[1]["slug"], "hot");
    assert_eq!(initial[1]["id"], 2);
    assert_eq!(initial[1]["views"], 0);
    assert_eq!(initial[1].as_object().unwrap().len(), 8);
    assert_eq!(initial[1]["likes_count"], 0);
    assert_eq!(initial[1]["comments_count"], 0);
    assert_eq!(initial, c.data(V1).await);
    assert_eq!(c.data("/api/v1/posts/hot").await["slug"], "hot");
    for path in ["/api/blog/posts/slug/hot", "/api/blog/posts/id/2"] {
        let post: Value = serde_json::from_str(&c.get(path, S::OK).await)?;
        assert_eq!(post["slug"], "hot");
    }
    for slug in ["hot", "slug"] {
        for tail in ["adjacent", "similar"] {
            c.get(&format!("/api/blog/posts/{slug}/{tail}"), S::OK)
                .await;
        }
    }
    let map = c.get("/sitemap.xml", S::OK).await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        for path in ["/posts/hot", "/posts/slug/hot"] {
            assert_eq!(
                map.matches(&format!("<loc>{ORIGIN}{prefix}{path}</loc>"))
                    .count(),
                1
            );
        }
        let path = format!("{prefix}/posts/slug/hot");
        let jump = c
            .request(
                Method::GET,
                &format!("{prefix}/posts/id/2"),
                None,
                None,
                S::TEMPORARY_REDIRECT,
            )
            .await;
        assert_eq!(jump.headers[header::LOCATION], path);
        c.request(Method::HEAD, &path, None, None, S::OK).await;
        let html = c.get(&format!("{prefix}/posts/hot"), S::OK).await;
        assert!(html.contains(&format!("href=\"{path}\"")));
        assert!(html.contains("&lt;em&gt;Hot&lt;/em&gt;"));
        assert!(!html.contains("<em>Hot</em>"));
        for list in ["/", "/posts", "/rss.xml"] {
            let url = if list == "/rss.xml" {
                list.into()
            } else if list == "/" && !prefix.is_empty() {
                prefix.to_owned()
            } else {
                format!("{prefix}{list}")
            };
            let expected = if list == "/rss.xml" {
                "/posts/slug/hot"
            } else {
                &path
            };
            assert!(c.get(&url, S::OK).await.contains(expected));
        }
    }
    assert_eq!(array(&c, HOT).await, initial);
    for n in 1..=3 {
        let page = c.get("/en/posts/slug/hot", S::OK).await;
        assert!(page.contains(&format!(
            "rel=\"canonical\" href=\"{ORIGIN}/en/posts/slug/hot\""
        )));
        let rows = array(&c, HOT).await;
        assert_eq!(rows[0]["views"], n);
        assert_eq!(rows[0]["slug"], "hot");
        assert_eq!(c.data("/api/v1/users/1/stats").await["total_views"], n);
    }
    let mut prefs = db.preferences(1).await?;
    prefs.privacy.show_stats = false;
    db.save_preferences(1, &prefs).await?;
    assert_eq!(c.data("/api/v1/users/1/stats").await["total_views"], 0);
    assert!(db.withdraw("hot", "base", None).await?);
    assert_eq!(array(&c, HOT).await.as_array().unwrap().len(), 2);
    for path in [
        "/api/v1/posts/hot",
        "/api/blog/posts/slug/hot",
        "/posts/slug/hot",
    ] {
        c.get(path, S::NOT_FOUND).await;
    }
    assert!(!c.get("/posts/hot", S::OK).await.contains("/posts/slug/hot"));
    Ok(())
}

#[tokio::test]
async fn hot_ssr_uses_api_order_and_preserves_old_bookmarks_outside_the_top_18()
-> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await.visitor();
    for i in 1..=20 {
        db.publish(&format!("n-{i}"), &format!("Note {i}"), "Text")
            .await?;
    }
    db.publish("hot", "Old link", "Unranked").await?;
    for path in ["/posts/n-19", "/posts/n-20", "/posts/n-20"] {
        c.get(path, S::OK).await;
    }
    assert_eq!(array(&c, HOT).await.as_array().unwrap().len(), 10);
    let rows = c.data(&format!("{V1}?limit=18")).await;
    assert_eq!(rows, array(&c, &format!("{HOT}?limit=18")).await);
    assert_eq!(rows[0]["slug"], "n-20");
    assert_eq!(rows[1]["slug"], "n-19");
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let html = c.get(&format!("{prefix}/posts/hot"), S::OK).await;
        assert!(html.contains(&format!("href=\"{prefix}/posts/slug/hot\"")));
        let mut list = html.split_once("class=\"hot-list\"").unwrap().1;
        assert_eq!(list.matches("<li>").count(), 18);
        for item in rows.as_array().unwrap() {
            let url = format!("href=\"{prefix}/posts/{}\"", item["slug"].as_str().unwrap());
            list = list.split_once(&url).unwrap().1;
        }
    }
    Ok(())
}

#[tokio::test]
async fn periods_share_lifetime_points_but_trending_uses_decay_and_public_replies()
-> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    let old = "/api/ranking/posts";
    let new = "/api/v1/ranking/posts";
    let bare = |body: String| serde_json::from_str::<Value>(&body).unwrap();
    assert_eq!(
        bare(guest.get(old, S::OK).await),
        json!({"items":[],"period":"week"})
    );
    for base in [old, new] {
        let error = bare(
            guest
                .get(
                    &format!("{base}?period=year&limit=51"),
                    S::UNPROCESSABLE_ENTITY,
                )
                .await,
        );
        assert_eq!(error["errors"][0]["field"], "query.period");
        assert_eq!(error["errors"][1]["field"], "query.limit");
        guest
            .get(&format!("{base}?limit=0"), S::UNPROCESSABLE_ENTITY)
            .await;
    }
    db.publish("first", "First", "First body").await?;
    db.publish("second", "Second", "Second body").await?;
    owner
        .post("/api/v1/posts/second/like", &json!({}), S::OK)
        .await;
    let root = owner
        .post(
            "/api/posts/first/comments",
            &json!({"content":"Root comment"}),
            S::CREATED,
        )
        .await;
    let id = bare(root.body)["id"].as_i64().unwrap();
    assert_eq!(guest.data(V1).await[0]["slug"], "first");
    assert_eq!(guest.data(new).await["items"][0]["slug"], "second");
    guest
        .post(
            "/api/posts/first/comments",
            &json!({"content":"Public reply","parent_id":id,"author_name":"Guest"}),
            S::CREATED,
        )
        .await;
    guest.get("/posts/first", S::OK).await;
    for period in ["day", "week", "month", "all"] {
        let q = format!("?period={period}&limit=1");
        let body = bare(guest.get(&format!("{old}{q}"), S::OK).await);
        assert_eq!(body, guest.data(&format!("{new}{q}")).await);
        assert_eq!(body["period"], period);
        assert_eq!(body["items"].as_array().unwrap().len(), 1);
        let item = &body["items"][0];
        assert_eq!(item["title"], json!({"zh":"First"}));
        assert_eq!(item["score"], 7);
        assert_eq!(item["views"], 1);
        assert_eq!(item["comments_count"], 2);
        assert_eq!(item["reading_time"], 1);
        assert_eq!(item.get("recent_views"), Some(&Value::Null));
        assert!(item["published_at"].as_str().unwrap().ends_with('Z'));
        for prefix in ["", "/en", "/ja", "/zh_Hant"] {
            let page = guest
                .get(&format!("{prefix}/posts/hot?rank={period}"), S::OK)
                .await;
            assert!(page.contains(&format!(
                "href=\"{prefix}/posts/hot?rank={period}\" aria-current=\"page\""
            )));
            let list = page.split_once("class=\"hot-list\"").unwrap().1;
            assert!(list.find("/posts/first").unwrap() < list.find("/posts/second").unwrap());
            assert!(list.contains(" · 7 "));
        }
    }
    owner
        .post(
            &format!("/api/admin/comments/{id}/reject"),
            &json!({}),
            S::OK,
        )
        .await;
    let ranked = guest.data(new).await;
    assert_eq!(ranked["items"][0]["score"], 5);
    assert_eq!(ranked["items"][1]["score"], 1);
    assert_eq!(ranked["items"][1]["comments_count"], 0);
    assert_eq!(guest.data(V1).await[0]["slug"], "second");
    db.withdraw("second", "base", None).await?;
    assert_eq!(guest.data(new).await["items"].as_array().unwrap().len(), 1);
    Ok(())
}
