use anyhow::Result;
use rosetta_database::Database;

// Fail the final statement after both ALTERs. Identification still sees a
// genuine v13 column layout, so this tests rollback, not preflight rejection.
pub fn fixture(pg: bool) -> String {
    [super::titles::base_v10(pg).as_str(),
     include_str!("../../migrations/0011_titles.sql"),
     include_str!("../../migrations/0012_avatars.sql"),
     include_str!("../../migrations/0013_covers.sql"),
     "INSERT INTO posts(author_id,slug,title,body,excerpt,word_count) VALUES(1,'hot','First','Article','Article',1);
      INSERT INTO post_keys(id,slug,revision) VALUES(1,'hot',1);
      UPDATE draft_clock SET version=1 WHERE id=1 AND version<1;
      DROP TABLE rosetta_rust_schema;
      CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY,version INTEGER NOT NULL CHECK(version=13));
      INSERT INTO rosetta_rust_schema VALUES (1,13);"
    ].join("\n")
}
pub const REPAIR:&str="DROP TABLE rosetta_rust_schema;
    CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY CHECK(id=1),version INTEGER NOT NULL CHECK(version>0));
    INSERT INTO rosetta_rust_schema VALUES(1,13);";

pub async fn fail(url: &str) {
    let err = Database::connect(url).await.err().unwrap();
    assert!(err.to_string().contains("migration 14"));
}
pub async fn retry(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let list = db.hot_posts(10, 30).await?;
    assert!(list.has_hot_slug);
    assert_eq!(list.posts[0].views, 0);
    assert!(db.record_view("hot", 0).await?);
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(db.hot_posts(10, 30).await?.posts[0].views, 1);
    Ok(())
}
