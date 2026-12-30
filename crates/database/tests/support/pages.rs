use anyhow::Result;
use rosetta_database::content_types::{Definition, Removal};
use rosetta_database::{
    Database,
    pages::{PageData, PageWrite},
};
use sqlx::Connection;

fn v36(pg: bool) -> String {
    macro_rules! scripts {
        ($dir:literal) => {
            [
                include_str!(concat!("../../migrations/", $dir, "/0032_media.sql")),
                include_str!(concat!("../../migrations/", $dir, "/0033_gallery.sql")),
                include_str!(concat!(
                    "../../migrations/",
                    $dir,
                    "/0034_content_entries.sql"
                )),
                include_str!(concat!("../../migrations/", $dir, "/0036_interaction.sql")),
            ]
            .join("\n")
        };
    }
    format!(
        "{} {} {} INSERT INTO seo_settings VALUES ('SEO_TITLE','v36');
        CREATE INDEX post_content_type ON seo_settings(value);",
        super::messages::v30(pg),
        include_str!("../../migrations/0031_seo_settings.sql"),
        if pg {
            scripts!("postgres")
        } else {
            scripts!("sqlite")
        }
    )
}

pub async fn upgrade(url: &str, pg: bool) -> Result<()> {
    let fixture = v36(pg);
    macro_rules! check {
        ($open:expr) => {{
            let mut conn = $open;
            sqlx::raw_sql(&fixture).execute(&mut conn).await?;
            let marker = "SELECT version FROM rosetta_rust_schema";
            let failed = Database::connect(url).await.err().unwrap();
            assert!(failed.to_string().contains("migration 37"), "{failed:#}");
            assert_eq!(sqlx::query_scalar::<_,i32>(marker).fetch_one(&mut conn).await?,36);
            sqlx::query("DROP INDEX post_content_type").execute(&mut conn).await?;
            let db = Database::connect(url).await?;
            assert_eq!(sqlx::query_scalar::<_,i32>(marker).fetch_one(&mut conn).await?,crate::schema::latest_version());
            assert!(db.seo_settings().await?.contains(&("SEO_TITLE".into(),"v36".into())));
            exercise_pages(&db).await?;
            let mut data=Definition{key:"book".into(),name:"Book".into(),..Default::default()};
            let first=db.save_content_type(&data,None).await?.unwrap();
            assert!(db.save_content_type(&data,None).await?.is_none());
            sqlx::query("INSERT INTO post_content_types(post_id,type_id) SELECT id,$1 FROM posts ORDER BY id LIMIT 1")
                .bind(first.id).execute(&mut conn).await?;
            assert_eq!(db.content_types().await?[0].posts_count,1);
            data.name="Novel".into();
            let updated=db.save_content_type(&data,Some((first.id,first.revision))).await?.unwrap();
            assert_eq!(updated.posts_count,1);
            assert_eq!(db.delete_content_type(updated.id,updated.revision).await?,Removal::InUse(1));
            sqlx::query("UPDATE content_types SET fields=$1").bind(r#"[{"key":"k","label":"valid"},{"bad":"invalid"}]"#)
                .execute(&mut conn).await?;
            assert_eq!(db.content_type("book").await?.unwrap().definition.fields.len(),1);
            sqlx::query("DELETE FROM post_content_types").execute(&mut conn).await?;
            assert_eq!(db.delete_content_type(updated.id,updated.revision).await?,Removal::Deleted);
            drop(db);
            let db = Database::connect(url).await?;
            let deleted=db.deleted_pages(10,0).await?;
            assert_eq!(deleted.len(),1);
            sqlx::query("UPDATE page_trash SET expires_at=0").execute(&mut conn).await?;
            assert!(db.deleted_pages(10,0).await?.is_empty());
            assert!(matches!(db.restore_page(deleted[0].id,NOW).await?,PageWrite::Missing));
            db.prune_page_trash().await?;
            assert_eq!(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM page_trash").fetch_one(&mut conn).await?,0);
            drop(db);
            sqlx::raw_sql("DROP INDEX standalone_slug; CREATE INDEX standalone_slug ON standalone_pages(slug);")
                .execute(&mut conn).await?;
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

const NOW: &str = "2030-01-01T00:00:00.000000Z";

async fn exercise_pages(db: &Database) -> Result<()> {
    let mut data = PageData {
        slug: "笔记".into(),
        title: [("zh".into(), "标题".into())].into(),
        content: [("en".into(), "<script>fixture</script>".into())].into(),
        status: "draft".into(),
    };
    let PageWrite::Saved(first) = db.save_page(&data, None, NOW).await? else {
        panic!()
    };
    assert!(matches!(
        db.save_page(&data, None, NOW).await?,
        PageWrite::Occupied
    ));
    assert!(db.standalone_page("笔记", false).await?.is_none());
    assert_eq!(db.standalone_pages(true, 1, 10).await?.total, 1);
    data.status = "published".into();
    let prior = Some((first.id, first.revision));
    assert!(matches!(
        db.save_page(&data, prior, NOW).await?,
        PageWrite::Saved(_)
    ));
    assert!(matches!(
        db.save_page(&data, prior, NOW).await?,
        PageWrite::Missing
    ));
    assert_eq!(db.standalone_pages(false, 1, 10).await?.total, 1);
    assert!(db.trash_page(first.id, -1, NOW).await.is_err());
    assert!(db.page_by_id(first.id).await?.is_some());
    let trash = db.trash_page(first.id, 1, NOW).await?.unwrap();
    let PageWrite::Saved(other) = db.save_page(&data, None, NOW).await? else {
        panic!()
    };
    assert!(matches!(
        db.restore_page(trash, NOW).await?,
        PageWrite::Occupied
    ));
    data.slug = "changed".into();
    db.save_page(&data, Some((other.id, other.revision)), NOW)
        .await?;
    let PageWrite::Saved(back) = db.restore_page(trash, NOW).await? else {
        panic!()
    };
    assert_ne!(first.id, back.id);
    assert_eq!(back.data.content, data.content);
    assert_eq!(back.data.status, "published");
    assert_eq!(back.data.slug, "笔记");
    assert!(matches!(
        db.restore_page(trash, NOW).await?,
        PageWrite::Missing
    ));
    db.trash_page(back.id, 1, NOW).await?;
    Ok(())
}
