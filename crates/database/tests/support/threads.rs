use anyhow::Result;
use rosetta_database::{
    Comment, CommentWrite, Database, ReadingTarget, Review, Role, User,
    moderation::{Action, Patch, Refusal, Status},
};

const ONE: ReadingTarget = ReadingTarget::Slug("one", None);

pub(super) async fn submit(
    db: &Database,
    who: &User,
    parent: Option<i64>,
    text: &str,
) -> Result<i64> {
    let row = db
        .submit_comment(who, ONE, parent, text, Review::Automatic)
        .await?;
    let CommentWrite::Created(row) = row else {
        panic!("{row:?}")
    };
    assert_eq!(row.parent_id, parent);
    Ok(row.id)
}

pub(super) async fn site(url: &str) -> Result<(Database, User, User, User)> {
    let db = Database::connect(url).await?;
    db.install("Site", "owner", "fixture").await?;
    let staff = db.user(1).await?.unwrap();
    let author = db
        .create_user("author", "fixture", Role::Author, true)
        .await?
        .unwrap();
    let member = db
        .create_user("reader", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    db.publish_as(author.id, "one", "Title", "Body", None, None)
        .await?;
    db.publish("two", "Other", "Body").await?;
    Ok((db, staff, author, member))
}

fn ids(rows: &[Comment]) -> Vec<i64> {
    rows.iter().map(|c| c.id).collect()
}

pub async fn public_tree(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let first = ReadingTarget::Id(1);
    assert!(db.public_comment_tree(first).await?.unwrap().is_empty());
    assert!(
        db.public_comment_tree(ReadingTarget::Id(99))
            .await?
            .is_none()
    );
    let root = submit(&db, &author, None, "Pinned").await?;
    let second = submit(&db, &staff, None, "Second").await?;
    let third = submit(&db, &member, None, "Third").await?;
    let mut replies = Vec::new();
    for i in 0..6 {
        let reader = db
            .create_user(&format!("reader{i}"), "fixture", Role::Subscriber, true)
            .await?
            .unwrap();
        let parent = if i == 5 { second } else { root };
        replies.push(submit(&db, &reader, Some(parent), "Answer").await?);
    }
    for id in [root, replies[1]] {
        db.moderate_comment(
            &staff,
            id,
            Patch {
                is_pinned: Some(true),
                ..Patch::default()
            },
        )
        .await?
        .unwrap();
    }
    db.decide_comments(&staff, Action::Reject, &[replies[2]], None)
        .await?
        .unwrap();
    db.like_comment(root, None).await?;
    db.like_comment(replies[1], None).await?;
    db.like_comment(replies[1], None).await?;
    let rows = db.public_comment_tree(first).await?.unwrap();
    assert_eq!(ids(&rows), [root, third, second]);
    assert_eq!(rows[0].reply_total, 4);
    assert_eq!(
        ids(&rows[0].replies),
        [replies[1], replies[4], replies[3], replies[0]]
    );
    assert_eq!(ids(&rows[2].replies), [replies[5]]);
    assert_eq!(rows[0].likes_count, 1);
    assert_eq!(rows[0].replies[0].likes_count, 2);
    assert_eq!(rows[0].replies[0].author_name, "reader1");
    assert!(rows[0].replies.iter().all(|r| r.parent_id == Some(root)
        && r.reply_total == 0
        && r.replies.is_empty()
        && r.own_version.is_none()));
    let preview = db.approved_comments(ONE, 1, 20).await?.unwrap();
    assert_eq!(
        ids(&preview.items[0].replies),
        [replies[0], replies[1], replies[3]]
    );
    Ok(())
}

pub async fn public_tree_visibility(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let root = submit(&db, &author, None, "Root").await?;
    let reply = submit(&db, &member, Some(root), "Child").await?;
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
        assert!(db.public_comment_tree(ONE).await?.unwrap().is_empty());
        assert_eq!(
            ids(&db.comment_replies(root, 1, 20, None).await?.items),
            [reply]
        );
    }
    db.decide_comments(&staff, Action::Approve, &[root], None)
        .await?
        .unwrap();
    let mut prefs = db.preferences(member.id).await?;
    prefs.privacy.show_comments = false;
    db.save_preferences(member.id, &prefs).await?.unwrap();
    let rows = db.public_comment_tree(ONE).await?.unwrap();
    assert_eq!(rows[0].author_name, "author");
    assert_eq!(rows[0].replies[0].author_name, "");
    let trash = db.trash_post("one", None).await?.unwrap();
    assert!(db.public_comment_tree(ONE).await?.is_none());
    db.publish("one", "Replacement", "Text").await?;
    assert!(db.public_comment_tree(ONE).await?.unwrap().is_empty());
    let other = db.trash_post("one", None).await?.unwrap();
    db.purge_trash(other).await?;
    db.restore_trash(trash).await?.unwrap();
    let restored = db.public_comment_tree(ONE).await?.unwrap();
    assert_eq!(ids(&restored[0].replies), [reply]);
    db.delete_own_comment(&author, root, None).await?.unwrap();
    assert_eq!(ids(&db.public_comment_tree(ONE).await?.unwrap()), [reply]);
    db.withdraw("one", "base", None).await?;
    assert!(db.public_comment_tree(ONE).await?.is_none());
    Ok(())
}

pub async fn visibility(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let root = submit(&db, &staff, None, "First root").await?;
    let later = submit(&db, &author, None, "Second root").await?;
    db.moderate_comment(
        &staff,
        root,
        Patch {
            is_pinned: Some(true),
            ..Patch::default()
        },
    )
    .await?
    .unwrap();
    for (i, status) in [
        Status::Approved,
        Status::Pending,
        Status::Approved,
        Status::Rejected,
        Status::Approved,
        Status::Spam,
        Status::Approved,
    ]
    .into_iter()
    .enumerate()
    {
        let who = if i == 1 {
            member.clone()
        } else {
            db.create_user(&format!("person{i}"), "fixture", Role::Subscriber, true)
                .await?
                .unwrap()
        };
        let id = submit(&db, &who, Some(root), "Reply text").await?;
        db.moderate_comment(
            &staff,
            id,
            Patch {
                status: Some(status),
                is_pinned: Some(i == 6),
                ..Patch::default()
            },
        )
        .await?
        .unwrap();
    }
    let mut stale = staff.clone();
    stale.session_version += 1;
    for (user, expected) in [
        (None, vec![3, 5, 7, 9]),
        (Some(&member), vec![3, 4, 5, 7, 9]),
        (Some(&stale), vec![3, 5, 7, 9]),
        (Some(&author), (3..=9).collect()),
        (Some(&staff), (3..=9).collect()),
    ] {
        let list = db.root_comments(ONE, 1, 1, user, true).await?.unwrap();
        assert_eq!(list.total, 2);
        let first = &list.items[0];
        assert_eq!(first.id, root);
        assert_eq!(first.reply_total as usize, expected.len());
        assert_eq!(ids(&first.replies), expected[..3]);
        let next = db.root_comments(ONE, 2, 1, user, true).await?.unwrap();
        assert_eq!((next.items[0].id, next.items[0].reply_total), (later, 0));
        let mut actual = Vec::new();
        for page in 1..=5 {
            let result = db.comment_replies(root, page, 2, user).await?;
            assert_eq!(result.total as usize, expected.len());
            assert!(
                result.items.iter().all(|c| c.parent_id == Some(root)
                    && c.reply_total == 0
                    && c.replies.is_empty())
            );
            actual.extend(ids(&result.items));
        }
        assert_eq!(actual, expected);
        let public = db.discussion_comments(ONE, 1, 10, user).await?.unwrap();
        assert_eq!(public.items[0].reply_total, 4);
        assert_eq!(ids(&public.items[0].replies), [3, 5, 7]);
    }
    assert!(db.comment_replies(root, 0, 10, None).await.is_err());
    assert!(db.comment_replies(root, 1, 101, None).await.is_err());
    assert_eq!(db.comment_replies(3, 1, 20, Some(&author)).await?.total, 0);
    assert!(
        db.discussion_thread("two", root, 1, 10, None)
            .await?
            .is_none()
    );
    db.moderate_comment(
        &staff,
        root,
        Patch {
            status: Some(Status::Spam),
            ..Patch::default()
        },
    )
    .await?
    .unwrap();
    assert!(
        db.discussion_thread("one", root, 1, 10, None)
            .await?
            .is_none()
    );
    assert_eq!(db.comment_replies(root, 1, 10, None).await?.total, 4);
    assert_eq!(db.approved_comments(ONE, 1, 10).await?.unwrap().total, 1);
    db.withdraw("one", "base", None).await?;
    assert_eq!(
        db.comment_replies(root, 1, 10, Some(&staff)).await?.total,
        0
    );
    Ok(())
}

pub async fn recycling(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let root = submit(&db, &author, None, "Root").await?;
    let a = submit(&db, &member, Some(root), "First reply").await?;
    let b = submit(&db, &staff, Some(root), "Second reply").await?;
    db.moderate_comment(
        &staff,
        b,
        Patch {
            status: Some(Status::Rejected),
            is_pinned: Some(true),
            ..Patch::default()
        },
    )
    .await?
    .unwrap();
    db.delete_own_comment(&member, a, Some(1)).await?.unwrap();
    let bin = db.trash(1, 0).await?.remove(0);
    let post = db.trash_post("one", None).await?.unwrap();
    db.publish("one", "Replacement", "Body").await?;
    assert!(db.restore_trash(bin.id).await.is_err());
    assert_eq!(
        db.comment_replies(root, 1, 10, Some(&staff)).await?.total,
        0
    );
    let replacement = db.trash_post("one", None).await?.unwrap();
    db.purge_trash(replacement).await?;
    db.restore_trash(post).await?.unwrap();
    db.restore_trash(bin.id).await?.unwrap();
    let replies = db.comment_replies(root, 1, 10, Some(&staff)).await?;
    assert_eq!(ids(&replies.items), [a, b]);
    let old_version = replies.items[1].own_version.unwrap();
    db.delete_own_comment(&author, root, None).await?.unwrap();
    assert_eq!(
        db.delete_own_comment(&staff, b, Some(old_version))
            .await?
            .unwrap_err(),
        Refusal::Stale
    );
    let promoted = db
        .root_comments(ONE, 1, 10, Some(&staff), true)
        .await?
        .unwrap();
    assert_eq!(ids(&promoted.items), [b, a]);
    assert_eq!(promoted.items[0].status, "rejected");
    let bin = db.trash(1, 0).await?.remove(0);
    db.restore_trash(bin.id).await?.unwrap();
    assert_eq!(
        db.comment_replies(root, 1, 10, Some(&staff)).await?.total,
        0
    );
    assert_eq!(db.account_stats(&member).await?.unwrap().comments, 1);
    Ok(())
}

pub async fn batch(url: &str) -> Result<()> {
    let (db, staff, author, member) = site(url).await?;
    let root = submit(&db, &author, None, "Root").await?;
    let child = submit(&db, &member, Some(root), "Reply").await?;
    let survivor = submit(&db, &staff, Some(root), "Other reply").await?;
    let bins = db
        .decide_comments(&staff, Action::Delete, &[child, root], None)
        .await?
        .unwrap()
        .trash_ids;
    assert_eq!(
        db.approved_comments(ONE, 1, 10).await?.unwrap().items[0].id,
        survivor
    );
    db.restore_trash(bins[0]).await?.unwrap();
    db.restore_trash(bins[1]).await?.unwrap();
    assert_eq!(
        ids(&db.comment_replies(root, 1, 10, None).await?.items),
        [child]
    );
    let bins = db
        .decide_comments(&staff, Action::Delete, &[root, child], None)
        .await?
        .unwrap()
        .trash_ids;
    db.restore_trash(bins[1]).await?.unwrap();
    db.restore_trash(bins[0]).await?.unwrap();
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(db.approved_comments(ONE, 1, 10).await?.unwrap().total, 3);
    assert_eq!(db.comment_replies(root, 1, 10, None).await?.total, 0);
    Ok(())
}

pub async fn race(url: &str) -> Result<()> {
    let (db, _staff, author, member) = site(url).await?;
    let root = submit(&db, &author, None, "Root").await?;
    let (post, delete) = tokio::join!(
        db.submit_comment(
            &member,
            ONE,
            Some(root),
            "Concurrent reply",
            Review::Automatic
        ),
        db.delete_own_comment(&author, root, None)
    );
    delete?.unwrap();
    let rows = db.approved_comments(ONE, 1, 10).await?.unwrap();
    match post? {
        CommentWrite::ParentMissing => assert_eq!(rows.total, 0),
        CommentWrite::Created(c) => assert_eq!(ids(&rows.items), [c.id]),
        other => panic!("{other:?}"),
    }
    assert_eq!(db.comment_replies(root, 1, 10, None).await?.total, 0);
    Ok(())
}

pub fn fixture(pg: bool) -> String {
    format!(
        "{} DROP INDEX comment_trash_expiry; {}
    CREATE INDEX comments_roots ON posts(title);",
        super::decisions::fixture(pg),
        include_str!("../../migrations/0022_comment_trash.sql")
    )
}

pub async fn fail(url: &str) {
    assert!(
        Database::connect(url)
            .await
            .err()
            .unwrap()
            .to_string()
            .contains("migration 23")
    );
}

pub async fn retry(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let staff = db.user(1).await?.unwrap();
    let rows = db.admin_comments(&staff, None, "", 1, 10).await?.unwrap();
    assert_eq!(rows.total, 1);
    assert_eq!(rows.items[0].parent_id, None);
    assert_eq!(rows.items[0].version, 7);
    assert!(rows.items[0].is_pinned);
    drop(db);
    Database::connect(url).await?;
    Ok(())
}
