use super::*;
use StatusCode as S;
use rosetta_database::{DraftInput, Kind, Term};

#[tokio::test]
async fn hot_anonymous_pages_observe_independent_commits() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("live.db").display());
    let db = Database::connect(&url).await?;
    let guest = Client::install_on(db.clone()).await.visitor();
    let other = Database::connect(&url).await?;
    other.publish("visible", "Visible", "Text").await?;
    for _ in 0..2 {
        assert!(guest.get("/", S::OK).await.contains("/posts/visible"));
        assert!(guest.get("/posts", S::OK).await.contains("/posts/visible"));
        assert_eq!(
            guest.data("/api/v1/posts").await["items"][0]["slug"],
            "visible"
        );
    }
    assert!(other.withdraw("visible", "base", None).await?);
    assert!(!guest.get("/", S::OK).await.contains("/posts/visible"));
    assert!(!guest.get("/posts", S::OK).await.contains("/posts/visible"));
    assert_eq!(guest.data("/api/v1/posts").await["items"], json!([]));
    assert_eq!(guest.data("/api/v1/site-stats").await["total_posts"], 0);
    Ok(())
}

const OLD: &str = "/api/blog/posts/recommended";
const V1: &str = "/api/v1/recommended-posts";
const ALIAS: &str = "/api/blog/posts/slug/recommended";

#[tokio::test]
async fn anonymous_pages_follow_publication_time_without_another_write() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("due.db").display());
    let db = Database::connect(&url).await?;
    let guest = Client::install_on(db.clone()).await.visitor();
    db.publish("soon", "Soon", "Text").await?;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("UPDATE posts SET published_at = datetime('now', '+2 seconds')")
        .execute(&pool)
        .await?;
    assert!(!guest.get("/", S::OK).await.contains("/posts/soon"));
    assert!(!guest.get("/posts", S::OK).await.contains("/posts/soon"));
    assert_eq!(guest.data(POSTS).await["items"], json!([]));
    assert_eq!(guest.data("/api/v1/site-stats").await["total_posts"], 0);
    // Warm both paths as close as possible to the boundary, within their TTL.
    loop {
        if sqlx::query_scalar::<_, bool>("SELECT published_at <= datetime('now') FROM posts")
            .fetch_one(&pool)
            .await?
        {
            break;
        }
        guest.get("/", S::OK).await;
        guest.data(POSTS).await;
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    }
    assert!(guest.get("/", S::OK).await.contains("/posts/soon"));
    assert!(guest.get("/posts", S::OK).await.contains("/posts/soon"));
    assert_eq!(guest.data(POSTS).await["items"][0]["slug"], "soon");
    assert_eq!(guest.data("/api/v1/site-stats").await["total_posts"], 1);
    Ok(())
}

#[tokio::test]
async fn live_fallback_ignores_cached_content_and_recovers_from_failed_counter()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("fallback.db").display());
    let db = Database::connect(&url).await?;
    let guest = Client::install_on(db.clone()).await.visitor();
    db.publish("live", "Original", "Text").await?;
    assert!(guest.get("/", S::OK).await.contains("Original"));
    assert_eq!(guest.data(POSTS).await["items"][0]["title"], "Original");
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query(
        "CREATE TRIGGER reject_views BEFORE UPDATE OF views ON posts
                 BEGIN SELECT RAISE(ABORT,'offline'); END",
    )
    .execute(&pool)
    .await?;
    sqlx::query("UPDATE posts SET title='Changed'")
        .execute(&pool)
        .await?;
    assert!(guest.get("/", S::OK).await.contains("Changed"));
    assert_eq!(guest.data(POSTS).await["items"][0]["title"], "Changed");
    assert!(guest.get("/posts/live", S::OK).await.contains("Text"));
    assert_eq!(db.author_post_totals(1).await?, (1, 0));
    sqlx::query("DROP TRIGGER reject_views")
        .execute(&pool)
        .await?;
    guest.get("/posts/live", S::OK).await;
    assert_eq!(db.author_post_totals(1).await?, (1, 1));
    assert!(guest.get("/", S::OK).await.contains("Changed"));
    Ok(())
}

#[tokio::test]
async fn overlapping_html_reads_are_committed_before_reply() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("counts.db").display());
    let db = Database::connect(&url).await?;
    let guest = Client::install_on(db.clone()).await.visitor();
    for slug in ["first", "second"] {
        db.publish(slug, slug, "Text").await?;
    }
    let pool = sqlx::SqlitePool::connect(&url).await?;
    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..96 {
        let client = guest.visitor();
        tasks.spawn(async move {
            let path = if i % 3 == 0 {
                "/posts/first"
            } else {
                "/posts/second"
            };
            client.get(path, S::OK).await;
        });
    }
    let mut completed = 0;
    while let Some(task) = tasks.join_next().await {
        task?;
        completed += 1;
        let total: i64 = sqlx::query_scalar("SELECT SUM(views) FROM posts")
            .fetch_one(&pool)
            .await?;
        assert!(total >= completed);
    }
    let views: Vec<i64> = sqlx::query_scalar("SELECT views FROM posts ORDER BY slug")
        .fetch_all(&pool)
        .await?;
    assert_eq!(views, [32, 64]);
    Ok(())
}

async fn read(c: &Client, path: &str, status: S) -> Value {
    let reply = c.request(Method::GET, path, None, None, status).await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    serde_json::from_str(&reply.body).unwrap()
}

#[tokio::test]
async fn reader_ranking_is_private_and_shared_by_both_apis_and_home() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("personal.db").display());
    let db = Database::connect(&url).await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = users::add(&owner, "reader", "subscriber").await;
    let guest = owner.visitor();
    for slug in ["red", "blue"] {
        db.create_term(
            Kind::Tag,
            &Term {
                slug: slug.into(),
                name: slug.into(),
                ..Term::default()
            },
        )
        .await?;
    }
    for n in 1..=28 {
        let slug = format!("item-{n}");
        let tags = match n {
            5 | 6 | 27 => vec!["red".into()],
            7 | 8 | 28 => vec!["blue".into()],
            _ => vec![],
        };
        let input = DraftInput {
            slug: &slug,
            title: &slug,
            body: "Text",
            category: None,
            tags: &tags,
            base_version: None,
        };
        let v = db.save_draft(input.clone(), None).await?.unwrap();
        db.publish_draft_at(input, v, Some("2024-03-01T00:00:00.000000000Z"))
            .await?;
    }
    let anonymous = read(&guest, OLD, S::OK).await;
    let public_home = guest.get("/", S::OK).await;
    let plain = owner.data(V1).await;
    assert_eq!(plain["items"][0]["id"], 1);
    owner
        .post("/api/blog/posts/27/view", &json!({}), S::OK)
        .await;
    reader
        .post("/api/v1/posts/item-28/view", &json!({}), S::OK)
        .await;
    for (client, expected, other) in [(&owner, [5, 6, 27], 2), (&reader, [7, 8, 28], 1)] {
        let page = read(client, &format!("{OLD}?page_size=3&user_id={other}"), S::OK).await;
        assert_eq!(page, client.data(&format!("{V1}?page_size=3")).await);
        assert_eq!(page["total"], 28);
        assert_eq!(page["total_pages"], 10);
        for (i, id) in expected.into_iter().enumerate() {
            let card = &page["items"][i];
            assert_eq!(card["id"], id);
            for key in [
                "user_id",
                "viewed_at",
                "score",
                "matched",
                "preferences",
                "history",
            ] {
                assert!(card.get(key).is_none());
            }
        }
        assert_eq!(
            client.data(&format!("{V1}?page=2&page_size=3")).await["items"][0]["id"],
            1
        );
        for prefix in ["", "/en", "/ja", "/zh_Hant"] {
            let path = if prefix.is_empty() { "/" } else { prefix };
            let reply = client.request(Method::GET, path, None, None, S::OK).await;
            assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
            let (main, section) = reply
                .body
                .split_once("aria-labelledby=\"home-recommended-title\"")
                .unwrap();
            assert_eq!(main.matches("<article").count(), 20);
            let mut tail = section.split_once("</section>").unwrap().0;
            assert_eq!(tail.matches("<h3").count(), 4);
            for id in [expected[0], expected[1], 1, 2] {
                tail = tail
                    .split_once(&format!("href=\"{prefix}/posts/item-{id}\""))
                    .unwrap()
                    .1;
            }
        }
    }
    assert_eq!(
        read(&guest, &format!("{OLD}?user_id=1"), S::OK).await,
        anonymous
    );
    assert_eq!(guest.get("/", S::OK).await, public_home);
    reader.delete("/api/v1/users/me/history").await;
    assert_eq!(reader.data(V1).await, plain);
    assert_eq!(owner.data(V1).await["items"][0]["id"], 5);
    owner.post("/api/v1/auth/logout", &json!({}), S::OK).await;
    assert_eq!(owner.data(V1).await, anonymous);
    assert_eq!(db.author_post_totals(1).await?, (28, 0));
    Ok(())
}

#[tokio::test]
async fn unavailable_history_only_breaks_authenticated_discovery() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("history.db").display());
    let db = Database::connect(&url).await?;
    let owner = Client::install_on(db.clone()).await;
    db.publish("public", "Title", "Body").await?;
    let guest = owner.visitor();
    let connection = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("ALTER TABLE reading_history RENAME TO offline_history")
        .execute(&connection)
        .await?;
    for (path, code) in [(OLD, "INTERNAL_SERVER_ERROR"), (V1, "SERVER_ERROR")] {
        let error = read(&owner, path, S::INTERNAL_SERVER_ERROR).await;
        assert_eq!(error["error_code"], code);
        assert!(!error.to_string().contains("reading_history"));
        read(&guest, path, S::OK).await;
    }
    for path in ["/", "/en", "/ja", "/zh_Hant"] {
        let html = owner.get(path, S::INTERNAL_SERVER_ERROR).await;
        assert!(html.contains("noindex"));
        assert!(!html.contains("reading_history"));
        guest.get(path, S::OK).await;
    }
    sqlx::query("ALTER TABLE offline_history RENAME TO reading_history")
        .execute(&connection)
        .await?;
    assert_eq!(owner.data(V1).await["total"], 1);
    Ok(())
}

#[tokio::test]
async fn empty_paging_and_both_validation_errors_in_each_language() {
    let c = Client::installed_owner().await.visitor();
    let empty = json!({"total":0, "total_pages":1, "page":1, "page_size":12, "items":[]});
    assert_eq!(read(&c, OLD, S::OK).await, empty);
    assert_eq!(c.data(V1).await, empty);
    c.get(ALIAS, S::NOT_FOUND).await;
    let valid = format!("{OLD}?page=0&page=2.0&page_size=0&page_size=1_0");
    let data = read(&c, &valid, S::OK).await;
    assert_eq!(data["page"], 2);
    assert_eq!(data["page_size"], 10);
    for (lang, message) in [
        ("zh", "请求参数验证失败"),
        ("en", "Request validation failed"),
        ("ja", "リクエストパラメータの検証に失敗しました"),
        ("zh_Hant", "請求參數驗證失敗"),
    ] {
        for (path, code) in [(OLD, "VALIDATION_ERROR"), (V1, "VALIDATION_FAILED")] {
            let url = format!("{path}?page=2&page=-1&page_size=101&lang={lang}");
            let bad = read(&c, &url, S::UNPROCESSABLE_ENTITY).await;
            assert_eq!(bad["error_code"], code);
            assert_eq!(bad["success"], false);
            if path == OLD {
                assert_eq!(bad["message"], message);
            }
            assert_eq!(bad["errors"][0]["field"], "query.page");
            assert_eq!(bad["errors"][0]["type"], "greater_than_equal");
            assert_eq!(bad["errors"][1]["field"], "query.page_size");
            assert_eq!(bad["errors"][1]["type"], "less_than_equal");
        }
    }
    for query in [
        "page=1.1",
        "page_size=",
        "page=9223372036854775808",
        "page=1&page=word",
    ] {
        let bad = read(&c, &format!("{OLD}?{query}"), S::UNPROCESSABLE_ENTITY).await;
        assert_eq!(bad["errors"][0]["type"], "int_parsing");
    }
}

#[tokio::test]
async fn recommended_article_keeps_its_html_write_and_detail_routes() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    owner
        .post(
            POSTS,
            &json!({"slug":"recommended","title":"Note","body":"Body"}),
            S::CREATED,
        )
        .await;
    let article = format!("{POSTS}/recommended");
    owner
        .put(&article, &json!({"title":"Edited","body":"Text"}), S::OK)
        .await;
    assert_eq!(guest.data(&article).await["title"], "Edited");
    assert_eq!(read(&guest, ALIAS, S::OK).await["content"], "Text");
    for child in ["similar", "adjacent"] {
        for parent in [OLD, article.as_str()] {
            guest.get(&format!("{parent}/{child}"), S::OK).await;
        }
    }
    assert_eq!(guest.data(V1).await["items"][0]["views"], 0);
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let path = format!("{prefix}/posts/recommended");
        let html = guest.get(&path, S::OK).await;
        assert!(html.contains(&format!("rel=\"canonical\" href=\"{ORIGIN}{path}\"")));
        let home = guest
            .get(if prefix.is_empty() { "/" } else { prefix }, S::OK)
            .await;
        assert!(home.contains(&format!("href=\"{path}\"")));
        assert!(!home.contains("home-recommended-title"));
    }
    let first = read(&guest, OLD, S::OK).await;
    assert_eq!(first["items"][0]["views"], 4);
    assert_eq!(first, owner.data(V1).await);
    owner.delete(&article).await;
    guest.get(ALIAS, S::NOT_FOUND).await;
    assert_eq!(read(&guest, OLD, S::OK).await["total"], 0);
}

#[tokio::test]
async fn localized_card_is_a_public_excerpt_with_live_term_names_only() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    let mut label = Term {
        slug: "field".into(),
        name: "田野".into(),
        name_en: "Field".into(),
        name_ja: "野原".into(),
        name_zh_hant: "田園".into(),
    };
    for kind in Kind::ALL {
        db.create_term(kind, &label).await?;
    }
    let excerpt = "山".repeat(160);
    db.publish_with_terms(
        "recommended",
        "Title",
        &format!("{excerpt}tail"),
        Some("field"),
        Some(&["field".into()]),
    )
    .await?;
    let version = owner.data("/api/v1/posts/recommended/edit").await["version"].clone();
    owner.post("/api/v1/drafts",&json!({"slug":"recommended","title":"working","body":"secret draft","base_version":version}),S::CREATED).await;
    for (lang, name) in [
        ("zh", "田野"),
        ("en", "Field"),
        ("ja", "野原"),
        ("zh_Hant", "田園"),
    ] {
        let result = read(&guest, &format!("{OLD}?lang={lang}"), S::OK).await;
        assert_eq!(result, owner.data(&format!("{V1}?lang={lang}")).await);
        let card = &result["items"][0];
        assert_eq!(card["id"], 1);
        assert_eq!(card["title"], "Title");
        assert_eq!(card["excerpt"], excerpt);
        assert_eq!(card["likes_count"], 0);
        assert_eq!(card["comments_count"], 0);
        assert_eq!(card["category"], json!({"slug":"field","name":name}));
        assert_eq!(card["tags"], json!([card["category"]]));
        for flag in [
            "has_audio",
            "has_video",
            "has_embed",
            "is_password_protected",
            "is_pinned",
        ] {
            assert_eq!(card[flag], false);
        }
        for missing in [
            "body",
            "content",
            "audio",
            "video",
            "video_url",
            "author",
            "generation",
            "liked",
        ] {
            assert!(card.get(missing).is_none());
        }
    }
    label.name_en = "Orchard".into();
    db.update_term(Kind::Category, &label).await?;
    let updated = guest.data(&format!("{V1}?lang=en")).await;
    assert_eq!(updated["items"][0]["category"]["name"], "Orchard");
    assert_eq!(updated["items"][0]["tags"][0]["name"], "Field");
    Ok(())
}

#[tokio::test]
async fn home_compares_only_first_eight_and_rechecks_visibility_on_every_request()
-> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await.visitor();
    for n in 1..=30 {
        let slug = format!("post-{n}");
        let input = DraftInput {
            slug: &slug,
            title: &slug,
            body: "text",
            category: None,
            tags: &[],
            base_version: None,
        };
        let v = db.save_draft(input.clone(), None).await?.unwrap();
        let when = if n == 30 {
            "2096-01-01T00:00:00.000000000Z"
        } else {
            "2025-01-01T00:00:00.000000000Z"
        };
        assert!(db.publish_draft_at(input, v, Some(when)).await?);
    }
    let page = read(&c, &format!("{OLD}?page_size=8"), S::OK).await;
    assert_eq!(page["total"], 29);
    assert_eq!(page["total_pages"], 4);
    let expected: Vec<_> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["id"].as_i64().unwrap() < 10)
        .take(4)
        .map(|p| p["slug"].as_str().unwrap())
        .collect();
    for (path, title) in [
        ("/", "推荐阅读"),
        ("/en", "Recommended Reading"),
        ("/ja", "おすすめの記事"),
        ("/zh_Hant", "推薦閱讀"),
    ] {
        let reply = c.request(Method::GET, path, None, None, S::OK).await;
        assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
        let html = reply.body;
        assert_eq!(html.matches("<article").count(), 20);
        assert!(!html.contains("post-30"));
        let section = html.split_once("aria-labelledby=\"home-recommended-title\"");
        assert_eq!(section.is_some(), expected.len() >= 2);
        if let Some((_, section)) = section {
            let section = section.split_once("</section>").unwrap().0;
            let prefix = path.trim_end_matches('/');
            assert!(section.contains(title));
            assert_eq!(section.matches("<h3").count(), expected.len());
            let mut tail = section;
            for slug in &expected {
                tail = tail
                    .split_once(&format!("href=\"{prefix}/posts/{slug}\""))
                    .unwrap()
                    .1;
            }
        }
    }
    let slug = page["items"][0]["slug"].as_str().unwrap();
    assert!(db.withdraw(slug, "base", None).await?);
    let current = read(&c, OLD, S::OK).await;
    assert_eq!(current["total"], 28);
    assert!(
        !current["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["slug"] == slug)
    );
    assert!(
        !c.get("/", S::OK)
            .await
            .contains(&format!("href=\"/posts/{slug}\""))
    );
    Ok(())
}
