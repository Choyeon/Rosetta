use super::{
    reactions,
    threads::{site, submit},
};
use anyhow::Result;
use rosetta_database::{
    Database,
    moderation::{Action, Status as Review},
    reactions::Surface::{Api, Discussion},
    reports::{
        Decision::{Dismissed, Handled},
        Input, Reason, Refusal, Status,
    },
};
use std::net::IpAddr;

fn input() -> Input {
    Input {
        reason: Reason::Abuse,
        detail: Some("  test  ".into()),
    }
}
fn peer(last: u8) -> IpAddr {
    [127, 0, 0, last].into()
}

pub async fn ownership(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let id = submit(&db, &author, None, "Root %_!").await?;
    let other = Database::connect(url).await?;
    assert_eq!(
        db.report_comment(id, Some(&author), peer(1), input(), Api)
            .await?
            .unwrap_err(),
        Refusal::Own
    );
    let (a, b) = tokio::try_join!(
        db.report_comment(id, None, peer(1), input(), Api),
        other.report_comment(id, None, peer(1), input(), Api)
    )?;
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(a.id, b.id);
    assert_ne!(a.duplicate, b.duplicate);
    let flag = db
        .filtered_comments(&staff, Some(Review::Approved), "%_!", true, 1, 10)
        .await?
        .unwrap()
        .items
        .remove(0)
        .reported_at;
    assert!(flag.is_some());
    let (x, y) = tokio::try_join!(
        db.report_comment(id, Some(&member), peer(1), input(), Api),
        other.report_comment(id, Some(&member), peer(2), input(), Api)
    )?;
    let (x, y) = (x.unwrap(), y.unwrap());
    assert_eq!(x.id, y.id);
    assert_ne!(x.duplicate, y.duplicate);
    let third = db
        .report_comment(id, None, peer(2), input(), Api)
        .await?
        .unwrap();
    assert!(!third.duplicate);
    assert!(db.comment_reports(&member, None, 1, 10).await?.is_none());
    assert_eq!(
        db.resolve_report(&member, a.id, Handled)
            .await?
            .unwrap_err(),
        Refusal::Denied
    );
    let mut stale = staff.clone();
    stale.session_version += 1;
    assert!(db.comment_reports(&stale, None, 1, 10).await?.is_none());
    assert_eq!(
        db.resolve_report(&stale, a.id, Handled).await?.unwrap_err(),
        Refusal::Denied
    );
    let queue = db
        .comment_reports(&staff, Some(Status::Open), 1, 2)
        .await?
        .unwrap();
    assert_eq!(
        (queue.list.total, queue.list.total_pages, queue.counts.total),
        (3, 2, 3)
    );
    assert_eq!(queue.list.items[0].id, third.id);
    assert_eq!(queue.list.items[1].detail.as_deref(), Some("test"));
    assert!(
        db.resolve_report(&staff, a.id, Handled)
            .await?
            .unwrap()
            .comment_reported
    );
    assert_eq!(
        db.admin_comments(&staff, None, "", 1, 10)
            .await?
            .unwrap()
            .items[0]
            .reported_at,
        flag
    );
    let (first, last) = tokio::try_join!(
        db.resolve_report(&staff, x.id, Dismissed),
        other.resolve_report(&staff, third.id, Handled)
    )?;
    assert_ne!(
        first.unwrap().comment_reported,
        last.unwrap().comment_reported
    );
    assert_eq!(
        db.filtered_comments(&staff, None, "", true, 1, 10)
            .await?
            .unwrap()
            .total,
        0
    );
    let next = db
        .report_comment(id, Some(&member), peer(1), input(), Api)
        .await?
        .unwrap();
    assert_ne!(next.id, x.id);
    let revised = db.resolve_report(&staff, x.id, Handled).await?.unwrap();
    assert!(revised.comment_reported);
    let empty = db
        .comment_reports(&staff, Some(Status::Dismissed), 1, 10)
        .await?
        .unwrap();
    assert_eq!(
        (
            empty.counts.total,
            empty.counts.open,
            empty.counts.handled,
            empty.list.total_pages
        ),
        (4, 1, 3, 0)
    );
    Ok(())
}

pub async fn visibility(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let id = submit(&db, &member, None, "Reader").await?;
    let generation = db.article_head("one").await?.unwrap().generation;
    for surface in [
        Discussion {
            slug: "one",
            generation: generation + 1,
        },
        Discussion {
            slug: "two",
            generation,
        },
    ] {
        assert_eq!(
            db.report_comment(id, None, peer(1), input(), surface)
                .await?
                .unwrap_err(),
            Refusal::Missing
        );
    }
    db.decide_comments(&staff, Action::Spam, &[id], None)
        .await?
        .unwrap();
    assert_eq!(
        db.report_comment(
            id,
            None,
            peer(1),
            input(),
            Discussion {
                slug: "one",
                generation
            }
        )
        .await?
        .unwrap_err(),
        Refusal::Missing
    );
    db.report_comment(id, None, peer(1), input(), Api)
        .await?
        .unwrap();
    db.withdraw("one", "base", None).await?;
    for user in [None, Some(&member)] {
        assert_eq!(
            db.report_comment(id, user, peer(1), input(), Api)
                .await?
                .unwrap_err(),
            Refusal::Missing
        );
    }
    for user in [&author, &staff] {
        db.report_comment(id, Some(user), peer(1), input(), Api)
            .await?
            .unwrap();
    }
    assert_eq!(
        db.comment_reports(&staff, None, 1, 10)
            .await?
            .unwrap()
            .counts
            .open,
        3
    );
    Ok(())
}

pub async fn recycling(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let root = submit(&db, &author, None, "Root").await?;
    let child = submit(&db, &member, Some(root), "Child").await?;
    let a = db
        .report_comment(root, None, peer(1), input(), Api)
        .await?
        .unwrap();
    let b = db
        .report_comment(child, Some(&author), peer(1), input(), Api)
        .await?
        .unwrap();
    db.resolve_report(&staff, a.id, Dismissed).await?.unwrap();
    let bins = db
        .decide_comments(&staff, Action::Delete, &[root, child], None)
        .await?
        .unwrap()
        .trash_ids;
    assert_eq!(
        db.resolve_report(&staff, b.id, Handled).await?.unwrap_err(),
        Refusal::Missing
    );
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(
        db.comment_reports(&staff, None, 1, 10)
            .await?
            .unwrap()
            .counts
            .total,
        0
    );
    for bin in bins {
        db.restore_trash(bin).await?.unwrap();
    }
    let post = db.trash_post("one", None).await?.unwrap();
    assert_eq!(
        db.comment_reports(&staff, None, 1, 10)
            .await?
            .unwrap()
            .counts
            .total,
        0
    );
    assert_eq!(
        db.resolve_report(&staff, b.id, Handled).await?.unwrap_err(),
        Refusal::Missing
    );
    db.restore_trash(post).await?.unwrap();
    let listing = db
        .filtered_comments(&staff, None, "", true, 1, 10)
        .await?
        .unwrap();
    assert_eq!(
        (
            listing.total,
            listing.items[0].id,
            listing.items[0].parent_id
        ),
        (1, child, Some(root))
    );
    assert_eq!(
        db.report_comment(child, Some(&author), peer(2), input(), Api)
            .await?
            .unwrap()
            .id,
        b.id
    );
    assert_eq!(
        db.comment_reports(&staff, None, 1, 10)
            .await?
            .unwrap()
            .counts
            .dismissed,
        1
    );
    db.delete_own_comment(&member, child, None).await?.unwrap();
    db.purge_trash(db.trash(1, 0).await?.remove(0).id).await?;
    db.purge_trash(db.trash_post("one", None).await?.unwrap())
        .await?;
    drop(db);
    Database::connect(url).await?;
    Ok(())
}

pub fn fixture(pg: bool) -> String {
    let migration = if pg {
        include_str!("../../migrations/postgres/0025_comment_reactions.sql")
    } else {
        include_str!("../../migrations/sqlite/0025_comment_reactions.sql")
    };
    format!("{} {} {migration}
        DROP TABLE rosetta_rust_schema;
        CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY CHECK(id=1),version INTEGER NOT NULL CHECK(version=25));
        INSERT INTO rosetta_rust_schema VALUES(1,25);",reactions::fixture(pg),reactions::REPAIR)
}
pub const REPAIR:&str="DROP TABLE rosetta_rust_schema;
    CREATE TABLE rosetta_rust_schema(id INTEGER PRIMARY KEY CHECK(id=1),version INTEGER NOT NULL CHECK(version>0));
    INSERT INTO rosetta_rust_schema VALUES(1,25);";
pub const DRIFT: &str = "DROP INDEX reports_live;";

pub async fn fail(url: &str) {
    assert!(
        Database::connect(url)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("migration 26")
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
    assert!(row.reported_at.is_none());
    let receipt = db
        .report_comment(row.id, None, peer(1), input(), Api)
        .await?
        .unwrap();
    drop(db);
    let db = Database::connect(url).await?;
    let queue = db.comment_reports(&owner, None, 1, 10).await?.unwrap();
    assert_eq!(queue.list.items[0].id, receipt.id);
    Ok(())
}

pub const AGE: &str = "UPDATE comment_reports SET created_at='2000-01-01T00:00:00.000000000Z';";

pub async fn aged(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let staff = db.user(1).await?.unwrap();
    let queue = db.comment_reports(&staff, None, 1, 10).await?.unwrap();
    let id = queue.list.items[0].comment_id;
    let fresh = db
        .report_comment(id, None, peer(1), input(), Api)
        .await?
        .unwrap();
    assert!(!fresh.duplicate);
    assert_ne!(fresh.id, queue.list.items[0].id);
    assert_eq!(
        db.report_comment(id, None, peer(1), input(), Api)
            .await?
            .unwrap()
            .id,
        fresh.id
    );
    Ok(())
}

pub const CLEAR_FLAG: &str = "UPDATE comments SET reported_at=NULL;";
pub const RESTORE_FLAG: &str = "UPDATE comments SET reported_at=(SELECT min(created_at) FROM comment_reports WHERE comment_id=comments.id AND status='open');";
