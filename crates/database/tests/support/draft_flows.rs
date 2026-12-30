//! Shared database contracts for isolated, freshly installed sites.

use anyhow::Result;
use rosetta_database::{Database, DraftInput, Kind, Term, UnknownTerm};

pub fn manuscript() -> DraftInput<'static> {
    DraftInput {
        slug: "work",
        title: "Unfinished",
        body: "\nOnly on the server & <private>",
        category: None,
        tags: &[],
        base_version: None,
    }
}

pub async fn concurrent_writes(db: &Database) -> Result<()> {
    let input = manuscript();
    let slug = input.slug;
    let (created, published) = tokio::try_join!(
        db.save_draft(input.clone(), None),
        db.publish(slug, "Direct", "Public"),
    )?;
    assert_ne!(created.is_some(), published);
    if published {
        assert!(db.delete(slug).await?);
    }
    let initial = match created {
        Some(v) => v,
        None => db.save_draft(input.clone(), None).await?.unwrap(),
    };
    let (a, b) = tokio::try_join!(
        db.save_draft(
            DraftInput {
                title: "Left",
                ..input
            },
            Some(initial)
        ),
        db.save_draft(
            DraftInput {
                title: "Right",
                ..input
            },
            Some(initial)
        ),
    )?;
    assert_ne!(a.is_some(), b.is_some());
    let latest = db.draft(slug).await?.unwrap();
    assert_eq!(latest.title, if a.is_some() { "Left" } else { "Right" });
    assert_eq!(Some(latest.version), a.or(b));
    assert!(!db.discard_draft(slug, initial).await?);
    assert!(!db.publish_draft(input.clone(), initial).await?);
    let (save, publish) = tokio::try_join!(
        db.save_draft(input.clone(), Some(latest.version)),
        db.publish_draft(input.clone(), latest.version),
    )?;
    assert_ne!(save.is_some(), publish);
    assert_eq!(db.post(slug).await?.is_some(), publish);
    assert_eq!(db.draft(slug).await?.map(|d| d.version), save);
    Ok(())
}

pub async fn publish_transaction(db: &Database) -> Result<()> {
    let term = Term {
        slug: "rust".into(),
        name: "Rust".into(),
        ..Default::default()
    };
    for kind in Kind::ALL {
        assert!(db.create_term(kind, &term).await?);
    }
    let input = DraftInput {
        category: Some("rust"),
        tags: &["rust".into(), "rust".into()],
        ..manuscript()
    };
    let slug = input.slug;
    let first = db.save_draft(input.clone(), None).await?.unwrap();
    assert!(!db.publish(slug, "Conflict", "Taken").await?);
    assert_eq!(db.save_draft(input.clone(), None).await?, None);
    let stored = db.draft(slug).await?.unwrap();
    assert_eq!(stored.category.as_deref(), input.category);
    assert_eq!(stored.tags, ["rust"]);
    assert_eq!(stored.saved_at.len(), 19);
    assert_eq!(db.drafts(20, 0).await?[0].version, first);
    assert_eq!(db.draft_count().await?, 1);
    assert!(db.post(slug).await?.is_none());
    assert_eq!(db.post_count().await?, 0);
    assert!(db.posts().await?.is_empty());
    assert!(db.archive_counts(None, None).await?.is_empty());
    assert!(db.sitemap_posts().await?.is_empty());
    assert!(
        db.filtered_posts(Some("rust"), Some("rust"), 20, 0)
            .await?
            .is_empty()
    );
    for kind in Kind::ALL {
        assert_eq!(db.terms(kind).await?[0].count, 0);
    }
    assert!(db.publish_draft(input.clone(), first).await?);
    assert_eq!(db.draft_count().await?, 0);
    let public = db.post(slug).await?.unwrap();
    assert_eq!(public.tags, std::slice::from_ref(&term));
    assert_eq!(db.save_draft(input.clone(), None).await?, None);

    let updated = DraftInput {
        title: "Private edit",
        body: "New",
        base_version: Some("public-version"),
        ..input
    };
    let second = db.save_draft(updated.clone(), None).await?.unwrap();
    assert!(second > first);
    let invalid = DraftInput {
        title: "Uncommitted",
        category: None,
        tags: &["unknown".into()],
        ..updated
    };
    let error = db
        .save_draft(invalid.clone(), Some(second))
        .await
        .unwrap_err();
    assert!(error.is::<UnknownTerm>());
    let error = db.publish_draft(invalid, second).await.unwrap_err();
    assert!(error.is::<UnknownTerm>());
    assert!(db.revisions(slug, 20, 0).await?.is_empty());
    assert_eq!(db.post(slug).await?.unwrap().body, public.body);
    assert_eq!(db.post(slug).await?.unwrap().category, public.category);
    let draft = db.draft(slug).await?.unwrap();
    assert_eq!(draft.version, second);
    assert_eq!(draft.title, updated.title);
    assert_eq!(draft.tags, ["rust"]);
    assert_eq!(draft.category.as_deref(), updated.category);

    assert!(db.delete_term(Kind::Tag, "rust").await?);
    assert!(db.create_term(Kind::Tag, &term).await?);
    let detached = db.draft(slug).await?.unwrap();
    assert!(detached.tags.is_empty());
    assert_eq!(detached.category.as_deref(), updated.category);
    assert!(!db.publish_draft(updated.clone(), second).await?);
    let final_edit = DraftInput {
        category: None,
        tags: &[],
        body: "Additional changes on publish",
        ..updated
    };
    assert!(
        db.publish_draft(final_edit.clone(), detached.version)
            .await?
    );
    let post = db.post(slug).await?.unwrap();
    assert!(post.tags.is_empty());
    assert!(post.category.is_none());
    assert_eq!(post.published_at, public.published_at);
    assert_eq!(post.body, final_edit.body);
    let revisions = db.revisions(slug, 20, 0).await?;
    assert_eq!(revisions.len(), 1);
    assert_eq!(
        db.revision(slug, revisions[0].id).await?.unwrap().body,
        public.body
    );
    assert!(db.draft(slug).await?.is_none());
    Ok(())
}
