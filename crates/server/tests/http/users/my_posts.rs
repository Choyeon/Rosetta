use super::history::call;
use super::*;
use rosetta_database::{DraftInput, Kind, Term};

const OLD: &str = "/api/blog/users/me/posts";
const NEW: &str = "/api/v1/users/me/posts";

#[tokio::test]
async fn my_posts_session_precedes_validation_and_authorship_precedes_pagination()
-> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "writer", "subscriber").await;
    db.publish("other", "Other", "Text").await?;
    let empty = json!({"items":[],"page":1,"page_size":20,"total":0,"total_pages":0});
    for path in [OLD, NEW] {
        let invalid = format!("{path}?page=0&page_size=101&lang=en");
        assert_eq!(
            call(&owner.visitor(), Method::GET, &invalid, S::UNAUTHORIZED).await["error_code"],
            "LOGIN_REQUIRED"
        );
        let error = call(&reader, Method::GET, &invalid, S::UNPROCESSABLE_ENTITY).await;
        assert_eq!(error["errors"][0]["field"], "query.page");
        assert_eq!(error["errors"][1]["field"], "query.page_size");
    }
    assert_eq!(call(&reader, Method::GET, OLD, S::OK).await, empty);
    assert_eq!(reader.data(NEW).await, empty);
    assert!(
        reader
            .get("/en/account/posts", S::OK)
            .await
            .contains("No posts or drafts")
    );
    db.create_term(
        Kind::Category,
        &Term {
            slug: "field".into(),
            name: "田".into(),
            name_en: "Fields".into(),
            ..Term::default()
        },
    )
    .await?;
    db.publish_as(2, "hot", "Released", "Hidden body", Some("field"), None)
        .await?;
    let draft = DraftInput {
        slug: "hot",
        title: "Private edits",
        body: "Hidden body",
        category: None,
        tags: &[],
        base_version: Some("base"),
    };
    db.save_draft_as(1, draft.clone(), None).await?;
    db.save_draft_as(
        2,
        DraftInput {
            slug: "work",
            title: "Draft title",
            base_version: None,
            category: Some("field"),
            ..draft
        },
        None,
    )
    .await?;
    let query = "?lang=en&author_id=1&page=0&page=1&page_size=100";
    let data = call(&reader, Method::GET, &format!("{OLD}{query}"), S::OK).await;
    assert_eq!(data, reader.data(&format!("{NEW}{query}")).await);
    assert_eq!(data["total"], 2);
    assert_eq!(owner.data(&format!("{NEW}?user_id=2")).await["total"], 1);
    for row in data["items"].as_array().unwrap() {
        assert_eq!(row["category"], json!({"name":"Fields","slug":"field"}));
        assert_eq!(row["has_draft"], true);
        assert_eq!(row["reading_time"], 1);
        assert_eq!(row["is_password_protected"], false);
        assert_eq!(row["views"], 0);
        assert!(row["created_at"].as_str().unwrap().ends_with('Z'));
        for key in [
            "body",
            "excerpt",
            "generation",
            "author_id",
            "version",
            "draft_version",
            "base_version",
            "revision",
            "draft_title",
        ] {
            assert!(row.get(key).is_none());
        }
        if row["slug"] == "work" {
            assert_eq!(row["status"], "draft");
            assert_eq!(row["id"], "draft:work");
            assert!(row["published_at"].is_null());
        } else {
            assert_eq!(row["title"], "Released");
            assert_eq!(row["status"], "published");
            assert_eq!(row["id"], 2);
            assert!(row["published_at"].as_str().unwrap().ends_with('Z'));
        }
    }
    let html = reader.get("/account/posts", S::OK).await;
    assert!(html.contains("/posts/slug/hot") && html.contains("Draft title"));
    assert!(!html.contains("/edit\"") && !html.contains("Private edits"));
    let end = reader
        .data(&format!("{NEW}?page=9223372036854775807"))
        .await;
    assert_eq!(end["total"], 2);
    assert_eq!(end["items"], json!([]));
    patch(&owner, 2, json!({"version":1,"is_banned":true}), S::OK).await;
    for path in [NEW, OLD] {
        call(&reader, Method::GET, path, S::UNAUTHORIZED).await;
    }
    Ok(())
}

#[tokio::test]
async fn my_posts_localized_pages_keep_private_titles_out_of_public_links() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await;
    db.publish("hot", "<em>Title</em>", "Hidden body").await?;
    db.publish("offline", "Offline title", "Hidden body")
        .await?;
    db.withdraw("offline", "base", None).await?;
    let draft = DraftInput {
        slug: "work",
        title: "<em>Draft</em>",
        body: "Hidden body",
        category: None,
        tags: &[],
        base_version: None,
    };
    db.save_draft(draft, None).await?;
    for (prefix, title) in [
        ("", "我的文章"),
        ("/en", "My posts"),
        ("/ja", "自分の記事"),
        ("/zh_Hant", "我的文章"),
    ] {
        let url = format!("{prefix}/account/posts");
        let guest = c
            .visitor()
            .request(Method::GET, &url, None, None, S::SEE_OTHER)
            .await;
        assert_eq!(guest.headers[header::LOCATION], format!("{prefix}/login"));
        assert!(
            c.get(&format!("{prefix}/account"), S::OK)
                .await
                .contains(&url)
        );
        let page = c.request(Method::GET, &url, None, None, S::OK).await;
        assert_eq!(page.headers[header::CACHE_CONTROL], "no-store, private");
        let body = page.body;
        assert!(body.contains(title) && body.contains("noindex, follow"));
        assert!(body.contains(&format!("{prefix}/posts/slug/hot")));
        for slug in ["offline", "work"] {
            assert!(body.contains(&format!("{prefix}/admin/drafts/{slug}/edit")));
            assert!(!body.contains(&format!("href=\"{prefix}/posts/{slug}\"")));
        }
        assert!(body.contains("&lt;em&gt;Draft") && !body.contains("Hidden body"));
        c.get(&format!("{url}?page=0"), S::NOT_FOUND).await;
        let beyond = c
            .request(
                Method::GET,
                &format!("{url}?page=2"),
                None,
                None,
                S::SEE_OTHER,
            )
            .await;
        assert_eq!(beyond.headers[header::LOCATION], url);
    }
    for i in 1..=8 {
        let slug = format!("note-{i}");
        db.publish(&slug, &slug, "Body").await?;
    }
    let first = c.get("/en/account/posts", S::OK).await;
    assert!(first.contains("rel=\"next\" href=\"/en/account/posts?page=2\""));
    let last = c.get("/en/account/posts?page=2", S::OK).await;
    assert!(last.contains("rel=\"prev\" href=\"/en/account/posts\""));
    assert!(last.contains("/zh_Hant/account/posts?page=2"));
    Ok(())
}
