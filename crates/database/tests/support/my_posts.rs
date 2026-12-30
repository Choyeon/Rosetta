use anyhow::Result;
use rosetta_database::{Database, DraftInput, Kind, MyPostStatus, Role, Term};

pub async fn lifecycle(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Site", "owner", "fixture").await?;
    let owner = db.user(1).await?.unwrap();
    let mut author = db
        .create_user("writer", "fixture", Role::Admin, true)
        .await?
        .unwrap();
    db.create_term(
        Kind::Category,
        &Term {
            slug: "field".into(),
            name: "田".into(),
            ..Term::default()
        },
    )
    .await?;
    db.publish("other", "Other", "Body").await?;
    let mut draft = DraftInput {
        slug: "work",
        title: "Private",
        body: "Unlisted",
        category: Some("field"),
        tags: &[],
        base_version: None,
    };
    let v = db
        .save_draft_as(author.id, draft.clone(), None)
        .await?
        .unwrap();
    let first = db.my_posts(&author, 1, 1).await?;
    let initial = &first.items[0];
    let created = &initial.created_at;
    assert_eq!(initial.status, MyPostStatus::Draft);
    assert_eq!(initial.category.as_ref().unwrap().slug, "field");
    assert!(initial.post_id.is_none() && initial.published_at.is_none());
    assert_eq!(db.my_posts(&owner, 1, 10).await?.total, 1);
    let v = db
        .save_draft_as(owner.id, draft.clone(), Some(v))
        .await?
        .unwrap();
    let at = "2099-08-31T12:00:00.000000000Z";
    let v = db.schedule_draft("work", v, Some(at)).await?.unwrap();
    let saved = db.my_posts(&author, 1, 1).await?;
    assert_eq!(saved.items[0].created_at, *created);
    assert_eq!(saved.items[0].status, MyPostStatus::Scheduled);
    assert_eq!(saved.items[0].scheduled_at.as_deref(), Some(at));
    draft.title = "Release";
    assert!(db.publish_draft(draft.clone(), v).await?);
    draft.title = "New private title";
    draft.base_version = Some("base");
    draft.category = None;
    let edit = db
        .save_draft_as(owner.id, draft.clone(), None)
        .await?
        .unwrap();
    let live = db.my_posts(&author, 1, 10).await?;
    assert_eq!(live.total, 1);
    assert_eq!(live.items[0].status, MyPostStatus::Published);
    assert_eq!(live.items[0].title, "Release");
    assert!(live.items[0].has_draft && live.items[0].category.is_some());
    assert_eq!(live.items[0].created_at, *created);
    assert!(db.withdraw("work", "base", Some(edit)).await?);
    let withdrawn = db.my_posts(&author, 1, 10).await?;
    assert_eq!(withdrawn.items[0].status, MyPostStatus::Withdrawn);
    let deleted = db
        .trash_post("work", db.draft_version("work").await?)
        .await?
        .unwrap();
    assert!(db.publish("work", "Replacement", "Text").await?);
    let empty = db.my_posts(&author, 1, 10).await?;
    assert_eq!((empty.total, empty.total_pages), (0, 0));
    assert_eq!(db.my_posts(&owner, 1, 10).await?.total, 2);
    db.trash_post("work", None).await?;
    db.restore_trash(deleted).await?;
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(
        db.my_posts(&author, 1, 1).await?.items[0].created_at,
        *created
    );
    let mut future = draft;
    future.slug = "future";
    future.base_version = None;
    let v = db
        .save_draft_as(author.id, future.clone(), None)
        .await?
        .unwrap();
    assert!(db.publish_draft_at(future, v, Some(at)).await?);
    let both = db.my_posts(&author, 1, 10).await?;
    let timed = both.items.iter().find(|r| r.slug == "future").unwrap();
    assert_eq!(timed.status, MyPostStatus::Scheduled);
    assert!(
        timed
            .published_at
            .as_ref()
            .unwrap()
            .starts_with("2099-08-31")
    );
    let beyond = db.my_posts(&author, i64::MAX, 100).await?;
    assert_eq!((beyond.total, beyond.total_pages), (2, 1));
    assert!(beyond.items.is_empty());
    assert!(db.my_posts(&author, 0, 10).await.is_err());
    assert!(db.my_posts(&author, 1, 101).await.is_err());
    author.session_version += 1;
    assert_eq!(db.my_posts(&author, 1, 10).await?.total, 0);
    Ok(())
}

pub fn fixture(pg: bool) -> String {
    let folders = if pg {
        include_str!("../../migrations/postgres/0018_favorite_folders.sql")
    } else {
        include_str!("../../migrations/sqlite/0018_favorite_folders.sql")
    };
    let stamp = if pg {
        "TIMESTAMPTZ '2002-01-02 11:04:05.123456+08'"
    } else {
        "'2002-01-02 03:04:05.123456'"
    };
    format!(
        "{}
        DROP INDEX favorites_folder;
        {folders}
        UPDATE draft_clock SET version=3;
        UPDATE posts SET published_at={stamp};
        INSERT INTO post_keys(id,slug,revision) VALUES (1,'past',1),(2,'abc',2),(3,'xyz',3);
        INSERT INTO post_drafts(slug,author_id,version,title,body,saved_at) VALUES
            ('abc',1,2,'First','Text','2003-01-01 00:00:00'),
            ('xyz',1,3,'Second','Text','2003-01-01 00:00:00');
        CREATE INDEX drafts_owner ON posts(title);",
        super::favorites_upgrade::folder_fixture(pg)
    )
}

pub async fn fail(url: &str) {
    let err = Database::connect(url).await.err().unwrap();
    assert!(err.to_string().contains("migration 19"));
}

pub async fn retry(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let author = db.user(1).await?.unwrap();
    let first = db.my_posts(&author, 1, 2).await?;
    assert_eq!((first.total, first.total_pages), (3, 2));
    assert_eq!(first.items[0].slug, "abc");
    assert_eq!(first.items[1].slug, "xyz");
    assert_eq!(first.items[0].created_at, "2003-01-01T00:00:00.000000000Z");
    let deleted = db.trash_post("abc", Some(2)).await?.unwrap();
    db.restore_trash(deleted).await?;
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(db.my_posts(&author, 1, 1).await?.items[0].slug, "abc");
    let last = db.my_posts(&author, 2, 2).await?;
    assert_eq!(last.items.len(), 1);
    assert_eq!(last.items[0].slug, "past");
    assert_eq!(last.items[0].created_at, "2002-01-02T03:04:05.123456000Z");
    assert_eq!(last.items[0].views, 517);
    assert_eq!(db.favorite_folders(&author).await?.len(), 0);
    assert_eq!(db.favorites(&author, 1, 20, None).await?.total, 1);
    Ok(())
}
