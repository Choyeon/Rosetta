use anyhow::Result;
use rosetta_database::{
    Database, DraftInput,
    LikeAction::{Set, Toggle},
    LikeState,
    ReadingTarget::{Id, Slug},
    RecommendationAudience::{Anonymous, Reader},
    RecommendationRequest::Page,
    Role,
};

pub async fn concurrent(url: &str) -> Result<()> {
    let a = Database::connect(url).await?;
    a.install("Site", "owner", "fixture").await?;
    let b = Database::connect(url).await?;
    let owner = a.user(1).await?.unwrap();
    let mut reader = a
        .create_user("reader", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    assert!(a.publish("first", "First", "body").await?);
    let first = Slug("first", None);
    for _ in 0..12 {
        let (x, y) = tokio::try_join!(
            a.change_like(&reader, Id(1), Toggle),
            b.change_like(&reader, first, Toggle)
        )?;
        let mut pair = [x.unwrap(), y.unwrap()];
        pair.sort_by_key(|r| r.likes_count);
        assert_eq!(
            pair,
            [
                LikeState {
                    liked: false,
                    likes_count: 0
                },
                LikeState {
                    liked: true,
                    likes_count: 1
                }
            ]
        );
    }
    assert_eq!(a.liked_posts(&reader, 1, 20).await?.total, 0);
    let (x, y) = tokio::try_join!(
        a.change_like(&reader, first, Set(true)),
        b.change_like(&owner, first, Toggle)
    )?;
    let mut counts = [x.unwrap().likes_count, y.unwrap().likes_count];
    counts.sort();
    assert_eq!(counts, [1, 2]);
    assert_eq!(
        b.change_like(&reader, first, Set(true))
            .await?
            .unwrap()
            .likes_count,
        2
    );
    assert_eq!(a.reading_history(&reader, 1, 20).await?.total, 0);
    assert_eq!(a.author_post_totals(1).await?, (1, 0));
    for _ in 0..2 {
        assert_eq!(
            a.change_like(&owner, first, Set(false)).await?,
            Some(LikeState {
                liked: false,
                likes_count: 1
            })
        );
    }
    for (u, liked) in [(&owner, false), (&reader, true)] {
        let expected = LikeState {
            liked,
            likes_count: 1,
        };
        assert_eq!(b.record_reading_with_likes(u, first).await?, Some(expected));
        let (head, flag) = a.article_for_reader("first", u).await?.unwrap();
        assert_eq!((head.likes_count, flag.liked), (1, liked));
        a.clear_reading_history(u).await?;
        assert_eq!(a.liked_posts(u, 1, 20).await?.total, i64::from(liked));
    }
    reader.is_active = false;
    let inactive = b.change_access(&reader).await?.unwrap();
    assert!(a.change_like(&reader, first, Toggle).await?.is_none());
    assert_eq!(a.liked_posts(&reader, 1, 20).await?.total, 0);
    let active = b
        .change_access(&rosetta_database::User {
            is_active: true,
            ..inactive
        })
        .await?
        .unwrap();
    assert!(a.change_like(&reader, first, Toggle).await?.is_none());
    assert_eq!(a.liked_posts(&active, 1, 20).await?.total, 1);
    Ok(())
}

pub async fn lifecycle(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Site", "owner", "fixture").await?;
    let reader = db.user(1).await?.unwrap();
    db.publish("same", "Original", "Text").await?;
    let old = Slug(
        "same",
        Some(db.article_head("same").await?.unwrap().generation),
    );
    db.change_like(&reader, old, Toggle).await?.unwrap();
    let trash = db.trash_post("same", None).await?.unwrap();
    assert_eq!(db.liked_posts(&reader, 1, 20).await?.total, 0);
    db.publish("same", "Replacement", "Text").await?;
    assert_eq!(db.article_head("same").await?.unwrap().likes_count, 0);
    assert!(db.change_like(&reader, old, Toggle).await?.is_none());
    let current = Slug("same", None);
    db.change_like(&reader, current, Toggle).await?.unwrap();
    assert!(db.restore_trash(trash).await.is_err());
    assert_eq!(
        db.liked_posts(&reader, 1, 20).await?.items[0].post.title,
        "Replacement"
    );
    let second = db.trash_post("same", None).await?.unwrap();
    assert!(db.purge_trash(second).await?);
    db.publish("anchor", "Anchor", "Body").await?;
    assert!(db.restore_trash(trash).await?.is_some());
    assert!(db.change_like(&reader, old, Toggle).await?.is_none());
    let restored = db.liked_posts(&reader, 1, 1).await?;
    assert_eq!(restored.total, 1);
    assert_eq!(restored.items[0].post.title, "Original");
    assert_eq!(restored.items[0].likes_count, 1);
    assert!(db.withdraw("same", "base", None).await?);
    assert!(db.change_like(&reader, current, Toggle).await?.is_none());
    assert_eq!(db.liked_posts(&reader, 1, 20).await?.total, 0);
    let input = DraftInput {
        slug: "same",
        title: "Revised",
        body: "Body",
        base_version: Some("base"),
        category: None,
        tags: &[],
    };
    let version = db.draft("same").await?.unwrap().version;
    assert!(db.publish_draft(input.clone(), version).await?);
    assert_eq!(
        db.liked_posts(&reader, 1, 20).await?.items[0].post.title,
        "Revised"
    );
    let draft = DraftInput {
        slug: "future",
        base_version: None,
        ..input
    };
    let v = db.save_draft(draft.clone(), None).await?.unwrap();
    assert!(
        db.change_like(&reader, Slug("future", None), Toggle)
            .await?
            .is_none()
    );
    db.publish_draft_at(draft, v, Some("2099-01-01T00:00:00.000000000Z"))
        .await?;
    assert!(
        db.change_like(&reader, Slug("future", None), Toggle)
            .await?
            .is_none()
    );
    let last = db.trash_post("same", None).await?.unwrap();
    assert!(db.purge_trash(last).await?);
    db.publish("same", "Final", "Text").await?;
    assert_eq!(db.liked_posts(&reader, 1, 20).await?.total, 0);
    Ok(())
}

pub async fn ranking(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Site", "owner", "fixture").await?;
    let reader = db.user(1).await?.unwrap();
    db.publish("first", "First", "Body").await?;
    db.publish("second", "Second", "Body").await?;
    let generation = db.article_head("first").await?.unwrap().generation;
    db.record_view("first", generation).await?;
    let other = db
        .create_user("other", "fixture", Role::Subscriber, true)
        .await?
        .unwrap();
    // One like beats one view on the hot list. With the logarithmic
    // normalization in recommendations it takes two likes to do that.
    for (actor, likes, winner, recommended) in [
        (None, 0, 1, (1, 0)),
        (Some(&reader), 1, 2, (1, 0)),
        (Some(&other), 2, 2, (2, 2)),
        (Some(&reader), 1, 2, (1, 0)),
        (Some(&other), 0, 1, (1, 0)),
    ] {
        if let Some(user) = actor {
            db.change_like(user, Id(2), Toggle).await?.unwrap();
        }
        let hot = db.hot_posts(1, 30).await?;
        assert_eq!((hot.posts[0].id, hot.posts[0].likes_count), (winner, likes));
        for audience in [Anonymous(None), Reader(&reader)] {
            let list = db
                .recommended_posts(
                    Page {
                        page: 1,
                        page_size: 1,
                    },
                    audience,
                )
                .await?;
            assert_eq!((list.items[0].id, list.items[0].likes_count), recommended);
        }
    }
    for id in [2, 1] {
        db.change_like(&reader, Id(id), Toggle).await?.unwrap();
    }
    for (page, id) in [(1, 2), (2, 1)] {
        let p = db.liked_posts(&reader, page, 1).await?;
        assert_eq!((p.total, p.total_pages, p.items[0].id), (2, 2, id));
    }
    let beyond = db.liked_posts(&reader, i64::MAX, 100).await?;
    assert_eq!(
        (beyond.total, beyond.total_pages, beyond.items.len()),
        (2, 1, 0)
    );
    Ok(())
}
