use super::{
    guests,
    threads::{site, submit},
};
use anyhow::Result;
use rosetta_database::{
    Database,
    moderation::{Action as Review, Patch, Status},
    notifications::Action,
};

pub fn v27(pg: bool) -> String {
    format!(
        "{} {} {}",
        guests::fixture(pg),
        guests::REPAIR,
        include_str!("../../migrations/0027_guest_comments.sql")
    )
}

pub async fn lifecycle(url: &str) -> Result<()> {
    let (db, staff, author, reader) = site(url).await?;
    let root = submit(&db, &reader, None, "Question").await?;
    let reply = submit(&db, &staff, Some(root), &"秋".repeat(81)).await?;
    let receipt = db
        .notifications(&reader, 1, 10, false)
        .await?
        .items
        .remove(0);
    assert_eq!(receipt.verb, "comment_reply_received");
    assert!(receipt.message.ends_with(&format!("{}…", "秋".repeat(80))));
    assert_eq!(
        receipt.link,
        Some(format!("/comments/one/all#comment-{reply}"))
    );
    let id = receipt.id;
    assert_eq!(
        db.change_notifications(&reader, Action::Read(id)).await?,
        Some(1)
    );
    assert_eq!(db.notification_stats(&author).await?.unread, 2);
    let mut expired = reader.clone();
    expired.session_version += 1;
    assert_eq!(db.notification_stats(&expired).await?.total, 0);
    assert_eq!(
        db.change_notifications(&expired, Action::Delete(id))
            .await?,
        None
    );
    db.decide_comments(&staff, Review::Reject, &[root], None)
        .await?
        .unwrap();
    assert!(
        db.notifications(&author, 1, 10, false)
            .await?
            .items
            .is_empty()
    );
    assert_eq!(
        db.change_notifications(&reader, Action::Delete(id)).await?,
        None
    );
    assert_eq!(
        db.change_notifications(&author, Action::ReadAll).await?,
        Some(0)
    );
    db.moderate_comment(
        &staff,
        root,
        Patch {
            status: Some(Status::Approved),
            ..Default::default()
        },
    )
    .await?
    .unwrap();
    db.moderate_comment(
        &staff,
        reply,
        Patch {
            content: Some("Revised".into()),
            ..Default::default()
        },
    )
    .await?
    .unwrap();
    let mut prefs = db.preferences(staff.id).await?;
    prefs.privacy.show_comments = false;
    db.save_preferences(staff.id, &prefs).await?.unwrap();
    let visible = db
        .notifications(&reader, 1, 10, false)
        .await?
        .items
        .remove(0);
    assert!(visible.actor.is_none() && visible.is_read);
    assert!(visible.message.ends_with("Revised") && !visible.message.contains("owner"));
    let bin = db
        .decide_comments(&staff, Review::Delete, &[reply], None)
        .await?
        .unwrap()
        .trash_ids[0];
    assert_eq!(db.notification_stats(&reader).await?.total, 0);
    db.restore_trash(bin).await?.unwrap();
    let article = db.trash_post("one", None).await?.unwrap();
    assert_eq!(db.notification_stats(&author).await?.total, 0);
    assert_eq!(db.notification_stats(&reader).await?.total, 0);
    db.restore_trash(article).await?.unwrap();
    drop(db);
    let db = Database::connect(url).await?;
    let inbox = db.notifications(&reader, 1, 10, false).await?;
    assert_eq!(
        (inbox.total, inbox.read_count, inbox.items[0].id),
        (1, 1, id)
    );
    assert_eq!(db.notification_stats(&author).await?.unread, 2);
    assert_eq!(
        db.change_notifications(&reader, Action::Clear { read_only: true })
            .await?,
        Some(1)
    );
    for action in [Review::Reject, Review::Approve] {
        db.decide_comments(&staff, action, &[reply], None)
            .await?
            .unwrap();
    }
    assert_eq!(db.notification_stats(&reader).await?.total, 0);
    assert_eq!(db.notification_stats(&author).await?.total, 2);
    let bin = db
        .decide_comments(&staff, Review::Delete, &[reply], None)
        .await?
        .unwrap()
        .trash_ids[0];
    db.purge_trash(bin).await?;
    assert_eq!(db.notification_stats(&author).await?.total, 1);
    Ok(())
}
