//! Staff reports are private and never share the public document cache.

pub(super) mod config;
pub(super) mod metadata;

use super::*;

pub(super) async fn refresh(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>> {
    s.refresh_sitemaps(actor, &headers).await?;
    Ok(Json(
        json!({"success":true,"message":"Sitemap 缓存已清除，下次访问将重新生成"}),
    ))
}

pub(super) async fn scores(
    State(s): State<App>,
    actor: Staff,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Result<Response> {
    let lang = users::language(&headers);
    let (page, size) = match legacy_read::account_window(&query, lang) {
        Ok(window) => window,
        Err(errors) => return Ok(legacy_read::invalid_parameters(true, lang, errors)),
    };
    let scores = s.db.seo_scores(page, size).await?;
    // Avoid holding the global write lock during the scan. Recheck before release.
    let _guard = s.active_staff_lock(actor, &headers).await?;
    Ok(Json(scores).into_response())
}

pub(super) async fn sitemap_check(
    State(s): State<App>,
    actor: Staff,
    headers: HeaderMap,
) -> Result<Json<Success<rosetta_database::SitemapCheck>>> {
    let check = s.db.sitemap_check().await?;
    let _guard = s.active_staff_lock(actor, &headers).await?;
    Ok(ok(check))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::FromRequestParts;
    use public::{CacheKey, Sitemap};

    async fn fixture() -> anyhow::Result<(App, Staff, HeaderMap)> {
        let db = Database::connect("sqlite::memory:").await?;
        db.install("Test", "owner", "fixture").await?;
        let user = db
            .create_user("staff", "fixture", Role::Admin, true)
            .await?
            .unwrap();
        let s = Arc::new(Service::new(
            db,
            String::new(),
            OnceLock::from("Test".to_owned()),
            tokio::sync::broadcast::channel(1).0,
        ));
        let session = s.sessions.create(rosetta_auth::Identity {
            id: user.id,
            version: user.session_version,
        });
        let (mut parts, _) = Request::new(axum::body::Body::empty()).into_parts();
        parts.headers.insert(
            header::COOKIE,
            format!("rosetta_session={session}").parse()?,
        );
        let actor = Staff::from_request_parts(&mut parts, &s).await.unwrap();
        Ok((s, actor, parts.headers))
    }

    #[tokio::test]
    async fn revoked_or_demoted_staff_cannot_refresh_or_receive_pending_reports()
    -> anyhow::Result<()> {
        for logout in [true, false] {
            let (s, actor, headers) = fixture().await?;
            let guard = s.writes.lock().await;
            let refresh = s.refresh_sitemaps(actor, &headers);
            tokio::pin!(refresh);
            tokio::select! {biased;
                _=&mut refresh=>panic!("refresh skipped write lock"),
                _=std::future::ready(())=>{}
            }
            if logout {
                s.sessions.revoke(accounts::session(&headers));
            } else {
                let mut user = s.db.user(actor.id).await?.unwrap();
                user.role = Role::Subscriber;
                s.db.change_access(&user).await?.unwrap();
            }
            drop(guard);
            assert!(matches!(refresh.await, Err(Failure::Unauthorized)));
            assert!(matches!(
                config::update(
                    State(s.clone()),
                    actor,
                    headers.clone(),
                    Json(json!({"SEO_TITLE":"blocked"}))
                )
                .await,
                Err(Failure::Unauthorized)
            ));
            assert!(matches!(
                config::patch(
                    State(s.clone()),
                    actor,
                    headers.clone(),
                    Path("seo".into()),
                    Json(json!({"default_title":"blocked"}))
                )
                .await,
                Err(Failure::Unauthorized)
            ));
            assert!(matches!(
                config::all_settings(State(s.clone()), actor, headers.clone()).await,
                Err(Failure::Unauthorized)
            ));
            assert!(matches!(
                settings::full(State(s.clone()), actor, headers.clone()).await,
                Err(Failure::Unauthorized)
            ));
            assert!(matches!(
                settings::update(
                    State(s.clone()),
                    actor,
                    headers.clone(),
                    Json(json!({"site_name":"blocked"}))
                )
                .await,
                Err(Failure::Unauthorized)
            ));
            assert!(matches!(
                config::patch(
                    State(s.clone()),
                    actor,
                    headers.clone(),
                    Path("basic".into()),
                    Json(json!({"site_name":"blocked"}))
                )
                .await,
                Err(Failure::Unauthorized)
            ));
            for group in ["features", "comments"] {
                assert!(matches!(
                    config::group(State(s.clone()), actor, headers.clone(), Path(group.into()))
                        .await,
                    Err(Failure::Unauthorized)
                ));
                assert!(matches!(
                    config::patch(
                        State(s.clone()),
                        actor,
                        headers.clone(),
                        Path(group.into()),
                        Json(json!({"enable":false,"enable_rss":false}))
                    )
                    .await,
                    Err(Failure::Unauthorized)
                ));
            }
            assert!(s.db.seo_settings().await?.is_empty());
            assert_eq!(s.sitemap_generation.load(Ordering::Acquire), 0);
            assert!(matches!(
                scores(State(s.clone()), actor, Query(vec![]), headers.clone()).await,
                Err(Failure::Unauthorized)
            ));
            assert!(matches!(
                sitemap_check(State(s.clone()), actor, headers.clone()).await,
                Err(Failure::Unauthorized)
            ));
        }
        Ok(())
    }

    #[tokio::test]
    async fn refresh_during_fill_retries_the_pending_reader_and_isolates_late_bytes()
    -> anyhow::Result<()> {
        let (s, actor, headers) = fixture().await?;
        s.db.publish("live", "Title", "Body").await?;
        // Match installed startup. The single poll below must join the XML
        // fill, not suspend midway through a cold SQLite settings read.
        s.seo_config.read(&s.db).await.unwrap();
        for map in [Sitemap::Site, Sitemap::Seo] {
            let old = s.sitemap_generation.load(Ordering::Acquire);
            let key = (old, CacheKey::Sitemap(map));
            let (send, wait) = tokio::sync::oneshot::channel::<()>();
            let fill = s.pages.try_get_with(key, async {
                wait.await.unwrap();
                Ok::<_, Failure>(Bytes::from_static(b"stale"))
            });
            tokio::pin!(fill);
            tokio::select! {biased;
                _=&mut fill=>panic!("expected a cold key"),
                _=std::future::ready(())=>{}
            }
            let pending = async {
                match map {
                    Sitemap::Site => public::sitemap(State(s.clone())).await,
                    _ => public::seo_sitemap(State(s.clone())).await,
                }
            };
            tokio::pin!(pending);
            tokio::select! {biased;
                _=&mut pending=>panic!("expected reader to join fill"),
                _=std::future::ready(())=>{}
            }
            tokio::time::timeout(Duration::from_secs(3), s.refresh_sitemaps(actor, &headers))
                .await?
                .unwrap();
            send.send(()).unwrap();
            fill.await.unwrap();
            let bytes = axum::body::to_bytes(pending.await.unwrap().into_body(), 65536).await?;
            assert!(std::str::from_utf8(&bytes)?.contains("/posts/live"));
            assert_eq!(
                s.pages
                    .get(&(old + 1, CacheKey::Sitemap(map)))
                    .await
                    .unwrap(),
                bytes
            );
        }
        Ok(())
    }
}
