use anyhow::Result;
use rosetta_database::{
    CommentWrite, Database, OriginalPostMissing, ReadingTarget, Review, Role, TrashKind, User,
    moderation::{Action, Patch, Refusal, Status},
};

async fn seed(url: &str) -> Result<(Database, User, User)> {
    let db = Database::connect(url).await?;
    db.install("Site", "owner", "fixture").await?;
    let owner = db.user(1).await?.unwrap();
    let staff = db
        .create_user("reviewer", "fixture", Role::Admin, true)
        .await?
        .unwrap();
    db.publish("one", "First", "Body").await?;
    db.publish("two", "Second", "Body").await?;
    for (person, slug, body) in [
        (&owner, "one", "First root"),
        (&staff, "one", "Second root"),
        (&owner, "two", "Third root"),
    ] {
        assert!(matches!(
            db.create_comment(
                person,
                ReadingTarget::Slug(slug, None),
                body,
                Review::Required
            )
            .await?,
            CommentWrite::Created(_)
        ));
    }
    Ok((db, owner, staff))
}

pub async fn decisions(url: &str) -> Result<()> {
    let (db, owner, staff) = seed(url).await?;
    let editor = db
        .create_user("other", "fixture", Role::Editor, true)
        .await?
        .unwrap();
    let mut stale = staff.clone();
    stale.session_version += 1;
    for denied in [&editor, &stale] {
        assert_eq!(
            db.decide_comments(denied, Action::Delete, &[1], None)
                .await?
                .unwrap_err(),
            Refusal::Denied
        );
    }
    assert_eq!(
        db.decide_comments(&staff, Action::Delete, &[1, 1], Some(&[1, 2]))
            .await?
            .unwrap_err(),
        Refusal::Invalid
    );
    for invalid in [&[][..], &[0], &[1; 101]] {
        assert_eq!(
            db.decide_comments(&owner, Action::Spam, invalid, None)
                .await?
                .unwrap_err(),
            Refusal::Invalid
        );
    }
    let first = db
        .decide_comments(&staff, Action::Approve, &[1, 1, 3, 999], None)
        .await?
        .unwrap();
    assert_eq!((first.processed, first.changed), (2, 2));
    let again = db
        .decide_comments(&staff, Action::Approve, &[3, 1], Some(&[2, 2]))
        .await?
        .unwrap();
    assert_eq!((again.processed, again.changed), (2, 0));
    let (a, b) = tokio::try_join!(
        db.decide_comments(&owner, Action::Reject, &[1, 3], Some(&[2, 2])),
        db.decide_comments(&staff, Action::Spam, &[3, 1], Some(&[2, 2]))
    )?;
    assert!(matches!(
        (a, b),
        (Ok(_), Err(Refusal::Stale)) | (Err(Refusal::Stale), Ok(_))
    ));
    for ids in [[2, 1], [2, 999]] {
        assert_eq!(
            db.decide_comments(&staff, Action::Delete, &ids, Some(&[1, 1]))
                .await?
                .unwrap_err(),
            Refusal::Stale
        );
    }
    assert_eq!(db.trash_count().await?, 0);
    let list = db.admin_comments(&owner, None, "", 1, 10).await?.unwrap();
    assert_eq!(list.total, 3);
    assert_eq!(list.items[0].status, list.items[2].status);
    assert_eq!(list.items[0].version, 3);
    assert_eq!(list.items[1].version, 1);
    let deleted = db
        .decide_comments(&staff, Action::Delete, &[3, 1, 3, 999], None)
        .await?
        .unwrap();
    assert_eq!((deleted.processed, deleted.changed), (2, 2));
    let first = deleted.trash_ids[0];
    let later = deleted.trash_ids[1];
    assert!(first < later);
    assert_eq!(
        db.trash_items(Some(staff.id), Some(TrashKind::Comment), 1, 1)
            .await?[0]
            .comment_id,
        Some(1)
    );
    assert_eq!(db.my_comments(&owner, 1, 10).await?.total, 0);
    assert_eq!(
        db.empty_selection(Some(staff.id), Some(TrashKind::Comment), first)
            .await?,
        1
    );
    assert_eq!(db.trash_count().await?, 1);
    let (a, b) = tokio::try_join!(db.restore_trash(later), db.restore_trash(later))?;
    assert_ne!(a.is_some(), b.is_some());
    assert_eq!(db.my_comments(&owner, 1, 10).await?.total, 1);
    assert_eq!(db.trash_count().await?, 0);
    Ok(())
}

pub async fn author_only(url: &str) -> Result<()> {
    let (db, owner, staff) = seed(url).await?;
    let reader = db
        .create_user("reader", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    let note = ReadingTarget::Slug("one", None);
    let CommentWrite::Created(row) = db
        .create_comment(&reader, note, "My comment", Review::Automatic)
        .await?
    else {
        panic!("expected a new root");
    };
    let id = row.id;
    let mut revoked = reader.clone();
    revoked.session_version += 1;
    for actor in [&owner, &staff, &revoked] {
        assert_eq!(
            db.delete_own_comment(actor, id, Some(999)).await?,
            Err(Refusal::Missing)
        );
        let list = db
            .discussion_comments(note, 1, 10, Some(actor))
            .await?
            .unwrap();
        assert_eq!(list.items[0].own_version, None);
    }
    assert_eq!(
        db.delete_own_comment(&reader, 1, None).await?,
        Err(Refusal::Missing)
    );
    assert_eq!(
        db.delete_own_comment(&reader, id, Some(0)).await?,
        Err(Refusal::Invalid)
    );
    let updated = db
        .moderate_comment(
            &staff,
            id,
            Patch {
                is_pinned: Some(true),
                content: Some("Reviewed text".into()),
                ..Default::default()
            },
        )
        .await?
        .unwrap();
    assert_eq!(
        db.delete_own_comment(&reader, id, Some(1)).await?,
        Err(Refusal::Stale)
    );
    assert_eq!(db.trash_count().await?, 0);
    let list = db
        .discussion_comments(note, 1, 10, Some(&reader))
        .await?
        .unwrap();
    assert_eq!(list.items[0].own_version, Some(updated.version));
    let (a, b) = tokio::try_join!(
        db.delete_own_comment(&reader, id, Some(updated.version)),
        db.delete_own_comment(&reader, id, None)
    )?;
    assert!(matches!(
        (a, b),
        (Ok(()), Err(Refusal::Missing)) | (Err(Refusal::Missing), Ok(()))
    ));
    assert_eq!(db.trash_count().await?, 1);
    assert_eq!(db.account_stats(&reader).await?.unwrap().comments, 0);
    assert_eq!(db.account_stats(&owner).await?.unwrap().comments, 2);
    assert_eq!(db.approved_comments(note, 1, 10).await?.unwrap().total, 0);
    assert!(matches!(
        db.create_comment(&reader, note, "Again", Review::Automatic)
            .await?,
        CommentWrite::TooFrequent
    ));
    let bin = db.trash(1, 0).await?.remove(0);
    assert_eq!(bin.comment_id, Some(id));
    assert_eq!(bin.is_pinned, Some(true));
    assert_eq!(bin.author_name.as_deref(), Some("reader"));
    db.restore_trash(bin.id).await?.unwrap();
    let mine = db.my_comments(&reader, 1, 10).await?;
    let back = &mine.items[0];
    assert_eq!((back.id, back.version), (id, updated.version + 1));
    assert_eq!(back.content, updated.content);
    assert_eq!(back.created_at, row.created_at);
    assert_eq!(
        db.delete_own_comment(&reader, id, Some(updated.version))
            .await?,
        Err(Refusal::Stale)
    );
    Ok(())
}

pub async fn author_recycling(url: &str) -> Result<()> {
    let (db, owner, staff) = seed(url).await?;
    let note = ReadingTarget::Slug("one", None);
    let parent = db.trash_post("one", None).await?.unwrap();
    assert_eq!(
        db.delete_own_comment(&owner, 1, Some(1)).await?,
        Err(Refusal::Missing)
    );
    db.restore_trash(parent).await?.unwrap();
    assert_eq!(
        db.delete_own_comment(&owner, 1, Some(1)).await?,
        Err(Refusal::Stale)
    );
    assert!(db.withdraw("one", "base", None).await?);
    db.delete_own_comment(&owner, 1, None).await?.unwrap();
    let bin = db.trash(1, 0).await?.remove(0);
    assert_eq!(bin.status, Some(Status::Pending));
    let parent = db
        .trash_post("one", db.draft_version("one").await?)
        .await?
        .unwrap();
    db.publish("one", "Replacement", "Body").await?;
    assert!(
        db.restore_trash(bin.id)
            .await
            .unwrap_err()
            .is::<OriginalPostMissing>()
    );
    assert_eq!(db.approved_comments(note, 1, 20).await?.unwrap().total, 0);
    let replacement = db.trash_post("one", None).await?.unwrap();
    db.purge_trash(replacement).await?;
    db.restore_trash(parent).await?.unwrap();
    assert_eq!(db.my_comments(&owner, 1, 10).await?.total, 1);
    assert_eq!(db.my_comments(&staff, 1, 10).await?.total, 1);
    db.restore_trash(bin.id).await?.unwrap();
    assert!(db.approved_comments(note, 1, 20).await?.is_none());
    let mine = db.my_comments(&owner, 1, 10).await?;
    let back = mine.items.iter().find(|c| c.id == 1).unwrap();
    assert_eq!(back.status, "pending");
    assert!(back.post_slug.is_none() && back.post_title.is_none());
    assert_eq!(db.account_stats(&owner).await?.unwrap().comments, 2);
    Ok(())
}

pub async fn ownership(url: &str) -> Result<()> {
    let (db, owner, staff) = seed(url).await?;
    let note = ReadingTarget::Slug("one", None);
    let original = db
        .moderate_comment(
            &staff,
            1,
            Patch {
                status: Some(Status::Approved),
                is_pinned: Some(true),
                content: Some("Revised".into()),
                ..Default::default()
            },
        )
        .await?
        .unwrap();
    let bin = db
        .decide_comments(&staff, Action::Delete, &[1], Some(&[2]))
        .await?
        .unwrap()
        .trash_ids[0];
    assert_eq!(db.approved_comments(note, 1, 20).await?.unwrap().total, 0);
    let parent = db.trash_post("one", None).await?.unwrap();
    assert!(parent > bin);
    assert_eq!(db.trash_count_for(Some(staff.id)).await?, 1);
    assert!(!db.trash(10, 0).await?[1].can_restore);
    assert!(
        db.restore_trash_for(Some(staff.id), parent)
            .await?
            .is_none()
    );
    db.publish("one", "Replacement", "Body").await?;
    assert!(
        db.restore_trash(bin)
            .await
            .unwrap_err()
            .is::<OriginalPostMissing>()
    );
    assert_eq!(db.approved_comments(note, 1, 20).await?.unwrap().total, 0);
    let replacement = db.trash_post("one", None).await?.unwrap();
    assert!(db.purge_trash(replacement).await?);
    db.restore_trash(parent).await?;
    assert_eq!(
        db.admin_comments(&owner, None, "", 1, 20)
            .await?
            .unwrap()
            .total,
        2
    );
    assert_eq!(db.approved_comments(note, 1, 20).await?.unwrap().total, 0);
    drop(db);
    let db = Database::connect(url).await?;
    assert!(db.trash(10, 0).await?[0].can_restore);
    db.restore_trash_for(Some(staff.id), bin).await?;
    let restored = db
        .admin_comments(&owner, None, "Revised", 1, 10)
        .await?
        .unwrap()
        .items
        .remove(0);
    assert_eq!(
        (restored.id, restored.version, restored.status),
        (1, 3, Status::Approved)
    );
    assert!(restored.is_pinned);
    assert_eq!(restored.author_name, original.author_name);
    assert_eq!(restored.created_at, original.created_at);
    assert_eq!(restored.updated_at, original.updated_at);
    assert_eq!(db.approved_comments(note, 1, 20).await?.unwrap().total, 1);
    let ids = db
        .decide_comments(&staff, Action::Delete, &[1, 2], None)
        .await?
        .unwrap()
        .trash_ids;
    let parent = db.trash_post("one", None).await?.unwrap();
    assert!(db.purge_trash(ids[0]).await?);
    assert_eq!(
        db.empty_selection(None, Some(TrashKind::Post), parent)
            .await?,
        1
    );
    db.publish("one", "Replacement", "Body").await?;
    assert!(
        db.restore_trash(ids[1])
            .await
            .unwrap_err()
            .is::<OriginalPostMissing>()
    );
    assert!(db.purge_trash(ids[1]).await?);
    assert_eq!(db.trash_count().await?, 0);
    assert_eq!(
        db.admin_comments(&owner, None, "", 1, 10)
            .await?
            .unwrap()
            .total,
        1
    );
    Ok(())
}

pub fn fixture(pg: bool) -> String {
    format!(
        "{} DROP INDEX comments_thread; {} UPDATE comments SET is_pinned=TRUE,version=7;
      CREATE INDEX comment_trash_expiry ON posts(title);",
        super::moderation::fixture(pg),
        include_str!("../../migrations/0021_comment_moderation.sql")
    )
}

pub async fn fail(url: &str) {
    assert!(
        Database::connect(url)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("migration 22")
    );
}

pub async fn retry(url: &str) -> Result<i64> {
    let db = Database::connect(url).await?;
    let owner = db.user(1).await?.unwrap();
    let row = db
        .admin_comments(&owner, None, "", 1, 10)
        .await?
        .unwrap()
        .items
        .remove(0);
    assert!(row.is_pinned);
    assert_eq!((row.version, row.content.as_str()), (7, "preserved"));
    let bin = db
        .decide_comments(&owner, Action::Delete, &[row.id], Some(&[7]))
        .await?
        .unwrap()
        .trash_ids[0];
    drop(db);
    assert_eq!(Database::connect(url).await?.trash_count().await?, 1);
    Ok(bin)
}

pub async fn expired(url: &str, id: i64) -> Result<()> {
    let db = Database::connect(url).await?;
    assert_eq!(db.trash_count().await?, 0);
    assert!(db.restore_trash(id).await?.is_none());
    assert!(!db.purge_trash(id).await?);
    assert_eq!(db.empty_trash(id).await?, 0);
    assert_eq!(db.prune_trash().await?, 1);
    assert_eq!(db.prune_trash().await?, 0);
    Ok(())
}
