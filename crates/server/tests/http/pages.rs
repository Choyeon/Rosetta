use super::*;
use StatusCode as S;

#[path = "pages_model.rs"]
mod model;

#[path = "pages_v69.rs"]
mod v69;

#[path = "pages_v71.rs"]
mod v71;

#[tokio::test]
async fn localized_about_and_escaped_override() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let c = Client::install_on(db.clone()).await.visitor();
    db.save_seo_settings(
        &[(
            "basic".into(),
            json!({"description":"Only public text","internal":"hidden field"}).to_string(),
        )]
        .into(),
    )
    .await
    .unwrap();
    for (prefix, title) in [
        ("", "关于本站"),
        ("/en", "About this site"),
        ("/ja", "このサイトについて"),
        ("/zh_Hant", "關於本站"),
    ] {
        let html = c.get(&format!("{prefix}/about"), S::OK).await;
        assert!(html.contains(title) && html.contains("Only public text"));
        assert!(
            html.contains(&format!("href=\"{prefix}/posts\"")) && !html.contains("hidden field")
        );
    }
    db.save_seo_settings(
        &[(
            "basic.about_page_html".into(),
            "<script>bad</script> [example]".into(),
        )]
        .into(),
    )
    .await
    .unwrap();
    let html = c.get("/about", S::OK).await;
    assert!(
        html.contains("&lt;script&gt;bad")
            && html.contains("[example]")
            && !html.contains("<script>bad")
            && !html.contains("Only public text")
    );
}

#[tokio::test]
async fn legacy_page_alias_preserves_query_and_rejects_unknown_paths() {
    let c = Client::installed_owner().await.visitor();
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        for slug in [
            "about",
            "friends",
            "settings",
            "search",
            "sponsor",
            "gallery",
            "posts",
            "login",
            "account",
            "admin",
            "archive",
            "authors",
            "tags",
            "categories",
            "series",
            "activity",
        ] {
            let path = format!("{prefix}/page/{}?q=a%20b&tag=x", slug.to_ascii_uppercase());
            let response = c
                .request(Method::GET, &path, None, None, S::MOVED_PERMANENTLY)
                .await;
            assert_eq!(
                response.headers[header::LOCATION],
                format!("{prefix}/{slug}?q=a%20b&tag=x")
            );
            assert!(
                response.headers[header::CACHE_CONTROL]
                    .to_str()
                    .unwrap()
                    .contains("no-store")
            );
            let dest = format!("{prefix}/{slug}");
            let status = if matches!(slug, "account" | "admin") {
                S::SEE_OTHER
            } else {
                S::OK
            };
            c.get(&dest, status).await;
        }
        for slug in ["unknown", "%2Fother.invalid", "page"] {
            c.get(&format!("{prefix}/page/{slug}"), S::NOT_FOUND).await;
        }
    }
}
