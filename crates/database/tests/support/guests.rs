use super::{reports, threads::site};
use anyhow::Result;
use rosetta_database::{
    AuthorKey, CommentWrite, Database, Guest, ReadingTarget, Review,
    moderation::Action,
    reactions::Surface,
    reports::{Input, Reason},
};

async fn write(db: &Database, peer: [u8; 4], parent: Option<i64>) -> Result<CommentWrite> {
    let writer = db
        .comment_writer(None, ReadingTarget::Slug("one", None))
        .await?
        .unwrap();
    let guest = Guest {
        name: "Guest",
        ip: peer.into(),
        email: Some("guest@example.test"),
        website: Some("https://example.test/"),
        github: Some("fixture"),
        qq: Some("12345"),
        avatar_source: "auto",
    };
    writer
        .submit(Some(guest), parent, "Test", Review::Automatic)
        .await
}

pub async fn lifecycle(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let ip = [192, 0, 2, 5];
    let (a, b) = tokio::try_join!(write(&db, ip, None), write(&db, [192, 0, 2, 6], None))?;
    let root = match (a, b) {
        (CommentWrite::TooFrequent, CommentWrite::Created(row))
        | (CommentWrite::Created(row), CommentWrite::TooFrequent) => row,
        _ => panic!("duplicate guest posting"),
    };
    assert!(root.is_guest && root.own_version.is_none());
    let CommentWrite::Created(child) = write(&db, [198, 51, 100, 7], Some(root.id)).await? else {
        panic!()
    };
    let account = super::threads::submit(&db, &member, Some(root.id), "Member reply").await?;
    let profile = db.author(AuthorKey::Id(member.id), None).await?.unwrap();
    assert_eq!(
        db.author_comments(&profile, 1, 10).await?.items[0].id,
        account
    );
    assert_eq!(db.author_engagement(&profile).await?, (1, 0));
    let report = db
        .report_comment(
            child.id,
            None,
            ip.into(),
            Input {
                reason: Reason::Other,
                detail: None,
            },
            Surface::Api,
        )
        .await?
        .unwrap();
    let bin = db
        .decide_comments(&staff, Action::Delete, &[child.id], None)
        .await?
        .unwrap()
        .trash_ids[0];
    assert!(matches!(
        write(&db, [198, 51, 100, 8], None).await?,
        CommentWrite::TooFrequent
    ));
    db.restore_trash(bin).await?.unwrap();
    let version = db.article_head("one").await?.unwrap().generation;
    assert!(
        !db.set_comments_allowed(&author, "one", version, false)
            .await?
    );
    assert!(
        db.set_comments_allowed(&staff, "one", version, false)
            .await?
    );
    assert!(matches!(write(&db, ip, None).await?, CommentWrite::Closed));
    let post = db.trash_post("one", None).await?.unwrap();
    assert_eq!(db.author_engagement(&profile).await?, (0, 0));
    assert_eq!(db.author_comments(&profile, 1, 10).await?.total, 0);
    db.restore_trash(post).await?.unwrap();
    drop(db);
    let db = Database::connect(url).await?;
    assert!(!db.article_head("one").await?.unwrap().allow_comments);
    assert!(
        !db.set_comments_allowed(&staff, "one", version, true)
            .await?
    );
    let tree = db
        .public_comment_tree(ReadingTarget::Slug("one", None))
        .await?
        .unwrap();
    assert_eq!(tree[0].author_name, "Guest");
    let reply = tree[0].replies.iter().find(|r| r.id == child.id).unwrap();
    assert!(reply.is_guest);
    assert_eq!(
        reply.author_website.as_deref(),
        Some("https://example.test/")
    );
    assert_eq!(
        db.comment_reports(&staff, None, 1, 10)
            .await?
            .unwrap()
            .list
            .items[0]
            .id,
        report.id
    );
    assert_eq!(db.author_engagement(&profile).await?, (1, 0));
    Ok(())
}

pub fn fixture(pg: bool) -> String {
    let migration = if pg {
        include_str!("../../migrations/postgres/0026_comment_reports.sql")
    } else {
        include_str!("../../migrations/sqlite/0026_comment_reports.sql")
    };
    format!("{} {} {migration}
        DROP TABLE rosetta_rust_schema;
        CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY CHECK(id=1),version INTEGER NOT NULL CHECK(version=26));
        INSERT INTO rosetta_rust_schema VALUES(1,26);",reports::fixture(pg),reports::REPAIR)
}
pub const REPAIR:&str="DROP TABLE rosetta_rust_schema;
    CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY CHECK(id=1),version INTEGER NOT NULL CHECK(version>0));
    INSERT INTO rosetta_rust_schema VALUES(1,26);";
pub const DRIFT: &str = "DROP INDEX comment_trash_guest;";
pub async fn fail(url: &str) {
    assert!(
        Database::connect(url)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("migration 27")
    );
}
