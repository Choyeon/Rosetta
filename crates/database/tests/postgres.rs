//! Opt in with ROSETTA_TEST_POSTGRES_URL and `cargo test -p rosetta-database
//! --test postgres -- --ignored`. Use a disposable local PostgreSQL 13+ instance
//! with CREATEDB. Always connect to postgres for scratch database management.

#[path = "support/adjacent.rs"]
mod adjacent;
#[path = "support/by_id.rs"]
mod by_id;
#[path = "support/hot.rs"]
mod hot;
#[path = "support/schema.rs"]
mod schema;
#[path = "support/seo.rs"]
mod seo;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn seo_scores_rank_published_posts_before_pagination() -> Result<()> {
    isolated(|url| async move { seo::scores(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn hot_window_backfill_visibility_and_limit() -> Result<()> {
    isolated(|url| async move { hot::ranking(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn hot_views_are_atomic_and_follow_the_original_article() -> Result<()> {
    isolated(|url| async move { hot::reads(&url).await }).await
}

#[path = "support/recommended.rs"]
mod recommended;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn recommended_paging_exploration_and_home_deduplication() -> Result<()> {
    isolated(|url| async move { recommended::pagination(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn recommended_live_visibility_and_reuse() -> Result<()> {
    isolated(|url| async move { recommended::visibility(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn recommended_reader_weights_and_paging() -> Result<()> {
    isolated(|url| async move { recommended::weights(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn recommended_reader_visibility_clear_and_reuse() -> Result<()> {
    isolated(|url| async move { recommended::reader_lifecycle(&url).await }).await
}

#[path = "support/similar.rs"]
mod similar;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn by_id_and_slug_cache_keys_track_publication_time() -> Result<()> {
    isolated(|url| async move { by_id::publication_time(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn by_id_tracks_the_current_row_only() -> Result<()> {
    isolated(|url| async move { by_id::lifecycle(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn by_id_reads_body_and_terms_from_one_snapshot() -> Result<()> {
    isolated(|url| async move { by_id::snapshots(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn similar_rechecks_visibility_versions_and_slug_ownership() -> Result<()> {
    isolated(|url| async move { similar::visibility(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn similar_engagement_tracks_only_the_live_publication() -> Result<()> {
    isolated(|url| async move { similar::engagement(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn similar_bounds_matches_and_supplements_in_utc_order() -> Result<()> {
    isolated(|url| async move { similar::bounds(&url).await }).await
}
#[path = "support/draft_flows.rs"]
mod draft_flows;
#[path = "support/lifecycle.rs"]
mod lifecycle;
#[path = "support/scheduling.rs"]
mod scheduling;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn adjacent_follows_public_utc_order_across_connections() -> Result<()> {
    isolated(|url| async move { adjacent::timeline(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn competing_timers_commit_one_release_and_one_revision() -> Result<()> {
    isolated(|url| async move { scheduling::race(&installed(&url).await?).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn editing_and_lifecycle_transitions_revoke_approval() -> Result<()> {
    isolated(|url| async move { scheduling::revoke(&installed(&url).await?).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn v5_rollback_restores_drafts_and_allows_retry() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        for sql in [
            include_str!("../migrations/postgres/0001_initial.sql"),
            include_str!("../migrations/0002_taxonomies.sql"),
            include_str!("../migrations/postgres/0003_revisions.sql"),
            include_str!("../migrations/0004_drafts.sql"),
            include_str!("../migrations/0005_post_lifecycle.sql"),
            "INSERT INTO site VALUES (1, 'Notebook');
             INSERT INTO users VALUES (1, 'original', 'original-hash');
             UPDATE draft_clock SET version = 23;
             INSERT INTO post_drafts VALUES ('notes',1,NULL,NULL,23,'Title','Text','2025-01-01 12:00:00');
             CREATE INDEX post_drafts_due ON posts(slug)",
        ] { sqlx::raw_sql(sql).execute(&mut conn).await?; }
        assert!(Database::connect(&url).await.is_err());
        let state:(i32,bool) = sqlx::query_as("SELECT version, EXISTS(SELECT 1 FROM information_schema.columns
            WHERE table_name='post_drafts' AND column_name='scheduled_at') FROM rosetta_rust_schema")
            .fetch_one(&mut conn).await?;
        assert_eq!(state,(5,false));
        sqlx::query("DROP INDEX post_drafts_due").execute(&mut conn).await?;
        let db=Database::connect(&url).await?;
        let draft=db.draft("notes").await?.unwrap();
        assert_eq!(draft.version,23);
        assert_eq!(draft.body,"Text");
        assert!(draft.scheduled_at.is_none());
        assert!(db.schedule_draft("notes",23,Some("2032-01-01T00:00:00.000000000Z")).await?.is_some());
        drop(db);
        let db=Database::connect(&url).await?;
        assert_eq!(db.scheduled(1,0).await?[0].slug,"notes");
        assert_eq!(sqlx::query_scalar::<_,i32>("SELECT version FROM rosetta_rust_schema").fetch_one(&mut conn).await?,schema::latest_version());
        Ok(())
    }).await
}

use std::env;

use anyhow::{Context, Result, ensure};
use rosetta_database::{Database, Kind, Term, UnknownTerm};
use sqlx::{ConnectOptions, Connection, PgConnection, postgres::PgConnectOptions};
use tokio::task::LocalSet;

async fn installed(url: &str) -> Result<Database> {
    let db = Database::connect(url).await?;
    db.install("Journal", "owner", "test-hash").await?;
    Ok(db)
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn withdrawal_republishes_a_private_copy_with_original_date() -> Result<()> {
    isolated(|url| async move { lifecycle::withdrawal(&installed(&url).await?).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn pending_edits_and_history_survive_trash_and_withdrawal() -> Result<()> {
    isolated(|url| async move { lifecycle::pending_edits(&installed(&url).await?).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn slug_reuse_and_explicit_purge_preserve_newer_entries() -> Result<()> {
    isolated(|url| async move { lifecycle::reuse(&installed(&url).await?).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn concurrent_trash_moves_and_restores_have_one_winner() -> Result<()> {
    isolated(|url| async move { lifecycle::conflicting_writes(&installed(&url).await?).await })
        .await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn v4_upgrade_rolls_back_then_restores_precise_timestamps_and_prunes_expired_history()
-> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        for sql in [
            include_str!("../migrations/postgres/0001_initial.sql"),
            include_str!("../migrations/0002_taxonomies.sql"),
            include_str!("../migrations/postgres/0003_revisions.sql"),
            include_str!("../migrations/0004_drafts.sql"),
            "INSERT INTO site VALUES (1, 'Notebook');
             INSERT INTO users VALUES (1, 'original', 'original-hash');
             INSERT INTO posts (author_id, slug, title, body, excerpt, word_count, published_at)
                 VALUES (1, 'notes', '笔记', 'Body', 'Body', 1, '2024-03-01 08:59:59.999999+09');
             INSERT INTO post_revisions (post_slug,revision_number,title,body,word_count,saved_at)
                 VALUES ('notes',1,'Earlier','Original',1,'2025-01-01 00:00:00.123456+00');
             UPDATE draft_clock SET version = 23;
             INSERT INTO post_drafts VALUES ('notes', 1, 'notes', 'reviewed', 23, 'Private', 'Text', '2024-04-01 12:00:00');
             CREATE INDEX trash_terms ON posts(slug)",
        ] {
            sqlx::raw_sql(sql).execute(&mut conn).await?;
        }
        assert!(Database::connect(&url).await.is_err());
        let marker: (i32, bool) = sqlx::query_as(
            "SELECT version, to_regclass('post_trash') IS NULL FROM rosetta_rust_schema",
        ).fetch_one(&mut conn).await?;
        assert_eq!(marker, (4, true));
        sqlx::query("DROP INDEX trash_terms").execute(&mut conn).await?;
        let db = Database::connect(&url).await?;
        assert_eq!(db.post("notes").await?.unwrap().generation, 0);
        assert_eq!(db.draft_version("notes").await?, Some(23));
        let id = db.trash_post("notes", Some(23)).await?.unwrap();
        drop(db);
        let db = Database::connect(&url).await?;
        assert_eq!(db.restore_trash(id).await?.as_deref(), Some("notes"));
        let precise: bool = sqlx::query_scalar(
            "SELECT published_at = '2024-02-29 23:59:59.999999+00'
                 AND saved_at = '2025-01-01 00:00:00.123456+00'
             FROM posts JOIN post_revisions ON posts.slug = post_revisions.post_slug",
        ).fetch_one(&mut conn).await?;
        assert!(precise);
        assert_eq!(db.draft("notes").await?.unwrap().base_version.as_deref(), Some("reviewed"));
        let new = db.trash_post("notes", db.draft_version("notes").await?).await?.unwrap();
        assert!(new > id);
        sqlx::query("UPDATE post_trash SET expires_at = '2000-01-01 00:00:00'").execute(&mut conn).await?;
        assert_eq!(db.restore_trash(new).await?, None);
        assert_eq!(db.empty_trash(new).await?, 0);
        assert!(!db.purge_trash(new).await?);
        assert_eq!(db.prune_trash().await?, 1);
        let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM trash_revisions").fetch_one(&mut conn).await?;
        assert_eq!(remaining, 0);
        Ok(())
    }).await
}

async fn isolated<F>(test: impl FnOnce(String) -> F) -> Result<()>
where
    F: Future<Output = Result<()>> + 'static,
{
    // Bound simultaneous pools on small disposable servers. Operations inside
    // each test still race over independent connections.
    static DATABASES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let _slot = DATABASES.acquire().await?;
    let url = env::var("ROSETTA_TEST_POSTGRES_URL").context("set ROSETTA_TEST_POSTGRES_URL")?;
    let options = url.parse::<PgConnectOptions>()?;
    ensure!(
        (url.starts_with("postgres://") || url.starts_with("postgresql://"))
            && options.get_host() == "127.0.0.1"
            && options.get_socket().is_none(),
        "use a disposable PostgreSQL instance at 127.0.0.1"
    );
    let mut admin = options.clone().database("postgres").connect().await?;
    let suffix: String = sqlx::query_scalar("SELECT replace(gen_random_uuid()::text, '-', '')")
        .fetch_one(&mut admin)
        .await?;
    ensure!(suffix.len() == 32 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let name = format!("rosetta_it_{suffix}");
    let target = options.database(&name).to_url_lossy();
    sqlx::query(&format!("CREATE DATABASE {name} TEMPLATE template0"))
        .execute(&mut admin)
        .await?;

    // Join before propagating errors so a failed assertion still releases the database.
    let tasks = LocalSet::new();
    let result = tasks
        .run_until(tasks.spawn_local(test(target.into())))
        .await;
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&mut admin)
        .await?;
    result?
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn concurrent_draft_writes_and_direct_creation_have_one_winner() -> Result<()> {
    isolated(|url| async move {
        let db = Database::connect(&url).await?;
        db.install("Journal", "owner", "test-hash").await?;
        draft_flows::concurrent_writes(&db).await
    })
    .await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn v3_upgrade_preserves_revisions_and_publishes_drafts_atomically() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        for sql in [
            include_str!("../migrations/postgres/0001_initial.sql"),
            include_str!("../migrations/0002_taxonomies.sql"),
            include_str!("../migrations/postgres/0003_revisions.sql"),
            "INSERT INTO site VALUES (1, 'Journal');
             INSERT INTO users VALUES (1, 'owner', 'test-hash');
             INSERT INTO posts (author_id, slug, title, body, excerpt, word_count)
                VALUES (1, 'original', 'Original', 'Original', 'Original', 1);
             INSERT INTO post_revisions (post_slug, revision_number, title, body, word_count)
                VALUES ('original', 1, 'Earlier', 'Saved', 1);
             CREATE INDEX draft_terms ON posts(slug)",
        ] {
            sqlx::raw_sql(sql).execute(&mut conn).await?;
        }
        assert!(Database::connect(&url).await.is_err());
        let marker: (i32, bool) = sqlx::query_as(
            "SELECT version, to_regclass('post_drafts') IS NULL FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(marker, (3, true));
        sqlx::query("DROP INDEX draft_terms")
            .execute(&mut conn)
            .await?;
        let db = Database::connect(&url).await?;
        assert_eq!(db.revision("original", 1).await?.unwrap().body, "Saved");
        assert!(db.delete("original").await?);
        draft_flows::publish_transaction(&db).await
    })
    .await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn legacy_database_remains_unchanged() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(
            "CREATE TABLE alembic_version (version_num TEXT);
             INSERT INTO alembic_version VALUES ('legacy')",
        )
        .execute(&mut conn)
        .await?;
        assert!(Database::connect(&url).await.is_err());
        let tables: Vec<String> = sqlx::query_scalar(
            "SELECT tablename FROM pg_tables WHERE schemaname = current_schema()",
        )
        .fetch_all(&mut conn)
        .await?;
        assert_eq!(tables, ["alembic_version"]);
        let version: String = sqlx::query_scalar("SELECT version_num FROM alembic_version")
            .fetch_one(&mut conn)
            .await?;
        assert_eq!(version, "legacy");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn v1_migration_rolls_back_then_preserves_content_and_utc_archives() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(include_str!("../migrations/postgres/0001_initial.sql"))
            .execute(&mut conn)
            .await?;
        sqlx::raw_sql(
            "INSERT INTO site VALUES (1, 'Journal');
             INSERT INTO users VALUES (1, 'owner', 'original-hash');
             INSERT INTO posts (author_id, slug, title, body, excerpt, word_count, published_at)
             VALUES (1, 'leap', 'Leap day', '春天', '春天', 2, '2024-03-01 00:30:00+01'),
                    (1, 'march', 'March', 'March', 'March', 1, '2024-03-01 00:00:00+00');
             CREATE INDEX post_terms_by_term ON posts(slug)",
        )
        .execute(&mut conn)
        .await?;
        assert!(Database::connect(&url).await.is_err());
        let marker: (i32, bool) =
            sqlx::query_as("SELECT version, to_regclass('terms') IS NULL FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?;
        assert_eq!(marker, (1, true));
        sqlx::query("DROP INDEX post_terms_by_term")
            .execute(&mut conn)
            .await?;

        drop(Database::connect(&url).await?);
        let db = Database::connect(&url).await?;
        let version: i32 = sqlx::query_scalar("SELECT version FROM rosetta_rust_schema")
            .fetch_one(&mut conn)
            .await?;
        assert_eq!(version, schema::latest_version());
        assert_eq!(db.site_name().await?.as_deref(), Some("Journal"));
        assert_eq!(
            db.password_hash("owner").await?.as_deref(),
            Some("original-hash")
        );
        let leap = db.post("leap").await?.unwrap();
        assert_eq!(leap.body, "春天");
        assert_eq!(leap.published_at, "2024-02-29 23:30:00");
        assert_eq!(db.archive_counts(None, None).await?[0].count, 2);
        let counts = db.archive_counts(Some(2024), Some(2)).await?;
        assert_eq!(counts[0].months[0].month, 2);
        assert_eq!(counts[0].count, 1);
        let february = db.archive_posts(2024, Some(2), 20, 0).await?;
        assert_eq!(february.len(), 1);
        assert_eq!(february[0].slug, "leap");
        assert_eq!(db.archive_posts(2024, None, 1, 0).await?[0].slug, "march");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn concurrent_first_connections_install_the_schema_once() -> Result<()> {
    isolated(|url| async move {
        let (first, second) = tokio::try_join!(Database::connect(&url), Database::connect(&url))?;
        first.install("Notebook", "owner", "test-hash").await?;
        assert_eq!(second.site_name().await?.as_deref(), Some("Notebook"));
        assert!(second.terms(Kind::Tag).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn concurrent_updates_keep_an_unbroken_per_post_history() -> Result<()> {
    isolated(|url| async move {
        let db = Database::connect(&url).await?;
        db.install("Journal", "owner", "test-hash").await?;
        db.publish("one", "One", "Original").await?;
        let (a, b) = tokio::join!(
            db.update("one", "One", "First"),
            db.update("one", "One", "Second")
        );
        assert!(a? && b?);
        let rows = db.revisions("one", 10, 0).await?;
        assert_eq!(
            rows.iter().map(|r| r.revision_number).collect::<Vec<_>>(),
            [2, 1]
        );
        assert_eq!(rows[0].saved_at.len(), 19);
        let intermediate = db.revision("one", rows[0].id).await?.unwrap();
        let current = db.post("one").await?.unwrap();
        assert!(matches!(
            (intermediate.body.as_str(), current.body.as_str()),
            ("First", "Second") | ("Second", "First")
        ));
        assert_eq!(
            db.revision("one", rows[1].id).await?.unwrap().body,
            "Original"
        );
        assert!(db.update("one", &current.title, &current.body).await?);
        assert_eq!(db.revisions("one", 10, 0).await?.len(), 2);
        assert!(db.delete("one").await?);
        assert!(db.revisions("one", 10, 0).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn local_new_year_writes_split_at_utc_midnight_to_the_microsecond() -> Result<()> {
    isolated(|url| async move {
        let db = Database::connect(&url).await?;
        db.install("Journal", "owner", "test-hash").await?;
        // Unzoned timestamps below use the writer's time zone, independently of SQLx's UTC pool.
        let mut writer = PgConnection::connect(&url).await?;
        sqlx::raw_sql(
            "SET TIME ZONE 'Asia/Tokyo';
             INSERT INTO posts (author_id, slug, title, body, excerpt, word_count, published_at)
             VALUES (1, 'before', 'Before', 'A', 'A', 1, '2025-01-01 08:59:59.999999'),
                    (1, 'after', 'After', 'B', 'B', 1, '2025-01-01 09:00:00')",
        )
        .execute(&mut writer)
        .await?;
        let years = db.archive_counts(None, None).await?;
        assert_eq!(years.len(), 2);
        for (row, year, month, slug) in [
            (&years[0], 2025, 1, "after"),
            (&years[1], 2024, 12, "before"),
        ] {
            assert_eq!((row.year, row.count, row.months[0].month), (year, 1, month));
            for period in [None, Some(month)] {
                let posts = db.archive_posts(year, period, 20, 0).await?;
                assert_eq!(posts.len(), 1);
                assert_eq!(posts[0].slug, slug);
            }
        }
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn fresh_site_saves_filters_and_cascades_post_terms_atomically() -> Result<()> {
    isolated(|url| async move {
        let db = Database::connect(&url).await?;
        assert!(db.site_name().await?.is_none());
        db.install("Blog", "author", "test-hash").await?;
        assert!(db.install("Other", "other", "other-hash").await.is_err());
        let mut term = Term {
            slug: "notes".into(),
            name: "笔记".into(),
            name_en: "Notes".into(),
            ..Term::default()
        };
        for kind in Kind::ALL {
            assert!(db.create_term(kind, &term).await?);
            assert!(!db.create_term(kind, &term).await?);
        }
        let tags = [term.slug.clone(), term.slug.clone()];
        assert!(
            db.publish_with_terms("first", "First", "Hello", Some("notes"), Some(&tags))
                .await?
        );
        assert!(
            db.publish_with_terms("second", "Second", "World", None, Some(&tags))
                .await?
        );
        assert_eq!(db.terms(Kind::Tag).await?[0].count, 2);
        assert_eq!(db.term(Kind::Category, "notes").await?.unwrap().count, 1);
        let matched = db
            .filtered_posts(Some("notes"), Some("notes"), 20, 0)
            .await?;
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].slug, "first");
        assert_eq!(matched[0].tags.len(), 1);
        assert_eq!(matched[0].category.as_ref().unwrap().name_en, "Notes");

        let err = db
            .update_with_terms(
                "first",
                "Changed",
                "Oops",
                Some(""),
                Some(&["absent".into()]),
            )
            .await
            .unwrap_err();
        assert!(err.is::<UnknownTerm>());
        term.name_en = "Field notes".into();
        assert!(db.update_term(Kind::Tag, &term).await?);
        let first = db.post("first").await?.unwrap();
        assert_eq!(first.body, "Hello");
        assert_eq!(first.category.unwrap().name_en, "Notes");
        assert_eq!(first.tags[0].name_en, "Field notes");
        assert!(db.delete_term(Kind::Category, "notes").await?);
        assert!(db.post("first").await?.unwrap().category.is_none());
        assert!(db.delete("second").await?);
        assert_eq!(db.terms(Kind::Tag).await?[0].count, 1);
        assert_eq!(db.sitemap_posts().await?.len(), 1);
        Ok(())
    })
    .await
}

#[path = "support/batch.rs"]
mod batch;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn batch_rolls_back_after_partial_write_and_races_only_once() -> Result<()> {
    isolated(|url| async move { batch::rollback(&installed(&url).await?).await }).await
}
#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn batch_publish_preserves_schedules_on_conflict() -> Result<()> {
    isolated(|url| async move { batch::scheduled(&installed(&url).await?).await }).await
}
#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn v6_batch_upgrade_rollback_and_retry() -> Result<()> {
    isolated(|url| async move {
        let mut conn=PgConnection::connect(&url).await?;
        for script in [
            include_str!("../migrations/postgres/0001_initial.sql"),
            include_str!("../migrations/0002_taxonomies.sql"),
            include_str!("../migrations/postgres/0003_revisions.sql"),
            include_str!("../migrations/0004_drafts.sql"),
            include_str!("../migrations/0005_post_lifecycle.sql"),
            include_str!("../migrations/0006_scheduled_posts.sql"),
            "INSERT INTO users VALUES(1,'owner','test-hash');
             UPDATE draft_clock SET version=23;
             INSERT INTO post_drafts VALUES ('notes',1,NULL,NULL,23,'Title','Body','2025-01-01 12:00:00','2096-02-29T23:59:59.125000000Z');
             CREATE INDEX post_keys_latest ON posts(slug)"
        ]{sqlx::raw_sql(script).execute(&mut conn).await?;}
        assert!(Database::connect(&url).await.is_err());
        let state:(i32,bool)=sqlx::query_as("SELECT version,to_regclass('post_keys') IS NULL FROM rosetta_rust_schema").fetch_one(&mut conn).await?;
        assert_eq!(state,(6,true));
        sqlx::query("DROP INDEX post_keys_latest").execute(&mut conn).await?;
        let db=Database::connect(&url).await?;
        let row=db.management_posts(rosetta_database::batch::Filter::Scheduled,1,0).await?.pop().unwrap();
        assert_eq!(row.draft_version,Some(23));
        drop(db);
        let db=Database::connect(&url).await?;
        assert_eq!(db.selected_posts(&[row.id]).await?[0].slug,"notes");
        Ok(())
    }).await
}

#[path = "support/users.rs"]
mod users;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn concurrent_access_updates_have_one_winner() -> Result<()> {
    isolated(|url| async move { users::permissions(&installed(&url).await?).await }).await
}
#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn drafts_timers_bulk_and_trash_preserve_author() -> Result<()> {
    isolated(|url| async move { users::authorship(&installed(&url).await?).await }).await
}
#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn user_directory_filters_before_count_and_limit() -> Result<()> {
    isolated(|url| async move { users::directory(&installed(&url).await?).await }).await
}
#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn password_reset_protects_owner_and_only_one_version_wins() -> Result<()> {
    isolated(|url| async move { users::reset(&installed(&url).await?).await }).await
}
#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn v7_account_upgrade_rolls_back_then_retries() -> Result<()> {
    isolated(|url|async move {
        let mut conn=PgConnection::connect(&url).await?;
        for script in [
            include_str!("../migrations/postgres/0001_initial.sql"),
            include_str!("../migrations/0002_taxonomies.sql"),
            include_str!("../migrations/postgres/0003_revisions.sql"),
            include_str!("../migrations/0004_drafts.sql"),
            include_str!("../migrations/0005_post_lifecycle.sql"),
            include_str!("../migrations/0006_scheduled_posts.sql"),
            include_str!("../migrations/0007_batch.sql"),
            "INSERT INTO site VALUES(1,'Journal');
             INSERT INTO users VALUES(1,'original','fixture');
             CREATE INDEX drafts_by_author ON posts(slug)"
        ]{sqlx::raw_sql(script).execute(&mut conn).await?;}
        assert!(Database::connect(&url).await.is_err());
        let state:(i32,bool,bool)=sqlx::query_as("SELECT version,to_regclass('posts_by_author') IS NULL,
             NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='role')
             FROM rosetta_rust_schema").fetch_one(&mut conn).await?;
        assert_eq!(state,(7,true,true));
        sqlx::query("DROP INDEX drafts_by_author").execute(&mut conn).await?;
        let db=Database::connect(&url).await?;
        assert_eq!(db.user(1).await?.unwrap().role,rosetta_database::Role::SuperAdmin);
        drop(db);
        let db=Database::connect(&url).await?;
        assert_eq!(db.user(1).await?.unwrap().username,"original");
        Ok(())
    }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn unique_identity_and_filtered_profile_search() -> Result<()> {
    isolated(|url| async move { users::profiles(&installed(&url).await?).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn concurrent_profile_writes_keep_sessions_but_invalidate_old_forms() -> Result<()> {
    isolated(|url| async move { users::profile_race(&installed(&url).await?).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn v8_profile_migration_rollback_retry_restart_and_missing_index() -> Result<()> {
    isolated(|url|async move {
        let mut conn=PgConnection::connect(&url).await?;
        for script in [
            include_str!("../migrations/postgres/0001_initial.sql"),
            include_str!("../migrations/0002_taxonomies.sql"),
            include_str!("../migrations/postgres/0003_revisions.sql"),
            include_str!("../migrations/0004_drafts.sql"),
            include_str!("../migrations/0005_post_lifecycle.sql"),
            include_str!("../migrations/0006_scheduled_posts.sql"),
            include_str!("../migrations/0007_batch.sql"),
            "INSERT INTO site VALUES(1,'Journal');
             INSERT INTO users VALUES(1,'original','fixture');
             INSERT INTO posts(author_id,slug,title,body,excerpt,word_count) VALUES(1,'notes','Old','Old','Old',1);",
            include_str!("../migrations/0008_users.sql"),
            "INSERT INTO users(id,username,password_hash,role,is_active,is_banned,version)
             VALUES(2,'other','fixture','editor',FALSE,TRUE,7);
             CREATE INDEX users_email_unique ON posts(slug)"
        ]{sqlx::raw_sql(script).execute(&mut conn).await?;}
        assert!(Database::connect(&url).await.is_err());
        let state:(i32,i64)=sqlx::query_as("SELECT version,(SELECT COUNT(*) FROM information_schema.columns WHERE table_name='users') FROM rosetta_rust_schema").fetch_one(&mut conn).await?;
        assert_eq!(state,(8,7));
        sqlx::query("DROP INDEX users_email_unique").execute(&mut conn).await?;
    let db=Database::connect(&url).await?;
    let mut p=db.user_profile(2).await?.unwrap();
    assert_eq!((p.user.version,p.user.session_version),(7,7));
    assert!(p.user.email.is_none() && p.user.nickname.is_none());
    assert!(!p.user.is_active && p.user.is_banned);
    assert_eq!(p.user.role,rosetta_database::Role::Editor);
    assert_eq!(p.avatar_source,"auto");
    assert_eq!(db.article_author("notes").await?,Some(1));
    assert!(db.password_hash("other").await?.as_deref()==Some("fixture"));
    p.user.email=Some("restored@example.test".into());
    p.bio=Some("行一\n行二".into());
    assert!(db.save_profile(&p).await?.is_ok());
    drop(db);
    let db=Database::connect(&url).await?;
    let saved=db.user_profile(2).await?.unwrap();
    assert_eq!((saved.user.version,saved.user.session_version),(8,7));
    assert_eq!(saved.user.email,p.user.email);
    assert_eq!(saved.bio,p.bio);
    drop(db);
        let version:i32=sqlx::query_scalar("SELECT version FROM rosetta_rust_schema").fetch_one(&mut conn).await?;
        assert_eq!(version,schema::latest_version());
        sqlx::query("DROP INDEX users_email_unique").execute(&mut conn).await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn preference_race() -> Result<()> {
    isolated(|url| async move { users::preference_race(&installed(&url).await?).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn public_authors() -> Result<()> {
    isolated(|url| async move { users::public_authors(&installed(&url).await?).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn upgraded_accounts_stay_private_until_the_owner_opts_in() -> Result<()> {
    isolated(|url| async move {
        let mut conn=PgConnection::connect(&url).await?;
        for sql in [
        include_str!("../migrations/postgres/0001_initial.sql"),
        include_str!("../migrations/0002_taxonomies.sql"),
        include_str!("../migrations/postgres/0003_revisions.sql"),
        include_str!("../migrations/0004_drafts.sql"),
        include_str!("../migrations/0005_post_lifecycle.sql"),
        include_str!("../migrations/0006_scheduled_posts.sql"),
        include_str!("../migrations/0007_batch.sql"),
        "INSERT INTO site VALUES(1,'Journal');
         INSERT INTO users VALUES(1,'original','fixture');
         INSERT INTO posts(author_id,slug,title,body,excerpt,word_count) VALUES(1,'notes','Old','Old','Old',1);",
        include_str!("../migrations/0008_users.sql"),
        include_str!("../migrations/0009_profiles.sql"),
        "UPDATE users SET email='before@example.test'; CREATE INDEX user_preferences ON posts(slug)"
    ] {sqlx::raw_sql(sql).execute(&mut conn).await?;}
        assert!(Database::connect(&url).await.is_err());
        let state:(i32,bool)=sqlx::query_as("SELECT version, EXISTS(SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='created_at') FROM rosetta_rust_schema").fetch_one(&mut conn).await?;
        assert_eq!(state,(9,false));
        sqlx::query("DROP INDEX user_preferences").execute(&mut conn).await?;
        users::upgraded_preferences(&url).await?;
        let marker:i32=sqlx::query_scalar("SELECT version FROM rosetta_rust_schema").fetch_one(&mut conn).await?;
        assert_eq!(marker,schema::latest_version());
        sqlx::query("ALTER TABLE user_preferences RENAME COLUMN show_email TO broken").execute(&mut conn).await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    }).await
}

#[path = "support/titles.rs"]
mod titles;
#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn concurrent_title_changes() -> Result<()> {
    isolated(|url| async move { titles::races(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn v10_title_rollback_retry_and_restart() -> Result<()> {
    isolated(|url|async move {
        let mut conn=PgConnection::connect(&url).await?;
        sqlx::raw_sql(&titles::v10(true)).execute(&mut conn).await?;
        assert!(Database::connect(&url).await.err().unwrap().to_string().contains("migration 11"));
        let state:(i32,bool,bool)=sqlx::query_as("SELECT version, to_regclass('user_titles') IS NULL,
            NOT EXISTS(SELECT 1 FROM information_schema.columns WHERE table_name='users' AND column_name='title_id')
            FROM rosetta_rust_schema").fetch_one(&mut conn).await?;
        assert_eq!(state,(10,true,true));
        sqlx::query("DROP INDEX users_title_id").execute(&mut conn).await?;
        titles::retry(&url).await?;
        assert_eq!(sqlx::query_scalar::<_,i32>("SELECT version FROM rosetta_rust_schema").fetch_one(&mut conn).await?,schema::latest_version());
        sqlx::query("DELETE FROM title_clock").execute(&mut conn).await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    }).await
}

#[path = "support/avatars.rs"]
mod avatars;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn avatar_claim_cleanup_and_races() -> Result<()> {
    isolated(|url| async move { avatars::changes(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn v11_avatar_rollback_retry_and_restart() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&avatars::v11(true))
            .execute(&mut conn)
            .await?;
        assert!(
            Database::connect(&url)
                .await
                .err()
                .unwrap()
                .to_string()
                .contains("migration 12")
        );
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,to_regclass('user_avatars') IS NULL FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (11, true));
        sqlx::query("DROP INDEX user_avatars_url")
            .execute(&mut conn)
            .await?;
        avatars::retry(&url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?,
            schema::latest_version()
        );
        sqlx::query("DROP INDEX user_avatars_url")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/views_upgrade.rs"]
mod views_upgrade;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn v13_hot_migration_rollback_retry_and_restart() -> Result<()> {
    isolated(|url| async move {
        let mut conn=PgConnection::connect(&url).await?;
        sqlx::raw_sql(&views_upgrade::fixture(true)).execute(&mut conn).await?;
        views_upgrade::fail(&url).await;
        let state:(i32,i64)=sqlx::query_as(
            "SELECT version,(SELECT COUNT(*) FROM information_schema.columns WHERE table_schema=current_schema()
             AND table_name IN ('posts','post_trash') AND column_name='views') FROM rosetta_rust_schema"
        ).fetch_one(&mut conn).await?;
        assert_eq!(state,(13,0));
        sqlx::raw_sql(views_upgrade::REPAIR).execute(&mut conn).await?;
        views_upgrade::retry(&url).await?;
        assert_eq!(sqlx::query_scalar::<_,i32>("SELECT version FROM rosetta_rust_schema").fetch_one(&mut conn).await?,schema::latest_version());
        Ok(())
    }).await
}

#[path = "support/covers.rs"]
mod covers;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn cover_avatar_atomicity_and_races() -> Result<()> {
    isolated(|url| async move { covers::changes(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn v12_cover_rollback_retry_and_restart() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&covers::v12(true)).execute(&mut conn).await?;
        assert!(
            Database::connect(&url)
                .await
                .err()
                .unwrap()
                .to_string()
                .contains("migration 13")
        );
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,to_regclass('user_covers') IS NULL FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (12, true));
        sqlx::query("DROP INDEX user_covers_url")
            .execute(&mut conn)
            .await?;
        covers::retry(&url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?,
            schema::latest_version()
        );
        sqlx::query("DROP INDEX user_covers_url")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/byline.rs"]
mod byline;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn article_byline_follows_committed_visibility_and_slug_reuse() -> Result<()> {
    isolated(|url| async move { byline::visibility(&url).await }).await
}

#[path = "support/history.rs"]
mod history;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn history_deduplicates_across_connections_and_isolates_accounts() -> Result<()> {
    isolated(|url| async move { history::concurrent_reads(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn history_tracks_the_original_through_reuse_and_restore() -> Result<()> {
    isolated(|url| async move { history::lifecycle(&url).await }).await
}

#[path = "support/history_upgrade.rs"]
mod history_upgrade;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn history_v14_rollback_retry_restart_and_index_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&history_upgrade::fixture(true))
            .execute(&mut conn)
            .await?;
        history_upgrade::fail(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,to_regclass('reading_history') IS NULL FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (14, true));
        sqlx::raw_sql(history_upgrade::REPAIR)
            .execute(&mut conn)
            .await?;
        history_upgrade::retry(&url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?,
            schema::latest_version()
        );
        sqlx::query("DROP INDEX history_live")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/likes_upgrade.rs"]
mod likes_upgrade;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn likes_v15_rollback_retry_restart_and_index_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&likes_upgrade::fixture(true))
            .execute(&mut conn)
            .await?;
        likes_upgrade::fail(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,to_regclass('post_likes') IS NULL FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (15, true));
        sqlx::raw_sql(likes_upgrade::REPAIR)
            .execute(&mut conn)
            .await?;
        likes_upgrade::retry(&url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?,
            schema::latest_version()
        );
        sqlx::query("DROP INDEX likes_live")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/likes.rs"]
mod likes;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn likes_serialize_toggles_and_isolate_readers() -> Result<()> {
    isolated(|url| async move { likes::concurrent(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn likes_follow_original_on_reuse_and_restore() -> Result<()> {
    isolated(|url| async move { likes::lifecycle(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn likes_change_public_rankings_and_page_by_publication() -> Result<()> {
    isolated(|url| async move { likes::ranking(&url).await }).await
}

#[path = "support/favorites_upgrade.rs"]
mod favorites_upgrade;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn favorites_v16_rollback_retry_restart_and_index_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&favorites_upgrade::fixture(true))
            .execute(&mut conn)
            .await?;
        favorites_upgrade::fail(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,to_regclass('favorites') IS NULL FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (16, true));
        sqlx::raw_sql(favorites_upgrade::REPAIR)
            .execute(&mut conn)
            .await?;
        favorites_upgrade::retry(&url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?,
            schema::latest_version()
        );
        sqlx::query("DROP INDEX favorites_live")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/favorites.rs"]
mod favorites;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn favorite_notes_compare_the_current_record_and_delete_only_the_owner_row() -> Result<()> {
    isolated(|url| async move { favorites::notes(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn favorites_preserve_record_identity_and_isolate_concurrent_readers() -> Result<()> {
    isolated(|url| async move { favorites::concurrent(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn favorites_follow_original_on_reuse_and_restore() -> Result<()> {
    isolated(|url| async move { favorites::lifecycle(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn folders_v17_rollback_retry_restart_and_index_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&favorites_upgrade::folder_fixture(true))
            .execute(&mut conn)
            .await?;
        favorites_upgrade::fail_folder_upgrade(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,to_regclass('favorite_folders') IS NULL AND NOT EXISTS(SELECT FROM information_schema.columns WHERE table_name='favorites' AND column_name='folder_id') FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (17, true));
        sqlx::raw_sql("DROP INDEX favorites_folder")
            .execute(&mut conn)
            .await?;
        favorites_upgrade::retry_folder_upgrade(&url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?,
            schema::latest_version()
        );
        sqlx::query("DROP INDEX favorites_folder")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn folder_counts_owner_lifecycle_and_concurrent_moves() -> Result<()> {
    isolated(|url| async move { favorites::folders(&url).await }).await
}

#[path = "support/my_posts.rs"]
mod my_posts;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn my_posts_follow_the_original_author_and_creation_time() -> Result<()> {
    isolated(|url| async move { my_posts::lifecycle(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn my_posts_v18_rollback_retry_restart_and_index_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&my_posts::fixture(true))
            .execute(&mut conn)
            .await?;
        my_posts::fail(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,to_regclass('posts_owner') IS NULL AND NOT EXISTS(SELECT FROM information_schema.columns WHERE table_schema=current_schema() AND table_name IN ('post_keys','post_trash') AND column_name='created_at') FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (18, true));
        sqlx::raw_sql("DROP INDEX drafts_owner")
            .execute(&mut conn)
            .await?;
        my_posts::retry(&url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?,
            schema::latest_version()
        );
        sqlx::query("DROP INDEX posts_owner")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/comments.rs"]
mod comments;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn comments_follow_the_original_publication_and_moderation() -> Result<()> {
    isolated(|url| async move { comments::lifecycle(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn comments_v19_rollback_retry_restart_and_index_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&comments::fixture(true))
            .execute(&mut conn)
            .await?;
        comments::fail(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,to_regclass('comments') IS NULL FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (19, true));
        sqlx::raw_sql("DROP INDEX comments_trash")
            .execute(&mut conn)
            .await?;
        comments::retry(&url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?,
            schema::latest_version()
        );
        sqlx::query("DROP INDEX comments_owner")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/moderation.rs"]
mod moderation;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn moderation_serializes_decisions_and_invalidates_recycled_forms() -> Result<()> {
    isolated(|url| async move { moderation::review(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn moderation_v20_rollback_retry_restart_and_index_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&moderation::fixture(true))
            .execute(&mut conn)
            .await?;
        moderation::fail(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema=current_schema() AND table_name='comments' AND column_name='version') FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (20, true));
        sqlx::raw_sql("DROP INDEX comments_thread")
            .execute(&mut conn)
            .await?;
        moderation::retry(&url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?,
            schema::latest_version()
        );
        sqlx::query("DROP INDEX comments_queue")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/decisions.rs"]
mod decisions;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn batch_checks_versions_before_any_write() -> Result<()> {
    isolated(|url| async move { decisions::decisions(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn author_delete_checks_ownership_before_version_and_recycles_once() -> Result<()> {
    isolated(|url| async move { decisions::author_only(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn author_removals_follow_withdrawn_originals_across_slug_reuse() -> Result<()> {
    isolated(|url| async move { decisions::author_recycling(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn independent_comments_follow_the_original_article_only() -> Result<()> {
    isolated(|url| async move { decisions::ownership(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn comment_trash_v21_rollback_retry_restart_and_index_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&decisions::fixture(true))
            .execute(&mut conn)
            .await?;
        decisions::fail(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,NOT EXISTS (SELECT 1 FROM information_schema.columns WHERE table_schema=current_schema() AND table_name='comment_trash') FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (21, true));
        sqlx::raw_sql("DROP INDEX comment_trash_expiry")
            .execute(&mut conn)
            .await?;
        let id = decisions::retry(&url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?,
            schema::latest_version()
        );
        sqlx::query("UPDATE comment_trash SET expires_at='2000-01-01 00:00:00'")
            .execute(&mut conn)
            .await?;
        decisions::expired(&url, id).await?;
        sqlx::query("DROP INDEX comment_trash_post")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/threads.rs"]
mod threads;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn public_tree_orders_full_sibling_sets_independently_of_previews() -> Result<()> {
    isolated(|url| async move { threads::public_tree(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn public_tree_requires_visible_article_and_root_and_masks_byline() -> Result<()> {
    isolated(|url| async move { threads::public_tree_visibility(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn replies_share_one_audience_for_previews_counts_and_pages() -> Result<()> {
    isolated(|url| async move { threads::visibility(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn replies_follow_the_original_and_promote_on_author_delete() -> Result<()> {
    isolated(|url| async move { threads::recycling(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn replies_respect_batch_snapshot_and_restore_order() -> Result<()> {
    isolated(|url| async move { threads::batch(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn replies_serialize_with_root_removal() -> Result<()> {
    isolated(|url| async move { threads::race(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn replies_v22_rollback_retry_restart_and_index_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&threads::fixture(true))
            .execute(&mut conn)
            .await?;
        threads::fail(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,NOT EXISTS (SELECT 1 FROM information_schema.columns
             WHERE table_schema=current_schema() AND table_name IN ('comments','comment_trash')
             AND column_name='parent_id') FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (22, true));
        sqlx::query("DROP INDEX comments_roots")
            .execute(&mut conn)
            .await?;
        threads::retry(&url).await?;
        sqlx::query("DROP INDEX comments_replies")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/comment_likes.rs"]
mod comment_likes;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn comment_likes_are_atomic_and_follow_publication_and_review() -> Result<()> {
    isolated(|url| async move { comment_likes::counters(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn comment_likes_survive_concurrent_removal_and_restore() -> Result<()> {
    isolated(|url| async move { comment_likes::recycling(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn comment_likes_v23_rollback_retry_restart_and_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&comment_likes::fixture(true))
            .execute(&mut conn)
            .await?;
        comment_likes::fail(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,NOT EXISTS (SELECT 1 FROM information_schema.columns
             WHERE table_schema=current_schema() AND table_name IN ('comments','comment_trash')
             AND column_name='likes_count') FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (23, true));
        sqlx::raw_sql(comment_likes::REPAIR)
            .execute(&mut conn)
            .await?;
        comment_likes::retry(&url).await?;
        assert!(
            sqlx::query("UPDATE comments SET likes_count=-1")
                .execute(&mut conn)
                .await
                .is_err()
        );
        sqlx::query("ALTER TABLE comment_trash ALTER COLUMN likes_count DROP DEFAULT")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/reactions.rs"]
mod reactions;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn reactions_deduplicate_and_count_only_the_current_readers_choices() -> Result<()> {
    isolated(|url| async move { reactions::ownership(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn reactions_follow_article_access_and_use_stricter_discussion_forms() -> Result<()> {
    isolated(|url| async move { reactions::visibility(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn reactions_survive_recycling_without_reattaching_cancelled_choices() -> Result<()> {
    isolated(|url| async move { reactions::recycling(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn reactions_v24_rollback_retry_restart_and_index_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&reactions::fixture(true))
            .execute(&mut conn)
            .await?;
        reactions::fail(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,to_regclass('comment_reactions') IS NULL FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (24, true));
        sqlx::raw_sql(reactions::REPAIR).execute(&mut conn).await?;
        reactions::retry(&url).await?;
        sqlx::raw_sql(reactions::DRIFT).execute(&mut conn).await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/reports.rs"]
mod reports;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn reports_serialize_duplicates_and_last_open_decisions() -> Result<()> {
    isolated(|url| async move { reports::ownership(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn reports_follow_article_access_and_use_stricter_discussion_forms() -> Result<()> {
    isolated(|url| async move { reports::visibility(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn reports_survive_recycling_with_history_and_flags() -> Result<()> {
    isolated(|url| async move { reports::recycling(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn reports_v25_rollback_retry_restart_and_index_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&reports::fixture(true))
            .execute(&mut conn)
            .await?;
        reports::fail(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,to_regclass('comment_reports') IS NULL FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (25, true));
        sqlx::raw_sql(reports::REPAIR).execute(&mut conn).await?;
        reports::retry(&url).await?;
        sqlx::raw_sql(reports::AGE).execute(&mut conn).await?;
        reports::aged(&url).await?;
        sqlx::raw_sql(reports::CLEAR_FLAG)
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        sqlx::raw_sql(reports::RESTORE_FLAG)
            .execute(&mut conn)
            .await?;
        Database::connect(&url).await?;
        sqlx::raw_sql(reports::DRIFT).execute(&mut conn).await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/guests.rs"]
mod guests;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn guest_concurrency_archive_moderation_and_restore() -> Result<()> {
    isolated(|url| async move { guests::lifecycle(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn guests_v26_rollback_retry_restart_and_index_validation() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&guests::fixture(true))
            .execute(&mut conn)
            .await?;
        guests::fail(&url).await;
        let state: (i32, bool) = sqlx::query_as(
            "SELECT version,to_regclass('comment_trash_guest') IS NULL FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(state, (26, true));
        sqlx::raw_sql(guests::REPAIR).execute(&mut conn).await?;
        reports::retry(&url).await?;
        sqlx::raw_sql(guests::DRIFT).execute(&mut conn).await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/notifications.rs"]
mod notifications;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn notifications_follow_visibility_edits_and_recycling() -> Result<()> {
    isolated(|url| async move { notifications::lifecycle(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn notifications_upgrade_v27_without_notifying_historical_comments() -> Result<()> {
    isolated(|url| async move {
    let mut conn=PgConnection::connect(&url).await?;
    sqlx::raw_sql(&notifications::v27(true)).execute(&mut conn).await?;
    let before:i64=sqlx::query_scalar("SELECT COUNT(*) FROM comments").fetch_one(&mut conn).await?;
    assert!(before>0);
    let db=Database::connect(&url).await?;
    let state:(i32,i64,i64)=sqlx::query_as("SELECT version,(SELECT COUNT(*) FROM comments),(SELECT COUNT(*) FROM notifications) FROM rosetta_rust_schema").fetch_one(&mut conn).await?;
    assert_eq!(state,(schema::latest_version(),before,0));
    drop(db);
    sqlx::query("DROP INDEX notifications_live").execute(&mut conn).await?;
    assert!(Database::connect(&url).await.is_err());
    Ok(())
    }).await
}

#[path = "support/messages.rs"]
mod messages;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn messages_participants_history_and_ranking() -> Result<()> {
    isolated(|url| async move { messages::lifecycle(&url).await }).await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn messages_upgrade_v28_preserves_prior_tables() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&messages::v28(true))
            .execute(&mut conn)
            .await?;
        let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM comments")
            .fetch_one(&mut conn)
            .await?;
        assert!(before > 0);
        let db = Database::connect(&url).await?;
        let after: (i32, i64, i64) = sqlx::query_as(
            "SELECT version,(SELECT COUNT(*) FROM comments),(SELECT COUNT(*) FROM private_messages)
         FROM rosetta_rust_schema",
        )
        .fetch_one(&mut conn)
        .await?;
        assert_eq!(after, (schema::latest_version(), before, 0));
        drop(db);
        sqlx::query("DROP INDEX messages_unread")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn series_upgrade_v29_and_visibility() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&messages::v28(true))
            .execute(&mut conn)
            .await?;
        sqlx::raw_sql(include_str!(
            "../migrations/postgres/0029_private_messages.sql"
        ))
        .execute(&mut conn)
        .await?;
        let db = Database::connect(&url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?,
            schema::latest_version()
        );
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO post_series (title,slug) VALUES ('Guides','guides') RETURNING id",
        )
        .fetch_one(&mut conn)
        .await?;
        // The upgrade fixture already has a published article.
        let before = db.site_stats().await?;
        assert_eq!(before.total_posts, 1);
        db.publish("first-guide", "First", "Guide").await?;
        let urls = db.seo_sitemap_posts().await?;
        assert_eq!(urls.len(), 2);
        assert_eq!(urls[0].0, "first-guide");
        assert_eq!(urls[0].1.len(), 19);
        assert_eq!(db.sitemap_check().await?.url_count, 2);
        let stats = db.site_stats().await?;
        assert_eq!(stats.total_posts, 2);
        assert_eq!(stats.total_words, before.total_words + 5);
        db.set_post_series("first-guide", Some(id), 1).await?;
        let brief = db
            .article_page_head("first-guide")
            .await?
            .unwrap()
            .series
            .unwrap();
        assert_eq!((brief.position, brief.post_count), (1, 1));
        assert_eq!(brief.title, "Guides");
        assert_eq!(db.series_list(true).await?[0].post_count, 1);
        assert_eq!(db.series_list(false).await?[0].post_count, 1);
        assert_eq!(db.series_chapters(id, true).await?[0].slug, "first-guide");
        assert_eq!(
            db.series_suggestions("guides").await?[0].slug,
            "first-guide"
        );
        assert!(!db.toggle_series(id).await?.unwrap().is_active);
        assert!(
            db.article_head("first-guide")
                .await?
                .unwrap()
                .series
                .is_none()
        );
        assert!(db.series_list(true).await?.is_empty());
        db.delete_series(id).await?;
        assert!(db.post("first-guide").await?.unwrap().series_id.is_none());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn seo_upgrade_v30_preserves_articles_and_settings() -> Result<()> {
    isolated(|url| async move {
        let mut conn = PgConnection::connect(&url).await?;
        sqlx::raw_sql(&messages::v30(true))
            .execute(&mut conn)
            .await?;
        let posts = "SELECT id, slug FROM posts ORDER BY id";
        let before: Vec<(i64, String)> = sqlx::query_as(posts).fetch_all(&mut conn).await?;
        assert!(!before.is_empty());
        let db = Database::connect(&url).await?;
        assert_eq!(
            sqlx::query_scalar::<_, i32>("SELECT version FROM rosetta_rust_schema")
                .fetch_one(&mut conn)
                .await?,
            schema::latest_version()
        );
        assert!(db.seo_settings().await?.is_empty());
        let mut fields = std::collections::BTreeMap::from([("SEO_TITLE".into(), "Title".into())]);
        db.save_seo_settings(&fields).await?;
        fields.insert("SEO_TITLE".into(), "新标题".into());
        fields.insert("SEO_DESCRIPTION".into(), "".into());
        db.save_seo_settings(&fields).await?;
        drop(db);
        let db = Database::connect(&url).await?;
        assert_eq!(
            db.seo_settings()
                .await?
                .into_iter()
                .collect::<std::collections::BTreeMap<_, _>>(),
            fields
        );
        let after: Vec<(i64, String)> = sqlx::query_as(posts).fetch_all(&mut conn).await?;
        assert_eq!(before, after);
        drop(db);
        sqlx::query("ALTER TABLE seo_settings ADD COLUMN extra TEXT")
            .execute(&mut conn)
            .await?;
        assert!(Database::connect(&url).await.is_err());
        Ok(())
    })
    .await
}

#[path = "support/pages.rs"]
mod pages;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn content_model_upgrade_v36() -> Result<()> {
    isolated(|url| async move { pages::upgrade(&url, true).await }).await
}

#[path = "support/interaction.rs"]
mod interaction;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn interaction_upgrade_v34() -> Result<()> {
    isolated(|url| async move { interaction::upgrade(&url, true).await }).await
}

#[path = "support/announcements.rs"]
mod announcements;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn announcements_and_hero_upgrade_v33() -> Result<()> {
    isolated(|url| async move { announcements::upgrade(&url, true).await }).await
}

#[path = "support/media.rs"]
mod media;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn media_upgrade_v31_rolls_back_retries_and_reopens() -> Result<()> {
    isolated(|url| async move { media::upgrade(&url, true).await }).await
}

#[path = "support/gallery.rs"]
mod gallery;

#[tokio::test]
#[ignore = "requires ROSETTA_TEST_POSTGRES_URL"]
async fn gallery_upgrade_v32_rolls_back_retries_and_reopens() -> Result<()> {
    isolated(|url| async move { gallery::upgrade(&url, true).await }).await
}
