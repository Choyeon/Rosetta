use anyhow::Result;
use rosetta_database::{
    Database, DraftInput,
    ReadingTarget::{Id, Slug},
    Role,
};

pub async fn concurrent_reads(url: &str) -> Result<()> {
    let a = Database::connect(url).await?;
    a.install("Site", "owner", "fixture").await?;
    let b = Database::connect(url).await?;
    let owner = a.user(1).await?.unwrap();
    let mut reader = a
        .create_user("reader", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    assert!(a.publish("first", "First", "private body").await?);
    assert!(a.publish("1", "Numeric slug", "second").await?);
    for _ in 0..12 {
        let (x, y) = tokio::try_join!(
            a.record_reading(&reader, Id(1)),
            b.record_reading(&reader, Slug("first", None))
        )?;
        assert!(x && y);
    }
    let first = b.reading_history(&reader, 1, 1).await?;
    assert_eq!(first.total, 1);
    let before = &first.items[0];
    assert_eq!(before.slug, "first");
    assert_eq!(before.views, 0);
    assert_eq!(b.reading_history(&owner, 1, 20).await?.total_pages, 0);
    assert!(a.record_reading(&reader, Slug("1", None)).await?);
    assert!(b.record_reading(&owner, Id(1)).await?);
    assert!(b.record_reading(&reader, Id(1)).await?);
    let after = a.reading_history(&reader, 1, 1).await?;
    assert_eq!(after.total_pages, 2);
    assert_eq!(after.items[0].id, before.id);
    assert!(after.items[0].viewed_at > before.viewed_at);
    assert_eq!(a.reading_history(&reader, 2, 1).await?.items[0].post_id, 2);
    let beyond = b.reading_history(&reader, i64::MAX, 100).await?;
    assert_eq!(beyond.total, 2);
    assert!(beyond.items.is_empty());
    assert_eq!(b.author_post_totals(1).await?, (2, 0));
    reader.is_banned = true;
    let banned = a.change_access(&reader).await?.unwrap();
    reader.is_banned = false;
    assert!(!b.record_reading(&reader, Id(1)).await?);
    assert_eq!(b.reading_history(&reader, 1, 20).await?.total, 0);
    b.clear_reading_history(&reader).await?;
    let active = a
        .change_access(&rosetta_database::User {
            is_banned: false,
            ..banned
        })
        .await?
        .unwrap();
    assert_eq!(b.reading_history(&active, 1, 20).await?.total, 2);
    b.clear_reading_history(&active).await?;
    assert_eq!(b.reading_history(&owner, 1, 20).await?.total, 1);
    Ok(())
}

pub async fn lifecycle(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Site", "owner", "fixture").await?;
    let b = Database::connect(url).await?;
    let owner = db.user(1).await?.unwrap();
    let other = db
        .create_user("other", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    assert!(db.publish("same", "Original", "Text").await?);
    let generation = db.article_head("same").await?.unwrap().generation;
    let old = Slug("same", Some(generation));
    for reader in [&owner, &other] {
        assert!(b.record_reading(reader, old).await?);
    }
    let before = db.reading_history(&owner, 1, 1).await?.items.remove(0);
    let trash = db.trash_post("same", None).await?.unwrap();
    assert_eq!(b.reading_history(&owner, 1, 1).await?.total, 0);
    b.clear_reading_history(&other).await?;
    assert!(db.publish("same", "Replacement", "Other").await?);
    assert!(!b.record_reading(&owner, old).await?);
    assert_eq!(b.reading_history(&owner, 1, 20).await?.total, 0);
    assert!(b.record_reading(&owner, Slug("same", None)).await?);
    assert!(db.restore_trash(trash).await.is_err());
    let replacement = b.reading_history(&owner, 1, 20).await?;
    assert_eq!(replacement.total, 1);
    assert_ne!(replacement.items[0].id, before.id);
    let second = db.trash_post("same", None).await?.unwrap();
    assert!(db.purge_trash(second).await?);
    assert!(db.restore_trash(trash).await?.is_some());
    assert!(!b.record_reading(&owner, old).await?);
    assert_eq!(b.reading_history(&other, 1, 1).await?.total, 0);
    let restored = b.reading_history(&owner, 1, 1).await?;
    assert_eq!(restored.items[0].id, before.id);
    assert_eq!(restored.items[0].title, "Original");
    assert_eq!(restored.items[0].viewed_at, before.viewed_at);
    assert!(db.withdraw("same", "base", None).await?);
    assert_eq!(b.reading_history(&owner, 1, 1).await?.total, 0);
    assert!(!b.record_reading(&owner, Slug("same", None)).await?);
    let version = db.draft("same").await?.unwrap().version;
    let mut input = DraftInput {
        slug: "same",
        title: "Revised",
        body: "text",
        base_version: Some("base"),
        category: None,
        tags: &[],
    };
    assert!(db.publish_draft(input.clone(), version).await?);
    let revised = b.reading_history(&owner, 1, 1).await?;
    assert_eq!(revised.items[0].id, before.id);
    assert_eq!(revised.items[0].title, "Revised");
    input.slug = "future";
    input.base_version = None;
    let v = db.save_draft(input.clone(), None).await?.unwrap();
    assert!(!b.record_reading(&owner, Slug("future", None)).await?);
    assert!(
        db.publish_draft_at(input, v, Some("2099-01-01T00:00:00.000000000Z"))
            .await?
    );
    assert!(!b.record_reading(&owner, Slug("future", None)).await?);
    Ok(())
}
