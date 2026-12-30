use anyhow::Result;
use rosetta_database::{Database, DraftInput, Kind, Term, batch::Filter};

async fn absent(reader: &Database, id: i64) -> Result<()> {
    assert!(reader.article_slug_by_id(id).await?.is_none());
    assert!(reader.article_by_id(id).await?.is_none());
    Ok(())
}

async fn visible(reader: &Database, id: i64, slug: &str, content: &str) -> Result<()> {
    assert_eq!(reader.article_slug_by_id(id).await?.as_deref(), Some(slug));
    let article = reader.article_by_id(id).await?.unwrap();
    assert_eq!(article.post.slug, slug);
    assert_eq!(article.post.body, content);
    assert_eq!(
        article.excerpt,
        content.chars().take(160).collect::<String>()
    );
    assert_eq!(
        article.author,
        reader.article_head(slug).await?.unwrap().author
    );
    Ok(())
}

pub async fn lifecycle(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    let reader = Database::connect(url).await?;
    let draft = DraftInput {
        slug: "1",
        title: "Draft",
        body: "Unpublished",
        category: None,
        tags: &[],
        base_version: None,
    };
    let v = db.save_draft(draft.clone(), None).await?.unwrap();
    absent(&reader, 1).await?;
    let future = "2096-02-29T00:00:00.000000000Z";
    db.schedule_draft("1", v, Some(future)).await?.unwrap();
    absent(&reader, 1).await?;
    let text = "文章".repeat(101);
    assert!(db.publish("public", "First", &text).await?);
    let key = db.management_posts(Filter::Live, 5, 0).await?[0].id;
    assert_ne!(key, 1);
    absent(&reader, key).await?;
    visible(&reader, 1, "public", &text).await?;
    assert!(reader.article_head("1").await?.is_none());
    let embargo = DraftInput {
        slug: "future",
        ..draft
    };
    let v = db.save_draft(embargo.clone(), None).await?.unwrap();
    assert!(db.publish_draft_at(embargo, v, Some(future)).await?);
    absent(&reader, 2).await?;
    let mut prefs = db.preferences(1).await?;
    prefs.privacy.public_profile = false;
    let mut prefs = db.save_preferences(1, &prefs).await?.unwrap();
    assert!(reader.article_by_id(1).await?.unwrap().author.is_none());
    prefs.privacy.public_profile = true;
    db.save_preferences(1, &prefs).await?.unwrap();
    assert_eq!(
        reader
            .article_by_id(1)
            .await?
            .unwrap()
            .author
            .unwrap()
            .username,
        "owner"
    );
    assert!(db.withdraw("public", "base", None).await?);
    absent(&reader, 1).await?;

    // Recycling the highest row reuses its number on SQLite. PostgreSQL
    // consumes a fresh identity, even when restoring exactly the same slug.
    assert!(db.publish("old", "Old", "Old body").await?);
    visible(&reader, 3, "old", "Old body").await?;
    let trash = db.trash_post("old", None).await?.unwrap();
    absent(&reader, 3).await?;
    assert!(db.publish("replacement", "New", "New body").await?);
    let next = if db.engine() == "SQLite" { 3 } else { 4 };
    if next != 3 {
        absent(&reader, 3).await?;
    }
    visible(&reader, next, "replacement", "New body").await?;
    assert_eq!(db.restore_trash(trash).await?.as_deref(), Some("old"));
    let reopened = Database::connect(url).await?;
    visible(&reopened, next + 1, "old", "Old body").await?;
    visible(&reopened, next, "replacement", "New body").await?;
    absent(&reopened, 1).await?;
    absent(&reopened, 2).await?;
    Ok(())
}

pub async fn snapshots(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    let reader = Database::connect(url).await?;
    for slug in ["first", "second"] {
        let term = Term {
            slug: slug.into(),
            name: slug.into(),
            ..Default::default()
        };
        for kind in Kind::ALL {
            assert!(db.create_term(kind, &term).await?);
        }
    }
    assert!(
        db.publish_with_terms(
            "stable",
            "Title",
            "first",
            Some("first"),
            Some(&["first".into()])
        )
        .await?
    );
    let change = async {
        for name in ["second", "first"].into_iter().cycle().take(31) {
            assert!(
                db.update_with_terms("stable", "Title", name, Some(name), Some(&[name.into()]))
                    .await?
            );
        }
        Ok::<_, anyhow::Error>(())
    };
    let read = async {
        for _ in 0..64 {
            let article = reader.article_by_id(1).await?.unwrap();
            let post = article.post;
            assert_eq!(post.body, article.excerpt);
            assert_eq!(post.body, post.category.unwrap().slug);
            assert_eq!(post.tags.len(), 1);
            assert_eq!(post.body, post.tags[0].slug);
        }
        Ok::<_, anyhow::Error>(())
    };
    tokio::try_join!(change, read)?;
    visible(&reader, 1, "stable", "second").await
}

pub async fn publication_time(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    assert!(db.publish("book", "Title", "Text").await?);
    let head = db.article_head("book").await?.unwrap();
    let page = db.article_page_head("book").await?.unwrap();
    // An independent clock correction need not change the editorial revision.
    if db.engine() == "SQLite" {
        let pool = sqlx::SqlitePool::connect(url).await?;
        sqlx::query("UPDATE posts SET published_at='2024-02-29 23:00:00' WHERE id=1")
            .execute(&pool)
            .await?;
    } else {
        let pool = sqlx::PgPool::connect(url).await?;
        sqlx::query("UPDATE posts SET published_at='2024-03-01 07:00:00+08' WHERE id=1")
            .execute(&pool)
            .await?;
    }
    let updated = db.article_head("book").await?.unwrap();
    assert_eq!(updated.generation, head.generation);
    assert_ne!(updated, head);
    assert_ne!(db.article_page_head("book").await?.unwrap(), page);
    assert_eq!(updated.published_at, "2024-02-29 23:00:00");
    assert_eq!(
        updated.published_at,
        db.article_by_id(1).await?.unwrap().post.published_at
    );
    assert_eq!(
        updated.published_at,
        db.post("book").await?.unwrap().published_at
    );
    Ok(())
}
