use anyhow::Result;
use rosetta_database::{
    CommentWrite, Database, ReadingTarget, Review, Role,
    moderation::{Patch, Refusal, Status},
};

pub async fn review(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Site", "owner", "fixture").await?;
    let owner = db.user(1).await?.unwrap();
    let admin = db
        .create_user("moderator", "fixture", Role::Admin, true)
        .await?
        .unwrap();
    let editor = db
        .create_user("reader", "fixture", Role::Editor, true)
        .await?
        .unwrap();
    db.publish("note", "Test", "Body").await?;
    let note = ReadingTarget::Slug("note", None);
    let CommentWrite::Created(first) = db
        .create_comment(&editor, note, "Old 100%_!", Review::Required)
        .await?
    else {
        panic!("missing root")
    };
    let id = first.id;
    let decide = |status| Patch {
        status: Some(status),
        version: Some(1),
        ..Default::default()
    };
    assert!(db.admin_comments(&editor, None, "", 1, 10).await?.is_none());
    assert_eq!(
        db.moderate_comment(&editor, id, decide(Status::Approved))
            .await?
            .unwrap_err(),
        Refusal::Denied
    );
    let mut stale = admin.clone();
    stale.session_version += 1;
    assert!(db.admin_comments(&stale, None, "", 1, 10).await?.is_none());
    assert_eq!(
        db.moderate_comment(&stale, id, decide(Status::Approved))
            .await?
            .unwrap_err(),
        Refusal::Denied
    );
    let list = db
        .admin_comments(&admin, Some(Status::Pending), "100%_!", 1, 10)
        .await?
        .unwrap();
    assert_eq!(list.total, 1);
    let row = &list.items[0];
    assert_eq!(
        (row.id, row.version, row.visible, row.staff),
        (id, 1, true, Some(false))
    );
    assert_eq!(row.username.as_deref(), Some("reader"));
    let (a, b) = tokio::try_join!(
        db.moderate_comment(&owner, id, decide(Status::Approved)),
        db.moderate_comment(&admin, id, decide(Status::Spam)),
    )?;
    let winner = match (a, b) {
        (Ok(row), Err(Refusal::Stale)) | (Err(Refusal::Stale), Ok(row)) => row,
        _ => panic!("exactly one reviewer should win"),
    };
    assert_eq!(winner.version, 2);
    assert_eq!(
        db.my_comments(&editor, 1, 20).await?.items[0].status,
        winner.status.key()
    );
    assert_eq!(
        db.approved_comments(note, 1, 20).await?.unwrap().total,
        i64::from(winner.status == Status::Approved)
    );
    db.create_comment(&owner, note, "Second", Review::Automatic)
        .await?;
    let patch = || Patch {
        active: Some(true),
        is_pinned: Some(true),
        content: Some("New text".into()),
        ..Default::default()
    };
    let saved = db.moderate_comment(&admin, id, patch()).await?.unwrap();
    assert_eq!(saved.version, 3);
    assert_eq!(
        db.moderate_comment(&owner, id, patch())
            .await?
            .unwrap()
            .version,
        3
    );
    let page = db.approved_comments(note, 1, 1).await?.unwrap();
    assert_eq!((page.total, page.items[0].id), (2, id));
    assert!(page.items[0].is_pinned);
    assert_ne!(
        db.approved_comments(note, 2, 1).await?.unwrap().items[0].id,
        id
    );
    assert_eq!(
        db.admin_comments(&owner, None, "%", 1, 1)
            .await?
            .unwrap()
            .total,
        0
    );
    assert_eq!(
        db.admin_comments(&owner, Some(Status::Approved), "REAder", 2, 1)
            .await?
            .unwrap()
            .total,
        1
    );
    let bin = db.trash_post("note", None).await?.unwrap();
    assert_eq!(
        db.admin_comments(&owner, None, "", 1, 10)
            .await?
            .unwrap()
            .total,
        0
    );
    assert_eq!(
        db.moderate_comment(&owner, id, patch()).await?.unwrap_err(),
        Refusal::Missing
    );
    db.restore_trash(bin).await?;
    let expired = Patch {
        version: Some(3),
        ..decide(Status::Spam)
    };
    assert_eq!(
        db.moderate_comment(&owner, id, expired).await?.unwrap_err(),
        Refusal::Stale
    );
    drop(db);
    let db = Database::connect(url).await?;
    let rows = db.admin_comments(&admin, None, "new", 1, 1).await?.unwrap();
    let row = &rows.items[0];
    assert!(row.is_pinned && row.updated_at.is_some());
    assert_eq!((row.id, row.version, row.status), (id, 4, Status::Approved));
    Ok(())
}

pub fn fixture(pg: bool) -> String {
    let sql = if pg {
        include_str!("../../migrations/postgres/0020_comments.sql")
    } else {
        include_str!("../../migrations/sqlite/0020_comments.sql")
    };
    format!("{} DROP INDEX comments_trash; {sql}
      INSERT INTO comments(user_id,post_id,author_name,content,status,created_at)
      SELECT 1,id,'reader','preserved','pending','2001-01-01T00:00:00Z' FROM posts WHERE slug='past';
      CREATE INDEX comments_thread ON posts(title);",super::comments::fixture(pg))
}

pub async fn fail(url: &str) {
    assert!(
        Database::connect(url)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("migration 21")
    );
}

pub async fn retry(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let owner = db.user(1).await?.unwrap();
    let list = db
        .admin_comments(&owner, Some(Status::Pending), "", 1, 10)
        .await?
        .unwrap();
    let item = &list.items[0];
    assert_eq!(item.content, "preserved");
    assert_eq!(item.version, 1);
    assert!(!item.is_pinned && item.updated_at.is_none());
    drop(db);
    Database::connect(url).await?;
    Ok(())
}
