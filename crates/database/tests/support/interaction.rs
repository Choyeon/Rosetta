use anyhow::Result;
use rosetta_database::{
    Database,
    activities::{Changes, Write},
    voting::{Change, Patch, Saved, Vote},
};
use sqlx::Connection;

pub async fn upgrade(url: &str, pg: bool) -> Result<()> {
    let (media, gallery, entries) = if pg {
        (
            include_str!("../../migrations/postgres/0032_media.sql"),
            include_str!("../../migrations/postgres/0033_gallery.sql"),
            include_str!("../../migrations/postgres/0034_content_entries.sql"),
        )
    } else {
        (
            include_str!("../../migrations/sqlite/0032_media.sql"),
            include_str!("../../migrations/sqlite/0033_gallery.sql"),
            include_str!("../../migrations/sqlite/0034_content_entries.sql"),
        )
    };
    let fixture = format!(
        "{} {} {media} {gallery} {entries}
        INSERT INTO seo_settings VALUES ('SEO_TITLE','v34');
        CREATE INDEX poll_once ON seo_settings(value);",
        super::messages::v30(pg),
        include_str!("../../migrations/0031_seo_settings.sql")
    );
    macro_rules! check {
        ($open:expr) => {{
            let mut conn = $open;
            sqlx::raw_sql(&fixture).execute(&mut conn).await?;
            let marker = "SELECT version FROM rosetta_rust_schema";
            assert!(Database::connect(url).await.is_err());
            assert_eq!(
                sqlx::query_scalar::<_, i32>(marker)
                    .fetch_one(&mut conn)
                    .await?,
                34
            );
            sqlx::query("DROP INDEX poll_once")
                .execute(&mut conn)
                .await?;
            exercise(url).await?;
            assert_eq!(
                sqlx::query_scalar::<_, i32>(marker)
                    .fetch_one(&mut conn)
                    .await?,
                crate::schema::latest_version()
            );
            for table in ["poll_votes", "poll_ballots", "poll_choices"] {
                let sql = format!("SELECT count(*) FROM {table}");
                assert_eq!(
                    sqlx::query_scalar::<_, i64>(&sql)
                        .fetch_one(&mut conn)
                        .await?,
                    0
                );
            }
            sqlx::raw_sql(
                "DROP INDEX poll_once; CREATE INDEX poll_once ON poll_ballots(poll_id,user_id);",
            )
            .execute(&mut conn)
            .await?;
            assert!(Database::connect(url).await.is_err());
        }};
    }
    if pg {
        check!(sqlx::PgConnection::connect(url).await?)
    } else {
        check!(sqlx::SqliteConnection::connect(url).await?)
    }
    Ok(())
}

async fn exercise(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let reader = db
        .create_user(
            "v57reader",
            "fixture",
            rosetta_database::Role::Subscriber,
            true,
        )
        .await?
        .unwrap();
    assert!(
        db.seo_settings()
            .await?
            .contains(&("SEO_TITLE".into(), "v34".into()))
    );
    let now = "2030-02-03T00:00:00.000000Z";
    let row = db
        .write_activity(
            Write::New {
                author_id: reader.id,
                fields: Changes {
                    content: Some([("en".into(), "sample".into())].into()),
                    ..Default::default()
                },
            },
            now,
        )
        .await?
        .unwrap();
    let (x, y) = tokio::join!(db.like_activity(row.id, now), db.like_activity(row.id, now));
    assert!(x? && y?);
    let choices = ["Left".into(), "Right".into()];
    let patch = Patch {
        title: Some("Direction".into()),
        allow_multiple: Some(true),
        show_results: Some(false),
        ..Default::default()
    };
    let Saved::Id(id) = db.save_poll(Change::Create(&choices, now), &patch).await? else {
        panic!("missing poll")
    };
    let poll = db.poll(id, true).await?.unwrap();
    let ids = [poll.choices[0].id, poll.choices[1].id];
    for bad in [[ids[0], ids[0]], [ids[0], i64::MAX]] {
        assert_eq!(
            db.cast_vote(id, Some(reader.id), &bad).await?,
            Vote::BadChoice
        );
    }
    let (a, b) = tokio::join!(
        db.cast_vote(id, Some(reader.id), &ids),
        db.cast_vote(id, Some(reader.id), &ids)
    );
    assert!(matches!(
        (a?, b?),
        (Vote::Recorded, Vote::Duplicate) | (Vote::Duplicate, Vote::Recorded)
    ));
    assert_eq!(db.cast_vote(id, None, &ids[..1]).await?, Vote::Recorded);
    assert_eq!(db.cast_vote(id, None, &ids[..1]).await?, Vote::Recorded);
    assert_eq!(
        db.save_poll(
            Change::Update(id),
            &Patch {
                is_active: Some(false),
                description: Some(Some("done".into())),
                ..Default::default()
            }
        )
        .await?,
        Saved::Id(id)
    );
    assert_eq!(db.cast_vote(id, None, &ids).await?, Vote::Ended);
    drop(db);
    let db = Database::connect(url).await?;
    let (rows, total) = db.activities(Some(true), Some("say"), 10, 0).await?;
    assert_eq!(
        (total, rows[0].likes_count, rows[0].author.id),
        (1, 2, reader.id)
    );
    let public = db.poll(id, false).await?.unwrap();
    assert_eq!(public.total_votes, 0);
    assert!(public.choices.iter().all(|c| c.votes_count.is_none()));
    let (polls, total) = db.polls(Some(false), None, true, 1, 0).await?;
    assert_eq!(
        (total, polls[0].total_votes, polls[0].choices[0].votes_count),
        (1, 4, Some(3))
    );
    assert!(db.delete_poll(id).await?);
    assert!(db.delete_activity(row.id).await?);
    Ok(())
}
