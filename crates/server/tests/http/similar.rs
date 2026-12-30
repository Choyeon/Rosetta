use super::*;
use StatusCode as S;
use rosetta_database::DraftInput;

const OLD: &str = "/api/blog/posts";

async fn api(c: &Client, path: &str, status: S) -> Value {
    let r = c.request(Method::GET, path, None, None, status).await;
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
    serde_json::from_str(&r.body).unwrap()
}

async fn check(c: &Client, slug: &str, want: &[&str]) {
    let path = format!("/{slug}/similar?limit=6");
    let result = api(c, &format!("{POSTS}{path}"), S::OK).await;
    assert_eq!(result["success"], true);
    let items = result["data"].as_array().unwrap();
    assert_eq!(
        items
            .iter()
            .map(|v| v["slug"].as_str().unwrap())
            .collect::<Vec<_>>(),
        want
    );
    let legacy = api(c, &format!("{OLD}{path}"), S::OK).await;
    let mut expected = items.clone();
    for v in &mut expected {
        assert_eq!(v.as_object().unwrap().len(), 4);
        assert!(
            ["title", "slug", "published_at", "excerpt"]
                .iter()
                .all(|k| v[k].is_string())
        );
        v["id"] = v["slug"].clone();
    }
    assert_eq!(legacy, Value::Array(expected));
    let html = c.get(&format!("/en/posts/{slug}"), S::OK).await;
    let section = html.split_once("class=\"related-posts\"");
    assert_eq!(section.is_some(), !want.is_empty());
    if let Some((_, suffix)) = section {
        let links = suffix.split_once("</section>").unwrap().0;
        let actual = links
            .split("href=\"/en/posts/")
            .skip(1)
            .map(|p| p.split_once('"').unwrap().0)
            .collect::<Vec<_>>();
        assert_eq!(actual, want);
    }
}

async fn hidden(c: &Client, slug: &str) {
    let path = format!("/{slug}/similar");
    assert_eq!(
        api(c, &format!("{POSTS}{path}"), S::NOT_FOUND).await["error_code"],
        "NOT_FOUND"
    );
    assert_eq!(api(c, &format!("{OLD}{path}"), S::OK).await, json!([]));
}

#[tokio::test]
async fn similar_warm_pages_follow_candidate_reads_and_likes_across_routers() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("heat.db").display());
    let db = Database::connect(&url).await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = Client {
        app: rosetta::app(Database::connect(&url).await?, ORIGIN).await?,
        cookie: None,
    };
    for slug in ["anchor", "left", "right", "latest"] {
        let draft = DraftInput {
            slug,
            title: "Equal",
            body: "Text",
            category: None,
            tags: &[],
            base_version: None,
        };
        let version = db.save_draft(draft.clone(), None).await?.unwrap();
        assert!(
            db.publish_draft_at(draft, version, Some("2025-01-01T00:00:00.000000000Z"))
                .await?
        );
    }
    check(&guest, "anchor", &["latest", "right", "left"]).await;
    guest
        .request(Method::HEAD, "/posts/left", None, None, S::OK)
        .await;
    guest.get("/api/v1/posts/left", S::OK).await;
    owner
        .post("/api/v1/posts/left/view", &json!({}), S::OK)
        .await;
    check(&guest, "anchor", &["latest", "right", "left"]).await;

    owner
        .post("/api/blog/posts/2/like", &json!({}), S::OK)
        .await;
    check(&guest, "anchor", &["left", "latest", "right"]).await;
    // One view narrowly beats one like. Only the article actually read gains it.
    owner.get("/ja/posts/right", S::OK).await;
    check(&guest, "anchor", &["right", "left", "latest"]).await;
    owner
        .post("/api/v1/posts/left/like", &json!({}), S::OK)
        .await;
    check(&guest, "anchor", &["right", "latest", "left"]).await;
    guest.get("/zh_Hant/posts/left", S::OK).await;
    check(&guest, "anchor", &["right", "left", "latest"]).await;
    guest.get("/zh_Hant/posts/left", S::OK).await;
    check(&guest, "anchor", &["left", "right", "latest"]).await;
    assert_eq!(
        api(&guest, "/api/blog/posts/1/similar", S::OK).await[0]["slug"],
        "left"
    );
    check(&guest, "left", &["anchor", "right", "latest"]).await;
    Ok(())
}

#[tokio::test]
async fn similar_warm_results_do_not_mask_a_missing_like_table() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("offline.db").display());
    let db = Database::connect(&url).await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    for slug in ["anchor", "other"] {
        assert!(db.publish(slug, slug, "Text").await?);
    }
    check(&guest, "anchor", &["other"]).await;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("ALTER TABLE post_likes RENAME TO offline_likes")
        .execute(&pool)
        .await?;
    for route in [POSTS, OLD] {
        let path = format!("{route}/anchor/similar?limit=6&lang=en");
        let error = api(&guest, &path, S::INTERNAL_SERVER_ERROR).await;
        assert_eq!(error["error_code"], "SERVER_ERROR");
        assert!(error.get("data").is_none());
        assert!(!error.to_string().contains("post_likes"));
    }
    // The article's own like total also requires this table.
    let html = guest
        .get("/en/posts/anchor", S::INTERNAL_SERVER_ERROR)
        .await;
    assert!(html.contains("noindex") && !html.contains("related-posts"));
    sqlx::query("ALTER TABLE offline_likes RENAME TO post_likes")
        .execute(&pool)
        .await?;
    pool.close().await;
    check(&guest, "anchor", &["other"]).await;
    Ok(())
}

#[tokio::test]
async fn similar_legacy_detail_ids_resolve_slugs_before_unreserved_row_numbers()
-> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await;
    // Allocate management numbers before the first published row.
    let draft = DraftInput {
        slug: "private",
        title: "Hidden",
        body: "Hidden",
        category: None,
        tags: &[],
        base_version: None,
    };
    db.save_draft(draft.clone(), None).await?.unwrap();
    assert!(db.publish("first", "First", "one").await?);
    assert!(db.publish("other", "Other", "two").await?);
    let id = api(&c, "/api/blog/posts/first", S::OK).await["id"].clone();
    assert_eq!(id, "first");
    check(&c, "first", &["other"]).await;
    let path = "/api/blog/posts/1/similar";
    assert_eq!(api(&c, path, S::OK).await[0]["id"], "other");
    c.get("/api/v1/posts/1/similar", S::NOT_FOUND).await;
    let id = db
        .management_posts(rosetta_database::batch::Filter::Live, 20, 0)
        .await?
        .into_iter()
        .find(|r| r.slug == "other")
        .unwrap()
        .id;
    assert!(id > 2);
    hidden(&c, &id.to_string()).await;
    let d = DraftInput { slug: "1", ..draft };
    let version = db.save_draft(d.clone(), None).await?.unwrap();
    hidden(&c, "1").await;
    assert!(db.publish_draft_at(d, version, None).await?);
    let numeric = api(&c, path, S::OK).await;
    assert_eq!(numeric.as_array().unwrap().len(), 2);
    assert!(
        numeric
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["id"] == "first")
    );
    assert!(db.withdraw("1", "base", None).await?);
    hidden(&c, "1").await;
    hidden(&c, "99999999999999999999999999999").await;
    hidden(&c, "private").await;
    Ok(())
}

#[tokio::test]
async fn similar_localized_links_limits_and_error_contracts() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let c = owner.visitor();
    assert!(db.publish("anchor", "自然", "日月星辰").await?);
    check(&c, "anchor", &[]).await;
    let title = "<em>自然</em> & 雪";
    let text = format!("日月星辰 {} never-send-full-body", "月".repeat(180));
    assert!(db.publish("best", title, &text).await?);
    for i in 1..=22 {
        assert!(db.publish(&format!("new-{i}"), "Other", "topic").await?);
    }
    for route in [OLD, POSTS] {
        for (suffix, n) in [("", 5), ("?limit=1", 1), ("?limit=20", 20)] {
            let path = format!("{route}/anchor/similar{suffix}");
            let json = api(&c, &path, S::OK).await;
            let data = json.get("data").unwrap_or(&json).as_array().unwrap();
            assert_eq!(data.len(), n);
            assert!(
                data.iter()
                    .all(|x| x["slug"] != "anchor"
                        && !x.to_string().contains("never-send-full-body"))
            );
            if n > 1 {
                assert_eq!(data[0]["title"], title);
                assert_eq!(data[0]["excerpt"].as_str().unwrap().chars().count(), 160);
            } else {
                // limit=1 uses six newest candidates, outside the old match.
                assert_eq!(data[0]["slug"], "new-22");
            }
            assert_eq!(api(&owner, &path, S::OK).await, json);
        }
    }
    for (prefix, lang, label, word) in [
        ("", "zh", "相关文章", "推荐篇数"),
        ("/en", "en", "Related posts", "integer"),
        ("/ja", "ja", "関連記事", "整数で"),
        ("/zh_Hant", "zh_Hant", "相關文章", "推薦篇數"),
    ] {
        for v in [
            "",
            "0",
            "21",
            "-1",
            "1.5",
            "999999999999",
            "one",
            "1&limit=2",
        ] {
            for route in [POSTS, OLD] {
                let path = format!("{route}/anchor/similar?lang={lang}&limit={v}");
                let error = api(&c, &path, S::UNPROCESSABLE_ENTITY).await;
                assert_eq!(error["error_code"], "VALIDATION_FAILED");
                assert!(error["message"].as_str().unwrap().contains(word));
            }
        }
        let html = c.get(&format!("{prefix}/posts/anchor"), S::OK).await;
        let section = html.split_once("class=\"related-posts\"").unwrap().1;
        assert!(section.contains(label) && section.contains("&lt;em&gt;自然&lt;/em&gt; &amp; 雪"));
        assert!(!html.contains("<em>自然") && !html.contains("never-send-full-body"));
        assert!(!html.contains("<script"));
        let path = format!("/api/v1/posts/anchor/similar?lang={lang}&limit=6");
        let cards = c.data(&path).await;
        let links = section
            .split_once("</section>")
            .unwrap()
            .0
            .split("href=\"")
            .skip(1)
            .map(|s| s.split_once('"').unwrap().0)
            .collect::<Vec<_>>();
        assert_eq!(links.len(), 6);
        for (i, link) in links.iter().enumerate() {
            assert_eq!(
                *link,
                format!("{prefix}/posts/{}", cards[i]["slug"].as_str().unwrap())
            );
            c.get(link, S::OK).await;
        }
    }
    Ok(())
}

#[tokio::test]
async fn similar_hot_html_tracks_independent_ranking_and_visibility_changes() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("rank.db").display());
    let db = Database::connect(&url).await?;
    let owner = Client::install_on(db.clone()).await;
    let c = Client {
        app: rosetta::app(Database::connect(&url).await?, ORIGIN).await?,
        cookie: None,
    };
    for (route, slug) in [(TAGS, "rust"), (CATEGORIES, "rust")] {
        owner
            .post(route, &json!({"slug":slug,"name":"Rust"}), S::CREATED)
            .await;
    }
    let tags = ["rust".to_string()];
    for (slug, title, body, cat, tag) in [
        (
            "anchor",
            "Island",
            "lighthouse",
            Some("rust"),
            Some(&tags[..]),
        ),
        ("tag", "Guide", "landing", None, Some(&tags[..])),
        ("category", "Harbour", "boats", Some("rust"), None),
        ("other", "New", "other", None, None),
    ] {
        assert!(db.publish_with_terms(slug, title, body, cat, tag).await?);
    }
    for _ in 0..2 {
        check(&c, "anchor", &["tag", "category", "other"]).await;
    }
    // A body-only change beyond the excerpt still changes text relevance.
    let prefix = ".".repeat(161);
    assert!(
        db.update("other", "New", &format!("{prefix} island lighthouse"))
            .await?
    );
    check(&c, "anchor", &["other", "tag", "category"]).await;
    assert!(
        db.update("other", "New", &format!("{prefix} unrelated"))
            .await?
    );
    check(&c, "anchor", &["tag", "category", "other"]).await;
    assert!(
        db.update_with_terms("other", "New", "other", Some("rust"), Some(&tags))
            .await?
    );
    check(&c, "anchor", &["other", "tag", "category"]).await;
    assert!(db.delete_term(rosetta_database::Kind::Tag, "rust").await?);
    check(&c, "anchor", &["other", "category", "tag"]).await;
    assert!(db.withdraw("other", "base", None).await?);
    hidden(&c, "other").await;
    check(&c, "anchor", &["category", "tag"]).await;
    db.trash_post("other", db.draft_version("other").await?)
        .await?
        .unwrap();
    assert!(db.publish("other", "Fresh", "body").await?);
    check(&c, "anchor", &["category", "other", "tag"]).await;
    let d = DraftInput {
        slug: "future",
        title: "Island",
        body: "lighthouse",
        category: Some("rust"),
        tags: &[],
        base_version: None,
    };
    let version = db.save_draft(d.clone(), None).await?.unwrap();
    assert!(
        db.publish_draft_at(d, version, Some("2096-01-01T00:00:00.000000000Z"))
            .await?
    );
    hidden(&c, "future").await;
    check(&c, "anchor", &["category", "other", "tag"]).await;
    assert!(db.delete("anchor").await?);
    hidden(&c, "anchor").await;
    assert!(db.publish("anchor", "Fresh", "body").await?);
    check(&c, "anchor", &["other", "category", "tag"]).await;
    Ok(())
}

#[tokio::test]
async fn warm_results_and_recommendations_follow_public_comment_moderation() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    for slug in ["anchor", "left", "right"] {
        let draft = DraftInput {
            slug,
            title: "Same",
            body: "Equal",
            category: None,
            tags: &[],
            base_version: None,
        };
        let version = db.save_draft(draft.clone(), None).await?.unwrap();
        db.publish_draft_at(draft, version, Some("2025-01-01T00:00:00.000000000Z"))
            .await?;
    }
    check(&guest, "anchor", &["right", "left"]).await;
    // Reading the anchor changes its views. Compare only the two candidates.
    let reply = owner
        .post(
            "/api/posts/left/comments",
            &json!({"content":"Public comment"}),
            S::CREATED,
        )
        .await;
    let id = serde_json::from_str::<Value>(&reply.body)?["id"]
        .as_i64()
        .unwrap();
    for (action, expected) in [
        ("approve", ["left", "right"]),
        ("reject", ["right", "left"]),
        ("approve", ["left", "right"]),
    ] {
        owner
            .post(
                &format!("/api/admin/comments/{id}/{action}"),
                &json!({}),
                S::OK,
            )
            .await;
        check(&guest, "anchor", &expected).await;
        let ranked = owner.data("/api/v1/recommended-posts").await;
        let cards = ranked["items"].as_array().unwrap();
        let left = cards.iter().find(|p| p["slug"] == "left").unwrap();
        assert_eq!(left["comments_count"], i64::from(action == "approve"));
        if action == "approve" {
            let mut candidates = cards.iter().filter(|p| p["slug"] != "anchor");
            assert_eq!(candidates.next().unwrap()["slug"], "left");
        }
        assert_eq!(
            api(&owner, "/api/blog/posts/recommended", S::OK).await["items"],
            ranked["items"]
        );
    }
    Ok(())
}
