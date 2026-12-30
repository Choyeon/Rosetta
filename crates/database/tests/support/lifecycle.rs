//! Identical lifecycle contracts for SQLite files and disposable PostgreSQL databases.

use anyhow::Result;
use rosetta_database::{Database, DraftInput, Kind, SlugOccupied, Term};

const SLUG: &str = "field-notes";

fn edits() -> DraftInput<'static> {
    DraftInput {
        slug: SLUG,
        title: "Working copy",
        body: "\nOnly in the draft & <edited>",
        category: None,
        tags: &[],
        base_version: Some("reviewed"),
    }
}

async fn classified(db: &Database) -> Result<()> {
    for kind in Kind::ALL {
        assert!(
            db.create_term(
                kind,
                &Term {
                    slug: "notes".into(),
                    name: "笔记".into(),
                    ..Term::default()
                },
            )
            .await?
        );
    }
    assert!(
        db.publish_with_terms(
            SLUG,
            "Earlier",
            "Original",
            Some("notes"),
            Some(&["notes".into()])
        )
        .await?
    );
    assert!(db.update(SLUG, "Published", "Current").await?);
    Ok(())
}

async fn hidden(db: &Database, year: u16, month: u8, revision_id: i64) -> Result<()> {
    assert!(db.post(SLUG).await?.is_none());
    assert!(db.post_title(SLUG).await?.is_none());
    assert!(db.posts().await?.is_empty());
    assert_eq!(db.post_count().await?, 0);
    assert!(
        db.filtered_posts(Some("notes"), Some("notes"), 20, 0)
            .await?
            .is_empty()
    );
    assert!(db.archive_counts(None, None).await?.is_empty());
    assert!(db.archive_counts(Some(year), Some(month)).await?.is_empty());
    assert!(db.archive_posts(year, None, 20, 0).await?.is_empty());
    assert!(db.sitemap_posts().await?.is_empty());
    assert!(db.revisions(SLUG, 20, 0).await?.is_empty());
    assert!(db.revision_number(SLUG, revision_id).await?.is_none());
    assert!(db.revision(SLUG, revision_id).await?.is_none());
    for kind in Kind::ALL {
        assert_eq!(db.terms(kind).await?[0].count, 0);
        assert_eq!(db.term(kind, "notes").await?.unwrap().count, 0);
    }
    Ok(())
}

pub async fn withdrawal(db: &Database) -> Result<()> {
    classified(db).await?;
    let live = db.post(SLUG).await?.unwrap();
    let year = live.published_at[..4].parse()?;
    let month = live.published_at[5..7].parse()?;
    let revision = db.revisions(SLUG, 10, 0).await?[0].id;
    assert!(!db.withdraw(SLUG, "live", Some(999)).await?);
    assert_eq!(db.post(SLUG).await?.unwrap().generation, live.generation);
    assert!(db.withdraw(SLUG, "live", None).await?);
    hidden(db, year, month, revision).await?;
    let previous = db.editor_post(SLUG).await?.unwrap();
    assert!(previous.withdrawn);
    assert!(previous.generation > live.generation);
    assert_eq!(previous.body, live.body);
    assert!(!db.publish(SLUG, "New", "Conflict").await?);
    assert!(!db.update(SLUG, "New", "Direct update").await?);
    let draft = db.draft(SLUG).await?.unwrap();
    let summary = &db.drafts(1, 0).await?[0];
    assert!(summary.withdrawn && draft.withdrawn);
    assert_eq!(summary.generation, previous.generation);
    assert_eq!(draft.base_version.as_deref(), Some("live"));
    assert_eq!(draft.title, live.title);
    assert_eq!(draft.body, live.body);
    assert_eq!(draft.category.as_deref(), Some("notes"));
    assert_eq!(draft.tags, ["notes"]);
    assert!(!db.discard_draft(SLUG, draft.version).await?);
    assert!(!db.withdraw(SLUG, "again", Some(draft.version)).await?);
    let trash = db.trash_post(SLUG, Some(draft.version)).await?.unwrap();
    assert!(db.editor_post(SLUG).await?.is_none());
    assert_eq!(db.restore_trash(trash).await?.as_deref(), Some(SLUG));
    hidden(db, year, month, revision).await?;
    let restored = db.draft(SLUG).await?.unwrap();
    assert!(restored.withdrawn && restored.version > draft.version);
    assert!(!db.publish_draft(edits(), draft.version).await?);
    let input = DraftInput {
        category: restored.category.as_deref(),
        tags: &restored.tags,
        base_version: restored.base_version.as_deref(),
        ..edits()
    };
    let token = db
        .save_draft(input.clone(), Some(restored.version))
        .await?
        .unwrap();
    assert!(db.publish_draft(input, token).await?);
    let post = db.post(SLUG).await?.unwrap();
    assert!(post.generation > restored.version);
    assert_eq!(post.published_at, live.published_at);
    assert_eq!(post.tags, live.tags);
    assert_eq!(post.category, live.category);
    assert_eq!(post.body, edits().body);
    assert_eq!(db.draft_count().await?, 0);
    let history = db.revisions(SLUG, 20, 0).await?;
    assert_eq!(history.len(), 2);
    assert_eq!(history[1].id, revision);
    assert_eq!(
        db.revision(SLUG, history[0].id).await?.unwrap().body,
        live.body
    );
    Ok(())
}

pub async fn pending_edits(db: &Database) -> Result<()> {
    classified(db).await?;
    let input = DraftInput {
        tags: &["notes".to_owned()],
        ..edits()
    };
    let token = db.save_draft(input, None).await?.unwrap();
    let original = db.post(SLUG).await?.unwrap();
    let revision = db.revisions(SLUG, 10, 0).await?[0].id;
    assert!(!db.withdraw(SLUG, "different", None).await?);
    assert_eq!(db.trash_post(SLUG, None).await?, None);
    assert_eq!(db.trash_post(SLUG, Some(token + 1)).await?, None);
    assert_eq!(db.trash_count().await?, 0);
    let id = db.trash_post(SLUG, Some(token)).await?.unwrap();
    assert!(db.editor_post(SLUG).await?.is_none());
    assert_eq!(db.draft_count().await?, 0);
    let entry = &db.trash(10, 0).await?[0];
    assert!(entry.published && entry.has_draft);
    assert_eq!(entry.title, original.title);
    assert_eq!(entry.deleted_at.len(), 19);
    assert!(entry.expires_at > entry.deleted_at);
    assert!(db.delete_term(Kind::Tag, "notes").await?);
    assert!(
        db.create_term(
            Kind::Tag,
            &Term {
                slug: "notes".into(),
                name: "New".into(),
                ..Term::default()
            }
        )
        .await?
    );
    let (one, two) = tokio::try_join!(db.restore_trash(id), db.restore_trash(id))?;
    assert_ne!(one.is_some(), two.is_some());
    assert_eq!(db.trash_count().await?, 0);
    let restored = db.post(SLUG).await?.unwrap();
    assert!(restored.generation > original.generation);
    assert_eq!(restored.category, original.category);
    assert!(restored.tags.is_empty());
    assert_eq!(db.revision(SLUG, revision).await?.unwrap().body, "Original");
    let draft = db.draft(SLUG).await?.unwrap();
    assert!(draft.tags.is_empty() && draft.category.is_none());
    assert!(!draft.withdrawn);
    assert_eq!(draft.title, edits().title);
    assert_eq!(draft.body, edits().body);
    assert!(!db.withdraw(SLUG, "fresh", Some(token)).await?);
    assert!(db.withdraw(SLUG, "fresh", Some(draft.version)).await?);
    let hidden = db.draft(SLUG).await?.unwrap();
    assert!(hidden.withdrawn && hidden.version > draft.version);
    assert_eq!(hidden.body, draft.body);
    assert_eq!(hidden.base_version, draft.base_version);
    assert_eq!(hidden.saved_at, draft.saved_at);
    assert!(db.trash_post(SLUG, Some(draft.version)).await?.is_none());
    Ok(())
}

pub async fn reuse(db: &Database) -> Result<()> {
    assert!(db.publish(SLUG, "Same", "Text").await?);
    let generation = db.post(SLUG).await?.unwrap().generation;
    let old = db.trash_post(SLUG, None).await?.unwrap();
    assert!(db.publish(SLUG, "Same", "Text").await?);
    assert!(db.post(SLUG).await?.unwrap().generation > generation);
    assert!(
        db.restore_trash(old)
            .await
            .unwrap_err()
            .is::<SlugOccupied>()
    );
    let second = db.trash_post(SLUG, None).await?.unwrap();
    let input = DraftInput {
        title: "",
        base_version: None,
        ..edits()
    };
    let token = db.save_draft(input, None).await?.unwrap();
    assert!(
        db.restore_trash(old)
            .await
            .unwrap_err()
            .is::<SlugOccupied>()
    );
    assert_eq!(db.draft_version(SLUG).await?, Some(token));
    let latest = db.trash_post(SLUG, Some(token)).await?.unwrap();
    assert_eq!(db.trash_count().await?, 3);
    assert!(db.trash(0, 0).await.is_err());
    assert!(db.trash(20, -1).await.is_err());
    let first = &db.trash(1, 0).await?[0];
    assert_eq!(first.id, latest);
    assert!(!first.published && first.has_draft);
    assert!(first.title.is_empty());
    assert_eq!(db.trash(1, 1).await?[0].id, second);
    assert_eq!(db.trash(1, 2).await?[0].id, old);
    assert!(db.trash(1, 3).await?.is_empty());
    assert!(db.purge_trash(second).await?);
    assert!(!db.purge_trash(second).await?);
    assert_eq!(db.restore_trash(second).await?, None);
    assert_eq!(db.empty_trash(second).await?, 1);
    assert_eq!(db.trash_count().await?, 1);
    assert_eq!(db.restore_trash(latest).await?.as_deref(), Some(SLUG));
    assert_eq!(db.restore_trash(latest).await?, None);
    assert!(db.editor_post(SLUG).await?.is_none());
    let draft = db.draft(SLUG).await?.unwrap();
    assert!(draft.version > token && draft.base_version.is_none());
    assert_eq!(draft.body, edits().body);
    assert!(!db.discard_draft(SLUG, token).await?);
    assert!(db.discard_draft(SLUG, draft.version).await?);
    Ok(())
}

pub async fn conflicting_writes(db: &Database) -> Result<()> {
    assert!(db.publish(SLUG, "Same", "Text").await?);
    let token = db.save_draft(edits(), None).await?.unwrap();
    let (save, trash) = tokio::try_join!(
        db.save_draft(edits(), Some(token)),
        db.trash_post(SLUG, Some(token)),
    )?;
    assert_ne!(save.is_some(), trash.is_some());
    let id = match trash {
        Some(id) => id,
        None => db.trash_post(SLUG, save).await?.unwrap(),
    };
    let (publish, restore) = tokio::join!(db.publish(SLUG, "New", "Body"), db.restore_trash(id));
    if publish? {
        assert!(restore.unwrap_err().is::<SlugOccupied>());
        assert_eq!(db.trash_count().await?, 1);
        assert_eq!(db.draft_count().await?, 0);
        assert_eq!(db.post(SLUG).await?.unwrap().title, "New");
    } else {
        assert_eq!(restore?.as_deref(), Some(SLUG));
        assert_eq!(db.trash_count().await?, 0);
        assert_eq!(db.draft_count().await?, 1);
        assert_eq!(db.post(SLUG).await?.unwrap().title, "Same");
    }
    Ok(())
}
