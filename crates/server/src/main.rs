//! Standalone server. Deliberately ignore legacy .env files and installation flags.
#![forbid(unsafe_code)]

use std::{env, net::SocketAddr};

use anyhow::{Context, Result, ensure};
use rosetta_database::Database;

fn flag(name: &str, default: bool) -> Result<bool> {
    match env::var(name).as_deref() {
        Ok("true") => Ok(true),
        Ok("false") => Ok(false),
        Err(env::VarError::NotPresent) => Ok(default),
        _ => anyhow::bail!("{name} must be true or false"),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_target(false).init();
    let production = flag("ROSETTA_PRODUCTION", false)?;
    let addr: SocketAddr = env::var("ROSETTA_BIND")
        .unwrap_or_else(|_| "127.0.0.1:8000".into())
        .parse()
        .context("invalid ROSETTA_BIND")?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let actual = listener.local_addr()?;
    let origin = match env::var("ROSETTA_SITE_URL") {
        Ok(value) => rosetta::site_origin(&value)?,
        Err(env::VarError::NotPresent) if !production => {
            ensure!(
                addr.ip().is_loopback(),
                "set ROSETTA_SITE_URL before binding outside loopback"
            );
            format!("http://{actual}")
        }
        Err(_) => anyhow::bail!("set ROSETTA_SITE_URL to the public HTTPS origin"),
    };
    ensure!(
        !production || origin.starts_with("https://"),
        "production requires an HTTPS ROSETTA_SITE_URL"
    );
    let url = match env::var("ROSETTA_DATABASE_URL") {
        Ok(value) => value,
        Err(env::VarError::NotPresent) if !production => {
            std::fs::create_dir_all("data")?;
            "sqlite://data/rosetta.db".into()
        }
        Err(_) => anyhow::bail!("invalid ROSETTA_DATABASE_URL"),
    };
    let mut policy = rosetta::CommentPolicy {
        enabled: flag("ROSETTA_COMMENTS_ENABLED", true)?,
        guests: flag("ROSETTA_COMMENT_ALLOW_GUEST", true)?,
        nested: flag("ROSETTA_COMMENT_ENABLE_NESTED", true)?,
        antispam: flag("ROSETTA_COMMENT_ENABLE_ANTISPAM", true)?,
        captcha: flag("ROSETTA_ENABLE_CAPTCHA", false)?,
        review: if flag("ROSETTA_COMMENT_REQUIRE_APPROVAL", false)? {
            rosetta_database::Review::Required
        } else {
            rosetta_database::Review::Automatic
        },
        ..Default::default()
    };
    if let Some(value) = env::var_os("ROSETTA_COMMENT_MAX_LENGTH") {
        policy.max_length = value
            .to_string_lossy()
            .parse()
            .context("invalid ROSETTA_COMMENT_MAX_LENGTH")?;
        ensure!(
            (2..=3000).contains(&policy.max_length),
            "ROSETTA_COMMENT_MAX_LENGTH must be 2 to 3000"
        );
    }
    let db = if production {
        Database::connect_installed(&url).await
    } else {
        Database::connect(&url).await
    }
    .context("could not open the Rosetta 3 database")?;
    ensure!(
        (!production && addr.ip().is_loopback()) || db.site_name().await?.is_some(),
        "finish setup on a loopback address before exposing this service"
    );
    let app = rosetta::app_with_comment_policy(db, &origin, policy).await?;
    tracing::info!(
        "Rosetta {} listening on {actual}",
        env!("CARGO_PKG_VERSION")
    );
    println!("Open {origin}");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    Ok(())
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut term) => {
                tokio::select! {
                    _ = term.recv() => (),
                    _ = tokio::signal::ctrl_c() => (),
                }
            }
            Err(err) => tracing::error!("cannot register termination handler: {err}"),
        }
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}
