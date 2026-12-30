use super::*;
use StatusCode as S;
use rosetta_database::DraftInput;

const ROUTES: [&str; 2] = [POSTS, "/api/blog/posts"];

async fn pair(c: &Client, slug: &str, previous: Value, next: Value) {
    let expected = json!({"success":true,"data":{"previous":previous,"next":next}});
    for route in ROUTES {
        let path = format!("{route}/{slug}/adjacent");
        let r = c.request(Method::GET, &path, None, None, S::OK).await;
        assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
        assert_eq!(
            serde_json::from_str::<Value>(&r.body).unwrap(),
            expected,
            "{path}"
        );
    }
}

async fn hidden(c: &Client, slug: &str) {
    for route in ROUTES {
        let path = format!("{route}/{slug}/adjacent?lang=en");
        let r = c
            .request(Method::GET, &path, None, None, S::NOT_FOUND)
            .await;
        assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
        assert_eq!(
            serde_json::from_str::<Value>(&r.body).unwrap(),
            json!({"success":false,"error_code":"NOT_FOUND","message":"Content not found."})
        );
    }
    let html = c.get(&format!("/posts/{slug}"), S::NOT_FOUND).await;
    assert!(html.contains("noindex") && !html.contains("post-navigation"));
}

async fn post(c: &Client, slug: &str, title: &str) {
    c.post(
        POSTS,
        &json!({"slug":slug,"title":title,"body":"Only in its own article"}),
        S::CREATED,
    )
    .await;
}

#[tokio::test]
async fn adjacent_links_are_localized_escaped_and_absent_at_the_ends() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    let first = json!({"slug":"early","title":"<em>First</em> & A"});
    let mid = json!({"slug":"middle","title":"Between"});
    let last = json!({"slug":"late","title":"Final"});
    post(&owner, "early", first["title"].as_str().unwrap()).await;
    pair(&guest, "early", Value::Null, Value::Null).await;
    assert!(
        !guest
            .get("/posts/early", S::OK)
            .await
            .contains("post-navigation")
    );
    post(&owner, "middle", "Between").await;
    post(&owner, "late", "Final").await;
    pair(&guest, "early", Value::Null, mid.clone()).await;
    pair(&guest, "middle", first, last).await;
    pair(&owner, "late", mid, Value::Null).await;
    for (prefix, lang, nav, prev, next, message) in [
        (
            "",
            "zh",
            "文章翻页导航",
            "上一篇",
            "下一篇",
            "找不到这项内容。",
        ),
        (
            "/en",
            "en",
            "Post navigation",
            "Previous",
            "Next",
            "Content not found.",
        ),
        (
            "/ja",
            "ja",
            "記事ナビゲーション",
            "前の記事",
            "次の記事",
            "コンテンツが見つかりません。",
        ),
        (
            "/zh_Hant",
            "zh_Hant",
            "文章翻頁導航",
            "上一篇",
            "下一篇",
            "找不到這項內容。",
        ),
    ] {
        let path = format!("{prefix}/posts/middle");
        let r = guest.request(Method::GET, &path, None, None, S::OK).await;
        assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
        let html = r.body;
        assert!(html.contains(&format!(r#"aria-label="{nav}""#)));
        assert!(html.contains(prev) && html.contains(next));
        assert!(html.contains(&format!(r#"rel="prev" href="{prefix}/posts/early""#)));
        assert!(html.contains(&format!(r#"rel="next" href="{prefix}/posts/late""#)));
        assert!(html.contains("&lt;em&gt;First&lt;/em&gt; &amp; A"));
        assert!(!html.contains("<em>First") && !html.contains("<script"));
        assert_eq!(html, guest.get(&path, S::OK).await);
        assert!(
            !guest
                .get(&format!("{prefix}/posts/early"), S::OK)
                .await
                .contains(r#"rel="prev""#)
        );
        assert!(
            !guest
                .get(&format!("{prefix}/posts/late"), S::OK)
                .await
                .contains(r#"rel="next""#)
        );
        for route in ROUTES {
            let path = format!("{route}/missing/adjacent?lang={lang}");
            let result: Value =
                serde_json::from_str(&guest.get(&path, S::NOT_FOUND).await).unwrap();
            assert_eq!(result["message"], message);
        }
    }
}

#[tokio::test]
async fn adjacent_numeric_slug_precedes_legacy_row_lookup_even_when_hidden() {
    let c = Client::installed_owner().await;
    post(&c, "first", "One").await;
    post(&c, "second", "Two").await;
    let path = "/api/blog/posts/1/adjacent";
    assert_eq!(c.data(path).await["next"]["slug"], "second");
    c.get("/api/v1/posts/1/adjacent", S::NOT_FOUND).await;
    let d = json!({"slug":"1","title":"Unpublished","body":"Text"});
    c.post("/api/v1/drafts", &d, S::CREATED).await;
    hidden(&c, "1").await;
    let version = c.data("/api/v1/drafts/1").await["version"].clone();
    c.post(
        "/api/v1/drafts/1/publish",
        &json!({"version":version}),
        S::OK,
    )
    .await;
    pair(&c, "1", json!({"slug":"second","title":"Two"}), Value::Null).await;
    let edit = c.data("/api/v1/posts/1/edit").await;
    c.post(
        "/api/v1/posts/1/withdraw",
        &json!({"version":edit["version"],"draft_version":null}),
        S::OK,
    )
    .await;
    hidden(&c, "1").await;
    hidden(&c, "9999999999999999999999999999").await;
    hidden(&c, "invalid--slug").await;
}

#[tokio::test]
async fn adjacent_and_warm_html_see_independent_writes_without_invalidation_events()
-> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("links.db").display()
    );
    let db = Database::connect(&url).await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = Client {
        app: rosetta::app(Database::connect(&url).await?, ORIGIN).await?,
        cookie: None,
    };
    let path = "/en/posts/center";
    post(&owner, "center", "Center").await;
    let single = guest.get(path, S::OK).await;
    assert!(!single.contains("post-navigation"));
    // A wall clock eight hours ahead of UTC would wrongly admit this row.
    let in_two_hours = (time::OffsetDateTime::now_utc() + time::Duration::hours(2))
        .format(&time::format_description::well_known::Rfc3339)?;
    for (slug, at) in [
        ("embargo", in_two_hours.as_str()),
        ("pending", "2099-01-02T00:00:00.000000000Z"),
    ] {
        let d = DraftInput {
            slug,
            title: "Do not show",
            body: "Text",
            category: None,
            tags: &[],
            base_version: None,
        };
        let v = db.save_draft(d.clone(), None).await?.unwrap();
        if slug == "embargo" {
            assert!(db.publish_draft_at(d, v, Some(at)).await?);
        } else {
            db.schedule_draft(slug, v, Some(at)).await?.unwrap();
        }
        hidden(&guest, slug).await;
        hidden(&owner, slug).await;
    }
    assert_eq!(guest.get(path, S::OK).await, single);
    pair(&guest, "center", Value::Null, Value::Null).await;
    post(&owner, "neighbor", "First neighbor").await;
    assert!(guest.get(path, S::OK).await.contains("First neighbor"));
    assert!(db.update("neighbor", "Changed title", "New text").await?);
    let page = guest.get(path, S::OK).await;
    assert!(page.contains("Changed title") && !page.contains("First neighbor"));
    assert!(db.withdraw("neighbor", "base", None).await?);
    hidden(&guest, "neighbor").await;
    assert_eq!(guest.get(path, S::OK).await, single);
    pair(&guest, "center", Value::Null, Value::Null).await;
    db.trash_post("neighbor", db.draft_version("neighbor").await?)
        .await?
        .unwrap();
    post(&owner, "neighbor", "Replacement").await;
    pair(
        &guest,
        "center",
        Value::Null,
        json!({"slug":"neighbor","title":"Replacement"}),
    )
    .await;
    let page = guest.get(path, S::OK).await;
    assert!(page.contains("Replacement") && !page.contains("Changed title"));
    assert!(db.delete("center").await?);
    hidden(&guest, "center").await;
    post(&owner, "center", "New center").await;
    let page = guest.get(path, S::OK).await;
    assert!(
        page.contains("New center") && page.contains(r#"rel="prev" href="/en/posts/neighbor""#)
    );
    assert!(!page.contains(r#"rel="next""#));
    Ok(())
}
