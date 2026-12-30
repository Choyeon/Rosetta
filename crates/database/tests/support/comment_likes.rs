use super::threads::{self, site, submit};
use anyhow::Result;
use rosetta_database::{
    Database, ReadingTarget,
    moderation::{Action, Patch, Status},
};

const POST: ReadingTarget = ReadingTarget::Slug("one", None);

pub async fn counters(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let root = submit(&db, &author, None, "Root").await?;
    let child = submit(&db, &member, Some(root), "Reply").await?;
    let stats = db.account_stats(&author).await?;
    let other = Database::connect(url).await?;
    assert_eq!(db.like_comment(0, None).await?, None);
    assert_eq!(db.like_comment(root, Some("two")).await?, None);
    for n in 0..10 {
        let (a, b, c) = tokio::try_join!(
            db.like_comment(root, None),
            other.like_comment(root, Some("one")),
            db.like_comment(root, None)
        )?;
        let mut counts = [a.unwrap(), b.unwrap(), c.unwrap()];
        counts.sort_unstable();
        assert_eq!(counts, [3 * n + 1, 3 * n + 2, 3 * n + 3]);
    }
    assert_eq!(db.account_stats(&author).await?, stats);
    assert_eq!(
        db.my_comments(&author, 1, 10).await?.items[0].likes_count,
        30
    );
    let entry = db
        .admin_comments(&staff, None, "Root", 1, 10)
        .await?
        .unwrap()
        .items
        .remove(0);
    assert_eq!(
        (entry.version, entry.updated_at, entry.likes_count),
        (1, None, 30)
    );
    for status in [Status::Pending, Status::Rejected, Status::Spam] {
        let row = db
            .moderate_comment(
                &staff,
                root,
                Patch {
                    status: Some(status),
                    ..Patch::default()
                },
            )
            .await?
            .unwrap();
        assert_eq!(row.likes_count, 30);
        assert_eq!(other.like_comment(root, None).await?, None);
    }
    // The reply API can return an approved child of a moderated parent.
    assert_eq!(db.like_comment(child, None).await?, Some(1));
    db.decide_comments(&staff, Action::Approve, &[root], None)
        .await?
        .unwrap();
    let list = db.approved_comments(POST, 1, 10).await?.unwrap();
    assert_eq!(list.items[0].likes_count, 30);
    assert_eq!(list.items[0].replies[0].likes_count, 1);
    let (head, replies) = db
        .discussion_thread("one", root, 1, 10, None)
        .await?
        .unwrap();
    assert_eq!((head.likes_count, replies.items[0].likes_count), (30, 1));
    db.withdraw("one", "base", None).await?;
    for id in [root, child] {
        assert_eq!(db.like_comment(id, None).await?, None);
    }
    Ok(())
}

pub async fn recycling(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let root = submit(&db, &author, None, "Root").await?;
    let child = submit(&db, &member, Some(root), "Child").await?;
    let other = Database::connect(url).await?;
    assert_eq!(db.like_comment(root, None).await?, Some(1));
    assert_eq!(db.like_comment(child, None).await?, Some(1));
    let (liked, deleted) = tokio::try_join!(
        other.like_comment(child, None),
        db.delete_own_comment(&member, child, Some(1))
    )?;
    deleted.unwrap();
    let expected = liked.unwrap_or(1);
    let snapshot = db.trash(1, 0).await?.remove(0);
    assert_eq!(db.like_comment(child, None).await?, None);
    let post = db.trash_post("one", None).await?.unwrap();
    db.publish("one", "Replacement", "Body").await?;
    assert_eq!(db.like_comment(root, Some("one")).await?, None);
    assert!(db.restore_trash(snapshot.id).await.is_err());
    let replacement = db.trash_post("one", None).await?.unwrap();
    db.purge_trash(replacement).await?;
    db.restore_trash(post).await?.unwrap();
    db.restore_trash(snapshot.id).await?.unwrap();
    assert_eq!(db.like_comment(child, None).await?, Some(expected + 1));
    let bins = db
        .decide_comments(&staff, Action::Delete, &[root, child], None)
        .await?
        .unwrap()
        .trash_ids;
    for id in bins {
        db.restore_trash(id).await?.unwrap();
    }
    drop(db);
    drop(other);
    let db = Database::connect(url).await?;
    let list = db.approved_comments(POST, 1, 10).await?.unwrap();
    assert_eq!(list.items[0].likes_count, 1);
    assert_eq!(list.items[0].replies[0].likes_count, expected + 1);
    Ok(())
}

pub fn fixture(pg: bool) -> String {
    // Fail the marker update after both ALTERs. Neither counter may escape rollback.
    format!("{} DROP INDEX comments_roots; {}
        DROP TABLE rosetta_rust_schema;
        CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY CHECK(id=1), version INTEGER NOT NULL CHECK(version=23));
        INSERT INTO rosetta_rust_schema VALUES(1,23);",
        threads::fixture(pg),include_str!("../../migrations/0023_comment_replies.sql"))
}

pub const REPAIR:&str="DROP TABLE rosetta_rust_schema;
    CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY CHECK(id=1), version INTEGER NOT NULL CHECK(version>0));
    INSERT INTO rosetta_rust_schema VALUES(1,23);";

pub async fn fail(url: &str) {
    assert!(
        Database::connect(url)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("migration 24")
    );
}

pub async fn retry(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let owner = db.user(1).await?.unwrap();
    let row = db
        .admin_comments(&owner, None, "", 1, 10)
        .await?
        .unwrap()
        .items
        .remove(0);
    assert_eq!(
        (row.version, row.likes_count, row.status),
        (7, 0, Status::Pending)
    );
    db.decide_comments(&owner, Action::Approve, &[row.id], None)
        .await?
        .unwrap();
    assert_eq!(db.like_comment(row.id, None).await?, Some(1));
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(db.like_comment(row.id, None).await?, Some(2));
    Ok(())
}
