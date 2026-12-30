use anyhow::Result;
use rosetta_database::{AuthorKey, Database, TitleError, TitleFields};

fn fields(name: &str) -> TitleFields {
    TitleFields {
        name: [("en".to_owned(), name.to_owned())].into(),
        color: "#fff".into(),
        icon: None,
        description: None,
    }
}

pub async fn races(url: &str) -> Result<()> {
    let a = Database::connect(url).await?;
    a.install("Journal", "owner", "fixture").await?;
    let b = Database::connect(url).await?;
    let (x, y) = tokio::join!(
        a.save_title(None, fields(" Straße ")),
        b.save_title(None, fields("STRASSE"))
    );
    assert_ne!(x.is_ok(), y.is_ok());
    assert_eq!(
        x.and(y).unwrap_err().downcast::<TitleError>()?,
        TitleError::Taken
    );
    let first = a.titles().await?.pop().unwrap();
    let id = first.badge.id;
    let edit = Some((id, first.version));
    let (x, y) = tokio::join!(
        a.save_title(edit, fields("Gold")),
        b.save_title(edit, fields("Silver"))
    );
    assert_ne!(x.is_ok(), y.is_ok());
    assert_eq!(
        x.and(y).unwrap_err().downcast::<TitleError>()?,
        TitleError::Stale
    );
    let t = a.save_title(None, fields("Staff")).await?;
    let (x, y) = tokio::join!(
        a.assign_title(1, Some(0), Some(id), None),
        b.assign_title(1, Some(0), Some(t.badge.id), None)
    );
    assert_ne!(x.is_ok(), y.is_ok());
    assert_eq!(
        x.and(y).unwrap_err().downcast::<TitleError>()?,
        TitleError::Stale
    );
    let holder = b.author(AuthorKey::Id(1), None).await?.unwrap();
    let held = holder.title.unwrap().id;
    let badge = a.title(held).await?;
    assert_eq!(badge.users_count, 1);
    assert_eq!(
        a.delete_title(held, Some(badge.version - 1))
            .await
            .unwrap_err()
            .downcast::<TitleError>()?,
        TitleError::Stale
    );
    assert_eq!(b.assign_title(1, Some(1), Some(held), None).await?, 1);
    a.delete_title(held, Some(badge.version)).await?;
    let holder = b.author(AuthorKey::Id(1), None).await?.unwrap();
    assert!(holder.title.is_none());
    assert_eq!(holder.title_version, 2);
    assert_eq!(
        b.assign_title(1, Some(1), None, None)
            .await
            .unwrap_err()
            .downcast::<TitleError>()?,
        TitleError::Stale
    );
    let replacement = a.save_title(None, fields("Replacement")).await?;
    assert!(replacement.badge.id > t.badge.id);
    Ok(())
}

pub fn v10(pg: bool) -> String {
    format!(
        "{}\nCREATE INDEX users_title_id ON posts(slug);",
        base_v10(pg)
    )
}

pub fn base_v10(pg: bool) -> String {
    [
        if pg {
            include_str!("../../migrations/postgres/0001_initial.sql")
        } else {
            include_str!("../../migrations/sqlite/0001_initial.sql")
        },
        include_str!("../../migrations/0002_taxonomies.sql"),
        if pg {
            include_str!("../../migrations/postgres/0003_revisions.sql")
        } else {
            include_str!("../../migrations/sqlite/0003_revisions.sql")
        },
        include_str!("../../migrations/0004_drafts.sql"),
        include_str!("../../migrations/0005_post_lifecycle.sql"),
        include_str!("../../migrations/0006_scheduled_posts.sql"),
        include_str!("../../migrations/0007_batch.sql"),
        "INSERT INTO site VALUES(1,'Journal'); INSERT INTO users VALUES(1,'original','fixture');",
        include_str!("../../migrations/0008_users.sql"),
        include_str!("../../migrations/0009_profiles.sql"),
        include_str!("../../migrations/0010_preferences.sql"),
    ]
    .join("\n")
}

pub async fn retry(url: &str) -> Result<()> {
    let db = Database::connect(url).await?;
    let before = db.user(1).await?.unwrap();
    assert!(db.author(AuthorKey::Id(1), None).await?.is_none());
    let t = db.save_title(None, fields("New")).await?;
    db.assign_title(1, Some(0), Some(t.badge.id), Some(t.version))
        .await?;
    drop(db);
    let db = Database::connect(url).await?;
    assert_eq!(db.user(1).await?.unwrap(), before);
    assert!(!db.preferences(1).await?.privacy.public_profile);
    let holder = db.author(AuthorKey::Id(1), Some(&before)).await?.unwrap();
    assert_eq!(holder.title.unwrap().fields, t.badge.fields);
    assert_eq!(holder.title_version, 1);
    Ok(())
}
