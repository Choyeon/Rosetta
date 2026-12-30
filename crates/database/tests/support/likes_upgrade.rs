use anyhow::Result;
use rosetta_database::{Database, LikeAction, ReadingTarget};

pub fn fixture(pg: bool) -> String {
    [super::history_upgrade::fixture(pg).as_str(),super::history_upgrade::REPAIR,
    if pg {include_str!("../../migrations/postgres/0015_reading_history.sql")}
    else {include_str!("../../migrations/sqlite/0015_reading_history.sql")},
    "INSERT INTO reading_history(user_id,post_id,viewed_at) VALUES (1,1,'2026-01-01T00:00:00.000000000Z');
    DROP TABLE rosetta_rust_schema;
    CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY,version INTEGER NOT NULL CHECK(version=15));
    INSERT INTO rosetta_rust_schema VALUES(1,15);"].join("\n")
}

pub const REPAIR:&str="DROP TABLE rosetta_rust_schema;
    CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY CHECK(id=1),version INTEGER NOT NULL CHECK(version>0));
    INSERT INTO rosetta_rust_schema VALUES(1,15);";

pub async fn fail(url: &str) {
    let err = Database::connect(url).await.err().unwrap();
    assert!(err.to_string().contains("migration 16"));
}

pub async fn retry(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let user = db.user(1).await?.unwrap();
    assert_eq!(db.reading_history(&user, 1, 20).await?.items[0].views, 517);
    assert_eq!(db.liked_posts(&user, 1, 20).await?.total, 0);
    db.change_like(&user, ReadingTarget::Id(1), LikeAction::Toggle)
        .await?
        .unwrap();
    drop(db);
    let db = Database::connect(url).await?;
    let page = db.liked_posts(&user, 1, 20).await?;
    assert_eq!(page.total, 1);
    assert_eq!((page.items[0].likes_count, page.items[0].views), (1, 517));
    Ok(())
}
