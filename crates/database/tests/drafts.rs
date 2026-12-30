//! Exercise draft storage without an HTTP server or the application's write mutex.

#[path = "support/draft_flows.rs"]
mod draft_flows;

use anyhow::Result;
use draft_flows::manuscript;
use rosetta_database::{Database, DraftInput};

async fn installed() -> Result<Database> {
    let db = Database::connect("sqlite::memory:").await?;
    db.install("Journal", "owner", "test-hash").await?;
    Ok(db)
}

#[tokio::test]
async fn concurrent_reservations_and_stale_writes_have_one_winner() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("concurrent.db").display());
    let db = Database::connect(&url).await?;
    db.install("Journal", "owner", "test-hash").await?;
    draft_flows::concurrent_writes(&db).await
}

#[tokio::test]
async fn draft_publication_commits_content_terms_history_and_cleanup_together() -> Result<()> {
    draft_flows::publish_transaction(&installed().await?).await
}

#[tokio::test]
async fn updated_drafts_sort_before_older_saves_even_in_the_same_second() -> Result<()> {
    let db = installed().await?;
    for slug in ["first", "second", "third"] {
        db.save_draft(
            DraftInput {
                slug,
                ..manuscript()
            },
            None,
        )
        .await?
        .unwrap();
    }
    let first = db.draft("first").await?.unwrap();
    db.save_draft(
        DraftInput {
            slug: "first",
            ..manuscript()
        },
        Some(first.version),
    )
    .await?
    .unwrap();
    let page = db.drafts(2, 0).await?;
    assert_eq!(
        [page[0].slug.as_str(), page[1].slug.as_str()],
        ["first", "third"]
    );
    assert_eq!(db.drafts(2, 2).await?[0].slug, "second");
    assert!(db.drafts(2, 3).await?.is_empty());
    assert!(db.drafts(0, 0).await.is_err());
    assert!(db.drafts(2, -1).await.is_err());
    Ok(())
}

#[tokio::test]
async fn recreated_drafts_reject_old_versions_and_cannot_change_post_type() -> Result<()> {
    let db = installed().await?;
    let input = DraftInput {
        body: "",
        ..manuscript()
    };
    let edit = DraftInput {
        base_version: Some("public"),
        ..manuscript()
    };
    assert!(db.save_draft(edit.clone(), None).await?.is_none());
    let old = db.save_draft(input.clone(), None).await?.unwrap();
    assert!(db.discard_draft(input.slug, old).await?);
    let new = db.save_draft(input.clone(), None).await?.unwrap();
    assert!(new > old);
    assert!(!db.discard_draft(input.slug, old).await?);
    assert!(db.save_draft(input.clone(), Some(old)).await?.is_none());
    assert!(db.save_draft(edit.clone(), Some(new)).await?.is_none());
    assert!(db.publish_draft(input.clone(), new).await.is_err());
    assert!(!db.publish_draft(edit, new).await?);
    assert_eq!(db.draft(input.slug).await?.unwrap().version, new);
    Ok(())
}

#[tokio::test]
async fn ordinary_updates_keep_the_draft_and_deleting_the_post_removes_it() -> Result<()> {
    let db = installed().await?;
    let edit = DraftInput {
        base_version: Some("public"),
        ..manuscript()
    };
    let slug = edit.slug;
    assert!(db.publish(slug, "First", "Initial").await?);
    let version = db.save_draft(edit.clone(), None).await?.unwrap();
    assert!(db.update(slug, "Second", "Edited").await?);
    assert_eq!(db.draft(slug).await?.unwrap().version, version);
    assert!(db.delete(slug).await?);
    assert!(db.draft(slug).await?.is_none());
    assert!(db.publish(slug, "Recreated", "New").await?);
    assert!(!db.publish_draft(edit, version).await?);
    assert_eq!(db.post(slug).await?.unwrap().body, "New");
    Ok(())
}
