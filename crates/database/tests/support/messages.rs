use super::{
    notifications,
    threads::{site, submit},
};
use anyhow::Result;
use rosetta_database::{Database, messages::Mark};

pub fn v30(pg: bool) -> String {
    let (messages, series) = if pg {
        (
            include_str!("../../migrations/postgres/0029_private_messages.sql"),
            include_str!("../../migrations/postgres/0030_post_series.sql"),
        )
    } else {
        (
            include_str!("../../migrations/sqlite/0029_private_messages.sql"),
            include_str!("../../migrations/sqlite/0030_post_series.sql"),
        )
    };
    format!("{} {messages} {series}", v28(pg))
}

pub fn v28(pg: bool) -> String {
    let migration = if pg {
        include_str!("../../migrations/postgres/0028_notifications.sql")
    } else {
        include_str!("../../migrations/sqlite/0028_notifications.sql")
    };
    format!("{} {migration}", notifications::v27(pg))
}

pub async fn lifecycle(url: &str) -> Result<()> {
    let (db, owner, author, reader) = site(url).await?;
    let (_, total) = db.staff_directory("READ", "username", true, 10, 0).await?;
    assert_eq!(total, 1);
    let root = submit(&db, &reader, None, "First").await?;
    submit(&db, &owner, Some(root), "Reply").await?;
    let ranked = db.ranked_posts(1).await?.posts.remove(0);
    assert_eq!(
        (ranked.slug.as_str(), ranked.comments_count, ranked.score()),
        ("one", 2, 6)
    );
    let first = db.send_message(&author, reader.id, "older").await?.unwrap();
    db.send_message(&author, reader.id, &"秋".repeat(101))
        .await?
        .unwrap();
    db.send_message(&owner, reader.id, "another peer")
        .await?
        .unwrap();
    db.send_message(&author, owner.id, "third party")
        .await?
        .unwrap();
    let list = db.conversations(&reader, 1, 1).await?;
    assert_eq!(
        (list.total, list.total_pages, list.items[0].user.id),
        (2, 2, owner.id)
    );
    let second = db.conversations(&reader, 2, 1).await?.items.remove(0);
    assert_eq!(
        second.last_message.content,
        format!("{}...", "秋".repeat(100))
    );
    assert_eq!(second.unread_count, 2);
    let beyond = db.conversations(&reader, 3, 1).await?;
    assert!(beyond.items.is_empty() && beyond.total == 2);
    assert_eq!(db.mark_messages(&owner, Mark::One(first.id)).await?, 0);
    assert_eq!(db.unread_messages(&reader).await?, 3);
    let page = db
        .conversation(&reader, author.id, 2, 1, false)
        .await?
        .unwrap();
    assert_eq!(page.messages.items[0].id, first.id);
    assert!(!page.messages.items[0].is_read);
    let page = db
        .conversation(&reader, author.id, 1, 1, true)
        .await?
        .unwrap();
    assert!(page.messages.items[0].is_read);
    assert_eq!(db.unread_messages(&reader).await?, 1);
    assert_eq!(db.unread_messages(&owner).await?, 1);
    let mut stale = reader.clone();
    stale.session_version += 1;
    assert!(db.send_message(&stale, owner.id, "stale").await?.is_none());
    assert!(
        db.conversation(&stale, owner.id, 1, 1, true)
            .await?
            .is_none()
    );
    assert_eq!(db.mark_messages(&stale, Mark::FromUser(owner.id)).await?, 0);
    assert_eq!(db.unread_messages(&reader).await?, 1);
    let mut prefs = db.preferences(author.id).await?;
    prefs.privacy.public_profile = false;
    db.save_preferences(author.id, &prefs).await?.unwrap();
    assert!(
        db.send_message(&reader, author.id, "hidden")
            .await?
            .is_none()
    );
    let archive = db
        .conversation(&reader, author.id, 1, 10, false)
        .await?
        .unwrap();
    assert!(archive.other_user.username.is_empty() && !archive.other_user.available);
    assert_eq!(archive.messages.total, 2);
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(
        db.mark_messages(&reader, Mark::FromUser(owner.id)).await?,
        1
    );
    assert_eq!(db.unread_messages(&reader).await?, 0);
    Ok(())
}
