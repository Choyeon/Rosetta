use anyhow::Result;
use rosetta_database::{
    Database,
    announcements::{Announcement, Audience, Entry},
    hero::Hero,
};
use sqlx::Connection;

pub async fn upgrade(url: &str, pg: bool) -> Result<()> {
    let (media, gallery) = if pg {
        (
            include_str!("../../migrations/postgres/0032_media.sql"),
            include_str!("../../migrations/postgres/0033_gallery.sql"),
        )
    } else {
        (
            include_str!("../../migrations/sqlite/0032_media.sql"),
            include_str!("../../migrations/sqlite/0033_gallery.sql"),
        )
    };
    let fixture = format!(
        "{} {} {media} {gallery}
        INSERT INTO seo_settings VALUES ('SEO_TITLE','v33');
        CREATE INDEX content_entries_order ON seo_settings(value);",
        super::messages::v30(pg),
        include_str!("../../migrations/0031_seo_settings.sql")
    );
    macro_rules! check {
        ($open:expr) => {{
            let mut conn = $open;
            sqlx::raw_sql(&fixture).execute(&mut conn).await?;
            let version = "SELECT version FROM rosetta_rust_schema";
            assert!(Database::connect(url).await.is_err());
            assert_eq!(
                sqlx::query_scalar::<_, i32>(version)
                    .fetch_one(&mut conn)
                    .await?,
                33
            );
            sqlx::query("DROP INDEX content_entries_order")
                .execute(&mut conn)
                .await?;
            round_trip(url).await?;
            assert_eq!(
                sqlx::query_scalar::<_, i32>(version)
                    .fetch_one(&mut conn)
                    .await?,
                crate::schema::latest_version()
            );
            sqlx::query("DROP INDEX content_entries_order")
                .execute(&mut conn)
                .await?;
            assert!(Database::connect(url).await.is_err());
        }};
    }
    if pg {
        check!(sqlx::PgConnection::connect(url).await?);
    } else {
        check!(sqlx::SqliteConnection::connect(url).await?);
    }
    Ok(())
}

async fn round_trip(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    assert!(
        db.seo_settings()
            .await?
            .contains(&("SEO_TITLE".into(), "v33".into()))
    );
    let start = "2030-02-03T00:00:00.000000Z";
    let end = "2030-02-03T00:00:00.000002Z";
    let mut draft = Entry::<Announcement>::new(start);
    draft.fields.title = "Scheduled".into();
    draft.fields.content = "Fixture".into();
    draft.start_time = Some(start.into());
    draft.end_time = Some(end.into());
    let mut notice = db.save_entry(&draft).await?.unwrap();
    let mut slide = Entry::<Hero>::new(start);
    slide.fields.media_url = "/fixture.jpg".into();
    slide.is_active = false;
    let hero = db.save_entry(&slide).await?.unwrap();
    assert!(!db.delete_entry::<Hero>(notice.id).await?);
    assert!(db.entry::<Announcement>(hero.id).await?.is_none());
    drop(db);
    let db = Database::connect(url).await?;
    for (at, count) in [
        ("2030-02-02T23:59:59.999999Z", 0),
        (start, 1),
        (end, 1),
        ("2030-02-03T00:00:00.000003Z", 0),
    ] {
        assert_eq!(
            db.entries::<Announcement>(Audience::Public(at))
                .await?
                .len(),
            count
        );
    }
    assert!(
        db.entries::<Hero>(Audience::Public(start))
            .await?
            .is_empty()
    );
    let slides = db.entries::<Hero>(Audience::Staff(Some(false))).await?;
    assert_eq!(slides[0].fields.media_url, "/fixture.jpg");
    notice.sort_order = 9;
    assert!(db.save_entry(&notice).await?.is_some());
    notice.sort_order = 4;
    assert!(db.save_entry(&notice).await?.is_none());
    assert_eq!(
        db.entry::<Announcement>(notice.id)
            .await?
            .unwrap()
            .sort_order,
        9
    );
    assert!(db.delete_entry::<Hero>(hero.id).await?);
    Ok(())
}
