use anyhow::Result;
use rosetta_database::{
    Database, DraftInput, UnknownTerm,
    batch::{Change, Filter},
};

pub async fn rollback(db: &Database) -> Result<()> {
    for slug in ["spring", "autumn"] {
        db.publish(slug, slug, "old").await?;
        db.update(slug, "new", "new").await?;
    }
    let entries = db.management_posts(Filter::All, 20, 0).await?;
    let a = &entries[0];
    let b = &entries[1];
    let before = db.revisions(&a.slug, 10, 0).await?;
    let plan = [
        (a, Change::Trash),
        (
            b,
            Change::Terms {
                category: Some("unknown".into()),
                tags: None,
            },
        ),
    ];
    assert!(db.apply_batch(&plan).await.unwrap_err().is::<UnknownTerm>());
    assert_eq!(db.trash_count().await?, 0);
    assert_eq!(db.post_count().await?, 2);
    assert_eq!(db.revisions(&a.slug, 10, 0).await?[0].id, before[0].id);
    let plan = [(a, Change::Trash), (b, Change::Trash)];
    db.update(&b.slug, "even newer", "text").await?;
    assert!(!db.apply_batch(&plan).await?);
    assert_eq!(db.trash_count().await?, 0);
    assert_eq!(db.post_count().await?, 2);
    let fresh = db.management_posts(Filter::All, 20, 0).await?;
    let plan = [(&fresh[0], Change::Trash), (&fresh[1], Change::Trash)];
    let (one, two) = tokio::join!(db.apply_batch(&plan), db.apply_batch(&plan));
    assert_ne!(one?, two?);
    assert_eq!(db.trash_count().await?, 2);
    for entry in db.trash(10, 0).await? {
        db.restore_trash(entry.id).await?;
    }
    assert!(db.selected_posts(&[a.id, b.id]).await?.is_empty());
    assert_eq!(db.post_count().await?, 2);
    Ok(())
}

pub async fn scheduled(db: &Database) -> Result<()> {
    for slug in ["spring", "autumn"] {
        let v = db
            .save_draft(
                DraftInput {
                    slug,
                    title: slug,
                    body: "private",
                    category: None,
                    tags: &[],
                    base_version: None,
                },
                None,
            )
            .await?
            .unwrap();
        db.schedule_draft(slug, v, Some("2096-02-29T23:59:59.125000000Z"))
            .await?;
    }
    let entries = db.management_posts(Filter::Scheduled, 20, 0).await?;
    let plan = [
        (
            &entries[0],
            Change::Publish(db.draft("autumn").await?.unwrap()),
        ),
        (
            &entries[1],
            Change::Publish(db.draft("spring").await?.unwrap()),
        ),
    ];
    db.schedule_draft("spring", entries[1].draft_version.unwrap(), None)
        .await?;
    assert!(!db.apply_batch(&plan).await?);
    assert_eq!(db.post_count().await?, 0);
    assert_eq!(db.draft_count().await?, 2);
    assert_eq!(db.scheduled(10, 0).await?[0].slug, "autumn");
    let to_pin = db.management_posts(Filter::All, 20, 0).await?;
    assert!(db.apply_batch(&[(&to_pin[0], Change::Pin(true))]).await?);
    let fresh = db.management_posts(Filter::All, 20, 0).await?;
    let mut changes = vec![];
    for row in &fresh {
        changes.push((row, Change::Publish(db.draft(&row.slug).await?.unwrap())));
    }
    assert!(db.apply_batch(&changes).await?);
    let pinned = db.posts_page(1, 0).await?.pop().unwrap();
    assert_eq!(pinned.slug, to_pin[0].slug);
    assert!(pinned.is_pinned);
    assert!(db.scheduled(10, 0).await?.is_empty());
    assert_eq!(db.draft_count().await?, 0);
    assert_eq!(db.post_count().await?, 2);
    assert_eq!(
        db.selected_posts(&[entries[0].id, entries[1].id])
            .await?
            .len(),
        2
    );
    Ok(())
}
