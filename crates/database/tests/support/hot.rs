use anyhow::Result;
use rosetta_database::{Database, DraftInput};

async fn slugs(db: &Database, limit: u8) -> Result<Vec<String>> {
    Ok(db
        .hot_posts(limit, 30)
        .await?
        .posts
        .into_iter()
        .map(|p| p.slug)
        .collect())
}

pub async fn ranking(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    let reader = Database::connect(url).await?;
    assert!(slugs(&reader, 50).await?.is_empty());
    for (limit, days) in [(0, 30), (51, 30), (1, 0), (1, 366)] {
        assert!(reader.hot_posts(limit, days).await.is_err());
    }
    for (slug, year) in [
        ("hot", 2000),
        ("older", 2001),
        ("future", 2096),
        ("hidden", 2002),
    ] {
        let article = DraftInput {
            slug,
            title: slug,
            body: "backfill",
            category: None,
            tags: &[],
            base_version: None,
        };
        let v = db.save_draft(article.clone(), None).await?.unwrap();
        let at = format!("{year}-01-01T12:34:56.000000000Z");
        assert!(db.publish_draft_at(article, v, Some(&at)).await?);
    }
    assert!(db.withdraw("hidden", "base", None).await?);
    assert_eq!(slugs(&reader, 50).await?, ["hot", "older"]);
    assert!(reader.hot_posts(1, 365).await?.has_hot_slug);
    let generation = db.article_head("older").await?.unwrap().generation;
    assert!(db.record_view("older", generation).await?);
    assert_eq!(slugs(&reader, 2).await?, ["older", "hot"]);
    for slug in ["new", "latest"] {
        assert!(db.publish(slug, slug, "content").await?);
    }
    assert_eq!(slugs(&reader, 2).await?, ["new", "latest"]);
    assert_eq!(slugs(&reader, 4).await?, ["new", "latest", "older", "hot"]);
    assert!(db.withdraw("new", "base", None).await?);
    assert_eq!(slugs(&reader, 2).await?, ["latest", "older"]);
    assert!(db.withdraw("hot", "base", None).await?);
    assert!(!reader.hot_posts(50, 30).await?.has_hot_slug);
    assert_eq!(reader.author_post_totals(1).await?, (2, 1));
    for n in 0..55 {
        let key = format!("sample-{n}");
        db.publish(&key, &key, "a").await?;
    }
    let last = db.article_head("sample-54").await?.unwrap();
    db.record_view("sample-54", last.generation).await?;
    let list = reader.hot_posts(50, 1).await?.posts;
    assert_eq!(list.len(), 50);
    assert_eq!(list[0].slug, "sample-54");
    assert_eq!(list[1].slug, "latest");
    assert_eq!(list[49].slug, "sample-47");
    assert_eq!(list, reader.hot_posts(50, 1).await?.posts);
    Ok(())
}

pub async fn reads(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    let b = Database::connect(url).await?;
    assert!(db.publish("hot", "First", "Initial").await?);
    let original = db.article_head("hot").await?.unwrap();
    let g = original.generation;
    for _ in 0..12 {
        let (one, two) = tokio::try_join!(db.record_view("hot", g), b.record_view("hot", g))?;
        assert!(one && two);
    }
    assert_eq!(original, b.article_head("hot").await?.unwrap());
    assert_eq!(db.author_post_totals(1).await?, (1, 24));
    assert!(db.update("hot", "Updated", "Text").await?);
    let id = db.trash_post("hot", None).await?.unwrap();
    assert!(!b.record_view("hot", g).await?);
    assert!(db.publish("hot", "Separate", "New").await?);
    assert!(!b.record_view("hot", g).await?);
    assert_eq!(b.hot_posts(1, 30).await?.posts[0].views, 0);
    let other = db.trash_post("hot", None).await?.unwrap();
    assert!(db.purge_trash(other).await?);
    assert!(db.restore_trash(id).await?.is_some());
    assert!(!b.record_view("hot", g).await?);
    drop(db);
    drop(b);
    let db = Database::connect(url).await?;
    let list = db.hot_posts(1, 30).await?;
    assert_eq!(list.posts[0].views, 24);
    assert_eq!(list.posts[0].title, "Updated");
    let current = db.article_head("hot").await?.unwrap();
    assert!(db.withdraw("hot", "base", None).await?);
    assert!(!db.record_view("hot", current.generation).await?);
    assert!(slugs(&db, 1).await?.is_empty());
    Ok(())
}
