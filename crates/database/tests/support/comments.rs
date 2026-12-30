use anyhow::Result;
use rosetta_database::{
    AccountStats, CommentWrite, Database, LikeAction, ReadingTarget, Review, Role,
};

pub async fn lifecycle(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Site", "owner", "fixture").await?;
    let owner = db.user(1).await?.unwrap();
    let mut reader = db
        .create_user("reader", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    db.publish("note", "Original", "Article").await?;
    db.publish("second", "Another", "Article").await?;
    let note = ReadingTarget::Slug("note", None);
    let generation = db.article_head("note").await?.unwrap().generation;
    let original = ReadingTarget::Slug("note", Some(generation));
    let pending = Review::Required;
    let auto = Review::Automatic;
    let write = |text| db.create_comment(&reader, note, text, pending);
    let (a, b) = tokio::try_join!(write("First"), write("Second"))?;
    let item = match (a, b) {
        (CommentWrite::Created(row), CommentWrite::TooFrequent)
        | (CommentWrite::TooFrequent, CommentWrite::Created(row)) => row,
        _ => panic!("expected one committed comment and one rate limit"),
    };
    assert_eq!(item.status, "pending");
    assert_eq!(item.author_name, "reader");
    assert_eq!(db.approved_comments(note, 1, 20).await?.unwrap().total, 0);
    let post = ReadingTarget::Id(item.post_id);
    assert!(matches!(
        db.create_comment(&owner, post, "  visible  ", auto).await?,
        CommentWrite::Created(_)
    ));
    let second = ReadingTarget::Slug("second", None);
    assert!(matches!(
        db.create_comment(&reader, second, "another", auto).await?,
        CommentWrite::Created(_)
    ));
    let visible = db.approved_comments(note, 1, 20).await?.unwrap();
    assert_eq!(visible.total, 1);
    assert_eq!(visible.items[0].content, "visible");
    let list = db.my_comments(&reader, 2, 1).await?;
    assert_eq!((list.total, list.total_pages), (2, 2));
    assert_eq!(list.items[0].id, item.id);
    assert!(!list.items[0].active);
    assert!(
        db.my_comments(&reader, i64::MAX, 100)
            .await?
            .items
            .is_empty()
    );
    assert!(db.my_comments(&reader, 0, 1).await.is_err());
    assert!(db.approved_comments(note, 1, 101).await.is_err());
    for u in [&owner, &reader] {
        db.change_like(u, note, LikeAction::Set(true))
            .await?
            .unwrap();
    }
    db.change_like(&reader, second, LikeAction::Set(true))
        .await?
        .unwrap();
    assert!(db.withdraw("note", "base", None).await?);
    assert!(matches!(
        db.create_comment(&reader, post, "hidden", auto).await?,
        CommentWrite::Missing
    ));
    assert!(db.approved_comments(note, 1, 20).await?.is_none());
    let withdrawn = db.my_comments(&owner, 1, 20).await?;
    assert_eq!(withdrawn.total, 1);
    assert!(withdrawn.items[0].post_slug.is_none() && withdrawn.items[0].post_title.is_none());
    let full = AccountStats {
        posts: 2,
        comments: 1,
        likes: 3,
    };
    assert_eq!(db.account_stats(&owner).await?.unwrap(), full);
    assert_eq!(
        db.account_stats(&reader).await?.unwrap(),
        AccountStats {
            posts: 0,
            comments: 2,
            likes: 0
        }
    );
    let bin = db
        .trash_post("note", db.draft_version("note").await?)
        .await?
        .unwrap();
    assert_eq!(
        db.account_stats(&owner).await?.unwrap(),
        AccountStats {
            posts: 1,
            comments: 0,
            likes: 1
        }
    );
    assert_eq!(db.my_comments(&reader, 1, 20).await?.total, 1);
    assert!(db.publish("note", "Replacement", "New body").await?);
    assert!(matches!(
        db.create_comment(&owner, original, "outdated", auto)
            .await?,
        CommentWrite::Missing
    ));
    assert_eq!(db.approved_comments(note, 1, 20).await?.unwrap().total, 0);
    assert!(matches!(
        db.create_comment(&reader, note, "fresh", auto).await?,
        CommentWrite::Created(_)
    ));
    let replacement = db.trash_post("note", None).await?.unwrap();
    assert!(db.purge_trash(replacement).await?);
    db.restore_trash(bin).await?;
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(db.account_stats(&owner).await?.unwrap(), full);
    assert_eq!(db.my_comments(&reader, 2, 1).await?.items[0].id, item.id);
    reader.session_version += 1;
    assert!(db.account_stats(&reader).await?.is_none());
    assert_eq!(db.my_comments(&reader, 1, 10).await?.total, 0);
    assert!(matches!(
        db.create_comment(&reader, second, "stale", auto).await?,
        CommentWrite::Missing
    ));
    Ok(())
}

pub fn fixture(pg: bool) -> String {
    let sql = if pg {
        include_str!("../../migrations/postgres/0019_post_creation.sql")
    } else {
        include_str!("../../migrations/sqlite/0019_post_creation.sql")
    };
    format!(
        "{} DROP INDEX drafts_owner; {sql} CREATE INDEX comments_trash ON posts(title);",
        super::my_posts::fixture(pg)
    )
}

pub async fn fail(url: &str) {
    let e = Database::connect(url).await.err().unwrap();
    assert!(e.to_string().contains("migration 20"));
}

pub async fn retry(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let owner = db.user(1).await?.unwrap();
    let initial = db.account_stats(&owner).await?.unwrap();
    assert_eq!((initial.posts, initial.comments), (3, 0));
    assert!(matches!(
        db.create_comment(
            &owner,
            ReadingTarget::Slug("past", None),
            "persisted",
            Review::Automatic
        )
        .await?,
        CommentWrite::Created(_)
    ));
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(
        db.my_comments(&owner, 1, 10).await?.items[0].content,
        "persisted"
    );
    Ok(())
}
