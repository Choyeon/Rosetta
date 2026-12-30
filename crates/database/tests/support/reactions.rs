use super::{
    comment_likes,
    threads::{site, submit},
};
use anyhow::Result;
use rosetta_database::{
    Database,
    moderation::{Action, Patch, Status},
    reactions::{
        Surface::{Api, Discussion},
        Totals, valid_emoji,
    },
};

pub async fn ownership(url: &str) -> Result<()> {
    let (db, owner, author, member) = site(url).await?;
    let id = submit(&db, &author, None, "Root").await?;
    let other = Database::connect(url).await?;
    assert_eq!(db.comment_reactions(99, None).await?, None);
    assert_eq!(
        db.comment_reactions(id, None).await?,
        Some(Totals {
            comment_id: id,
            total: 0,
            reactions: vec![]
        })
    );
    let (a, b, c) = tokio::try_join!(
        db.add_comment_reaction(id, &member, "❤️", Api),
        other.add_comment_reaction(id, &member, "❤️", Api),
        db.add_comment_reaction(id, &member, "❤️", Api)
    )?;
    assert_eq!(a, b);
    assert_eq!(a, c);
    let first = a.unwrap();
    assert_eq!((first.comment_id, first.user_id), (id, member.id));
    assert!(!db.remove_comment_reaction(id, &owner, "❤️").await?);
    for value in [
        "👍",
        "🎉",
        "😄",
        "😢",
        "😡",
        "👨‍👩‍👧",
        "❤",
        "a&b",
        "🫶",
        "12345678901234567890",
    ] {
        assert!(
            other
                .add_comment_reaction(id, &member, value, Api)
                .await?
                .is_some()
        );
    }
    for invalid in ["", " ", ".", "..", "123456789012345678901", "<b>", "a\n"] {
        assert!(!valid_emoji(invalid));
    }
    db.add_comment_reaction(id, &author, "❤️", Api)
        .await?
        .unwrap();
    let mut revoked = member.clone();
    revoked.session_version += 1;
    for (reader, n) in [
        (None, 0),
        (Some(&member), 11),
        (Some(&author), 1),
        (Some(&owner), 0),
        (Some(&revoked), 0),
    ] {
        let summary = db.comment_reactions(id, reader).await?.unwrap();
        assert_eq!((summary.total, summary.reactions.len()), (12, 11));
        assert_eq!(summary.reactions.iter().filter(|r| r.reacted).count(), n);
        assert_eq!(
            summary
                .reactions
                .iter()
                .find(|r| r.emoji == "❤️")
                .unwrap()
                .count,
            2
        );
    }
    assert!(
        db.add_comment_reaction(id, &revoked, "🔥", Api)
            .await?
            .is_none()
    );
    assert!(!db.remove_comment_reaction(id, &revoked, "❤️").await?);
    let (a, b) = tokio::try_join!(
        other.remove_comment_reaction(id, &member, "❤️"),
        db.remove_comment_reaction(id, &member, "❤️")
    )?;
    assert_ne!(a, b);
    assert_eq!(db.comment_reactions(id, None).await?.unwrap().total, 11);
    let list = db
        .admin_comments(&owner, None, "Root", 1, 10)
        .await?
        .unwrap();
    let row = &list.items[0];
    assert_eq!(
        (row.likes_count, row.version, &row.updated_at),
        (0, 1, &None)
    );
    Ok(())
}

pub async fn visibility(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let root = submit(&db, &author, None, "Root").await?;
    let child = submit(&db, &member, Some(root), "Child").await?;
    let generation = db.article_head("one").await?.unwrap().generation;
    let form = Discussion {
        slug: "one",
        generation,
    };
    for surface in [
        Discussion {
            slug: "two",
            generation,
        },
        Discussion {
            slug: "one",
            generation: generation + 1,
        },
    ] {
        assert!(
            db.add_comment_reaction(root, &member, "👍", surface)
                .await?
                .is_none()
        );
    }
    db.add_comment_reaction(child, &member, "👍", form)
        .await?
        .unwrap();
    for status in [Status::Pending, Status::Rejected, Status::Spam] {
        db.moderate_comment(
            &staff,
            root,
            Patch {
                status: Some(status),
                ..Patch::default()
            },
        )
        .await?
        .unwrap();
        db.add_comment_reaction(root, &member, "😄", Api)
            .await?
            .unwrap();
        assert_eq!(db.comment_reactions(root, None).await?.unwrap().total, 1);
        assert!(
            db.add_comment_reaction(root, &member, "🎉", form)
                .await?
                .is_none()
        );
        assert_eq!(db.comment_reactions(child, None).await?.unwrap().total, 1);
    }
    db.withdraw("one", "base", None).await?;
    for id in [root, child] {
        assert!(db.comment_reactions(id, None).await?.is_none());
        assert!(db.comment_reactions(id, Some(&member)).await?.is_none());
        assert!(
            db.add_comment_reaction(id, &member, "👍", Api)
                .await?
                .is_none()
        );
        for privileged in [&author, &staff] {
            assert!(db.comment_reactions(id, Some(privileged)).await?.is_some());
            db.add_comment_reaction(id, privileged, "🎉", Api)
                .await?
                .unwrap();
            assert!(
                db.add_comment_reaction(id, privileged, "👍", form)
                    .await?
                    .is_none()
            );
        }
    }
    assert!(db.remove_comment_reaction(child, &member, "👍").await?);
    assert!(!db.remove_comment_reaction(child, &member, "👍").await?);
    Ok(())
}

pub async fn recycling(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let root = submit(&db, &author, None, "Root").await?;
    let child = submit(&db, &member, Some(root), "Child").await?;
    let first = db
        .add_comment_reaction(child, &member, "❤️", Api)
        .await?
        .unwrap();
    db.add_comment_reaction(root, &author, "❤️", Api)
        .await?
        .unwrap();
    db.add_comment_reaction(child, &author, "👍", Api)
        .await?
        .unwrap();
    let other = Database::connect(url).await?;
    let (receipt, removed) = tokio::try_join!(
        other.add_comment_reaction(child, &staff, "🔥", Api),
        db.delete_own_comment(&member, child, Some(1))
    )?;
    removed.unwrap();
    let snapshot = db.trash(1, 0).await?.remove(0);
    assert!(db.comment_reactions(child, Some(&staff)).await?.is_none());
    assert!(
        db.add_comment_reaction(child, &member, "❤️", Api)
            .await?
            .is_none()
    );
    assert!(!db.remove_comment_reaction(child, &author, "❤️").await?);
    assert!(db.remove_comment_reaction(child, &author, "👍").await?);
    let post = db.trash_post("one", None).await?.unwrap();
    db.publish("one", "Replacement", "Body").await?;
    assert!(db.comment_reactions(root, Some(&staff)).await?.is_none());
    assert!(
        db.add_comment_reaction(root, &staff, "❤️", Api)
            .await?
            .is_none()
    );
    assert!(db.restore_trash(snapshot.id).await.is_err());
    let replacement = db.trash_post("one", None).await?.unwrap();
    db.purge_trash(replacement).await?;
    db.restore_trash(post).await?.unwrap();
    db.restore_trash(snapshot.id).await?.unwrap();
    let total = 1 + i64::from(receipt.is_some());
    assert_eq!(
        db.comment_reactions(child, None).await?.unwrap().total,
        total
    );
    let bins = db
        .decide_comments(&staff, Action::Delete, &[root, child], None)
        .await?
        .unwrap()
        .trash_ids;
    for id in bins {
        db.restore_trash(id).await?.unwrap();
    }
    drop(other);
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(
        db.add_comment_reaction(child, &member, "❤️", Api)
            .await?
            .unwrap(),
        first
    );
    assert_eq!(db.comment_reactions(root, None).await?.unwrap().total, 1);
    assert_eq!(
        db.comment_reactions(child, None).await?.unwrap().total,
        total
    );
    db.delete_own_comment(&author, root, None).await?.unwrap();
    db.purge_trash(db.trash(1, 0).await?.remove(0).id).await?;
    assert!(!db.remove_comment_reaction(root, &author, "❤️").await?);
    assert_eq!(
        db.comment_reactions(child, None).await?.unwrap().total,
        total
    );
    db.purge_trash(db.trash_post("one", None).await?.unwrap())
        .await?;
    assert!(!db.remove_comment_reaction(child, &member, "❤️").await?);
    Ok(())
}

pub fn fixture(pg: bool) -> String {
    format!("{} {} {}
        DROP TABLE rosetta_rust_schema;
        CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY CHECK(id=1), version INTEGER NOT NULL CHECK(version=24));
        INSERT INTO rosetta_rust_schema VALUES(1,24);",
        comment_likes::fixture(pg),comment_likes::REPAIR,include_str!("../../migrations/0024_comment_likes.sql"))
}

pub const REPAIR:&str="DROP TABLE rosetta_rust_schema;
    CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY CHECK(id=1), version INTEGER NOT NULL CHECK(version>0));
    INSERT INTO rosetta_rust_schema VALUES(1,24);";
pub const DRIFT: &str = "DROP INDEX reactions_live;
    CREATE INDEX reactions_live ON comment_reactions(comment_id,user_id,emoji);";

pub async fn fail(url: &str) {
    assert!(
        Database::connect(url)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("migration 25")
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
    assert_eq!(db.comment_reactions(row.id, None).await?.unwrap().total, 0);
    let receipt = db
        .add_comment_reaction(row.id, &owner, "👍", Api)
        .await?
        .unwrap();
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(
        db.add_comment_reaction(row.id, &owner, "👍", Api)
            .await?
            .unwrap(),
        receipt
    );
    Ok(())
}
