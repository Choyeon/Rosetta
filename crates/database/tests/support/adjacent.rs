use anyhow::Result;
use rosetta_database::batch::{Change, Filter};
use rosetta_database::{AdjacentPosts, Database, DraftInput, PostLink};

fn draft<'a>(slug: &'a str, title: &'a str) -> DraftInput<'a> {
    DraftInput {
        slug,
        title,
        body: "Text outside the link projection",
        category: None,
        tags: &[],
        base_version: None,
    }
}

async fn insert_at(db: &Database, slug: &str, at: &str) -> Result<()> {
    let input = draft(slug, slug);
    let v = db.save_draft(input.clone(), None).await?.unwrap();
    assert!(db.publish_draft_at(input, v, Some(at)).await?);
    Ok(())
}

async fn chain(reader: &Database, order: &[&str]) -> Result<()> {
    let link = |slug: &&str| PostLink {
        slug: slug.to_string(),
        title: slug.to_string(),
    };
    for (i, slug) in order.iter().enumerate() {
        let expected = AdjacentPosts {
            previous: i.checked_sub(1).map(|j| link(&order[j])),
            next: order.get(i + 1).map(link),
        };
        for legacy in [false, true] {
            let actual = reader.adjacent_posts(slug, legacy).await?.unwrap();
            assert_eq!(actual, expected, "{slug}");
        }
        let head = reader.article_page_head(slug).await?.unwrap();
        assert_eq!(head.adjacent, expected, "{slug}");
    }
    Ok(())
}

async fn hidden(reader: &Database, slug: &str) -> Result<()> {
    assert!(reader.article_head(slug).await?.is_none());
    assert!(reader.article_page_head(slug).await?.is_none());
    for legacy in [false, true] {
        assert!(reader.adjacent_posts(slug, legacy).await?.is_none());
    }
    Ok(())
}

pub async fn timeline(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    db.install("Notes", "owner", "fixture").await?;
    let reader = Database::connect(url).await?;
    let midnight = "2024-03-01T00:00:00.000000000Z";
    // Exercise a future timestamp on a posts row independently from the
    // scheduler, which normally keeps an unapproved draft out of posts.
    insert_at(&db, "future", "2096-02-29T23:59:59.000000000Z").await?;
    hidden(&reader, "future").await?;
    assert!(reader.adjacent_posts("1", true).await?.is_none());
    insert_at(&db, "zulu", midnight).await?;
    chain(&reader, &["zulu"]).await?;
    let pending = db
        .save_draft(draft("waiting", "Secret"), None)
        .await?
        .unwrap();
    db.schedule_draft("waiting", pending, Some("2099-01-01T00:00:00.000000000Z"))
        .await?
        .unwrap();
    hidden(&reader, "waiting").await?;
    for slug in ["bravo", "delta", "alpha"] {
        insert_at(&db, slug, midnight).await?;
    }
    insert_at(&db, "first", "2024-02-29T23:59:59.999999999Z").await?;
    assert!(db.publish("last", "last", "Just published").await?);
    let all = ["first", "zulu", "bravo", "delta", "alpha", "last"];
    chain(&reader, &all).await?;
    let entries = db.management_posts(Filter::Live, 20, 0).await?;
    let delta = entries.iter().find(|e| e.slug == "delta").unwrap();
    assert!(db.apply_batch(&[(delta, Change::Pin(true))]).await?);
    assert!(db.post("delta").await?.unwrap().is_pinned);
    chain(&reader, &all).await?;
    assert_eq!(
        reader.adjacent_posts("2", true).await?,
        reader.adjacent_posts("zulu", false).await?
    );
    assert!(reader.adjacent_posts("2", false).await?.is_none());
    assert!(db.withdraw("bravo", "base", None).await?);
    hidden(&reader, "bravo").await?;
    chain(&reader, &["first", "zulu", "delta", "alpha", "last"]).await?;
    let v = db.draft_version("bravo").await?;
    db.trash_post("bravo", v).await?.unwrap();
    hidden(&reader, "bravo").await?;
    insert_at(&db, "bravo", midnight).await?;
    let reopened = Database::connect(url).await?;
    chain(
        &reopened,
        &["first", "zulu", "delta", "alpha", "bravo", "last"],
    )
    .await?;
    Ok(())
}
