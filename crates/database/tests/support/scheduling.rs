//! Race the database operations directly without the service's write mutex.

use anyhow::Result;
use rosetta_database::{Database, DraftInput, Kind, Term};

const AT: &str = "2024-02-29T23:59:59.999999999Z";
const LATER: &str = "2024-03-01T00:00:00.000000000Z";

fn input(slug: &str) -> DraftInput<'_> {
    DraftInput {
        slug,
        title: "Spring",
        body: "Private",
        category: None,
        tags: &[],
        base_version: None,
    }
}

pub async fn race(db: &Database) -> Result<()> {
    let first = input("spring");
    let old = db.save_draft(first.clone(), None).await?.unwrap();
    let (a, b) = tokio::join!(
        db.schedule_draft(first.slug, old, Some(AT)),
        db.schedule_draft(first.slug, old, Some(AT))
    );
    let (a, b) = (a?, b?);
    assert_ne!(a.is_some(), b.is_some());
    let scheduled = a.or(b).unwrap();
    assert!(scheduled > old);
    assert_eq!(
        db.draft(first.slug).await?.unwrap().scheduled_at.as_deref(),
        Some(AT)
    );
    assert!(
        db.due_drafts("2024-02-29T23:59:59.999999998Z", None)
            .await?
            .is_empty()
    );
    let observed = db.due_drafts(AT, None).await?;
    assert_eq!(observed.len(), 1);
    let later = db
        .schedule_draft(first.slug, scheduled, Some(LATER))
        .await?
        .unwrap();
    assert!(
        !db.publish_draft_at(first.clone(), observed[0].version, Some(AT))
            .await?
    );
    assert!(
        db.schedule_draft(first.slug, scheduled, None)
            .await?
            .is_none()
    );
    let cancelled = db.schedule_draft(first.slug, later, None).await?.unwrap();
    assert!(db.due_drafts(LATER, None).await?.is_empty());
    assert!(
        !db.publish_draft_at(first.clone(), later, Some(LATER))
            .await?
    );
    let current = db
        .schedule_draft(first.slug, cancelled, Some(AT))
        .await?
        .unwrap();
    assert!(db.sitemap_posts().await?.is_empty());
    assert!(db.archive_counts(None, None).await?.is_empty());
    let (a, b) = tokio::join!(
        db.publish_draft_at(first.clone(), current, Some(AT)),
        db.publish_draft_at(first.clone(), current, Some(AT))
    );
    assert_ne!(a?, b?);
    assert!(db.scheduled(10, 0).await?.is_empty());
    assert_eq!(
        db.post(first.slug).await?.unwrap().published_at,
        "2024-02-29 23:59:59"
    );
    assert_eq!(db.archive_posts(2024, Some(2), 10, 0).await?.len(), 1);
    let edit = DraftInput {
        title: "Edited",
        base_version: Some("current"),
        ..first
    };
    let token = db.save_draft(edit.clone(), None).await?.unwrap();
    let token = db
        .schedule_draft(edit.slug, token, Some(LATER))
        .await?
        .unwrap();
    let bad = DraftInput {
        category: Some("missing"),
        ..edit.clone()
    };
    assert!(db.publish_draft_at(bad, token, Some(LATER)).await.is_err());
    assert_eq!(db.due_drafts(LATER, None).await?[0].version, token);
    assert!(db.revisions(edit.slug, 10, 0).await?.is_empty());
    let (a, b) = tokio::join!(
        db.publish_draft_at(edit.clone(), token, Some(LATER)),
        db.publish_draft_at(edit.clone(), token, Some(LATER))
    );
    assert_ne!(a?, b?);
    let published = db.post(edit.slug).await?.unwrap();
    assert_eq!(published.title, "Edited");
    assert_eq!(published.published_at, "2024-02-29 23:59:59");
    let history = db.revisions(edit.slug, 10, 0).await?;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].title, "Spring");
    Ok(())
}

pub async fn revoke(db: &Database) -> Result<()> {
    let slug = "coast";
    let draft = input(slug);
    let v = db.save_draft(draft.clone(), None).await?.unwrap();
    let v = db.schedule_draft(slug, v, Some(AT)).await?.unwrap();
    let saved = db.save_draft(draft.clone(), Some(v)).await?.unwrap();
    assert!(db.scheduled(1, 0).await?.is_empty());
    let v = db.schedule_draft(slug, saved, Some(AT)).await?.unwrap();
    let id = db.trash_post(slug, Some(v)).await?.unwrap();
    assert!(db.due_drafts(AT, None).await?.is_empty());
    db.restore_trash(id).await?;
    assert!(db.draft(slug).await?.unwrap().scheduled_at.is_none());
    assert!(!db.publish_draft_at(draft.clone(), v, Some(AT)).await?);
    let v = db.draft_version(slug).await?.unwrap();
    let v = db.schedule_draft(slug, v, Some(AT)).await?.unwrap();
    assert!(db.discard_draft(slug, v).await?);
    assert!(db.publish(slug, "Original", "Body").await?);
    assert!(!db.publish_draft_at(draft.clone(), v, Some(AT)).await?);
    db.create_term(
        Kind::Tag,
        &Term {
            slug: "winter".into(),
            name: "Winter".into(),
            ..Term::default()
        },
    )
    .await?;
    let draft = DraftInput {
        base_version: Some("ref"),
        tags: &["winter".into()],
        ..draft
    };
    let v = db.save_draft(draft.clone(), None).await?.unwrap();
    let v = db.schedule_draft(slug, v, Some(AT)).await?.unwrap();
    assert!(db.delete_term(Kind::Tag, "winter").await?);
    assert!(db.scheduled(1, 0).await?.is_empty());
    assert!(!db.publish_draft_at(draft.clone(), v, Some(AT)).await?);
    let v = db.draft_version(slug).await?.unwrap();
    let v = db.schedule_draft(slug, v, Some(AT)).await?.unwrap();
    assert!(db.update(slug, "New", "Public").await?);
    assert!(db.scheduled(1, 0).await?.is_empty());
    assert!(!db.publish_draft_at(draft.clone(), v, Some(AT)).await?);
    let v = db.draft_version(slug).await?.unwrap();
    let v = db.schedule_draft(slug, v, Some(AT)).await?.unwrap();
    assert!(db.withdraw(slug, "new", Some(v)).await?);
    assert!(db.scheduled(1, 0).await?.is_empty());
    assert!(db.post(slug).await?.is_none());
    assert!(!db.publish_draft_at(draft, v, Some(AT)).await?);
    Ok(())
}
