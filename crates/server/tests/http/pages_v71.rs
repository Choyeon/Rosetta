use super::*;
use axum::Extension;
use std::sync::Arc;

const ABOUT: &str = "/admin/content/about";
const TRANSLATE: &str = "/admin/tools/translate";
const WALLPAPERS: &str = "/wallpapers";
const PREFIXES: [&str; 4] = ["", "/en", "/ja", "/zh_Hant"];

#[tokio::test]
async fn editing_pages_require_active_staff_same_origin_and_private_responses() {
    let owner = Client::installed_owner().await;
    let (editor, _) = users::add(&owner, "tailwriter", "editor").await;
    let (admin, _) = users::add(&owner, "tailadmin", "admin").await;
    let mut visitor = owner.visitor();
    visitor.cookie = Some(String::new());
    for (route, labels) in [
        (
            ABOUT,
            [
                "编辑关于页",
                "Edit About page",
                "紹介ページを編集",
                "編輯關於頁",
            ],
        ),
        (
            TRANSLATE,
            [
                "离线翻译",
                "Offline translation",
                "オフライン翻訳",
                "離線翻譯",
            ],
        ),
    ] {
        for (prefix, title) in PREFIXES.into_iter().zip(labels) {
            let path = format!("{prefix}{route}");
            for (actor, dest) in [(&visitor, "/login"), (&editor, "/account")] {
                let view = actor
                    .request(Method::GET, &path, None, None, S::SEE_OTHER)
                    .await;
                assert_eq!(view.headers[header::LOCATION], format!("{prefix}{dest}"));
                actor
                    .submit(&path, &[("about_page_html", "ignored")], S::SEE_OTHER)
                    .await;
            }
            admin
                .request(
                    Method::POST,
                    &path,
                    Some("https://external.invalid"),
                    None,
                    S::FORBIDDEN,
                )
                .await;
            let page = admin.request(Method::GET, &path, None, None, S::OK).await;
            assert!(page.body.contains(title) && page.body.contains("noindex, follow"));
            assert!(page.body.contains(&format!("action=\"{path}\"")));
            assert!(!page.body.contains("ignored") && !page.body.contains("rel=\"canonical\""));
            assert_eq!(page.headers[header::CACHE_CONTROL], "no-store, private");
        }
    }
}

#[tokio::test]
async fn translation_reads_only_scoped_titles_and_previews_without_writing() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let mut fixtures = rosetta::translate::Translations::default();
    fixtures.insert(
        "zh",
        "en",
        "文章",
        json!({"responseStatus":200,"responseData":{"translatedText":"Sample <b>title</b>"}}),
    );
    fixtures.insert("zh", "ja", "文章", json!({"responseStatus":500}));
    let app = rosetta::app(db, ORIGIN)
        .await
        .unwrap()
        .layer(Extension(Arc::new(fixtures)));
    let owner = Client::install_router(app).await;
    let path = format!("/en{TRANSLATE}");
    assert!(owner.get(&path, S::OK).await.contains("No posts available"));
    for (slug, title) in [("first-post", "文章"), ("second-post", "用户")] {
        owner
            .post(
                POSTS,
                &json!({"slug":slug,"title":title,"body":"Private preview text"}),
                S::CREATED,
            )
            .await;
    }
    let page = owner.get(&path, S::OK).await;
    assert!(!page.contains("Private preview text"));
    let ids = page
        .split("name=\"post\" value=\"")
        .skip(1)
        .map(|v| v.split('"').next().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 2);
    let fields = [
        ("source_lang", "zh"),
        ("target_langs", "en"),
        ("target_langs", "ja"),
        ("target_langs", "zh"),
        ("post", ids[0]),
        ("post", ids[1]),
    ];
    let reply = owner.submit(&path, &fields, S::OK).await;
    let html = reply.body;
    for text in [
        "Sample &lt;b&gt;title&lt;/b&gt;",
        "記事",
        "User",
        "Unchanged",
        "Translations",
    ] {
        assert!(html.contains(text), "{text}");
    }
    assert!(!html.contains("<b>title") && !html.contains("Private preview text"));
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    assert_eq!(owner.data(ARTICLE).await["title"], "文章");
    let (admin, _) = users::add(&owner, "limitedadmin", "admin").await;
    assert!(!admin.get(&path, S::OK).await.contains("name=\"post\""));
    let denied = admin.submit(&path, &fields, S::UNPROCESSABLE_ENTITY).await;
    assert!(denied.body.contains("role=\"alert\"") && !denied.body.contains("Sample"));
}

fn wallpaper_fixtures() -> (rosetta::bing::Fixtures, Vec<u8>) {
    let mut fixtures = rosetta::bing::Fixtures::default();
    fixtures.insert_market("zh-CN",json!({"images":[
        {"startdate":"20240229","urlbase":"/img?id=lake","title":"Lake <b>untrusted</b>","copyright":"Local & sample","copyrightlink":"/ref"},
        {"startdate":"20240228","urlbase":"/img?id=lake","title":"Duplicate"},
        {"startdate":"20240230","urlbase":"/img?id=bad","title":"Bad date"},
        {"startdate":"20240226","urlbase":"https://invalid.example/test","title":"Wrong domain"},
        {"startdate":"20240225","urlbase":"/img?id=missing","title":"Lost photo"},
        {},{},
        {"startdate":"20240222","urlbase":"/img?id=last","title":"Eighth"}
    ]}));
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2)
        .write_to(&mut buf, image::ImageFormat::Png)
        .unwrap();
    let bytes = buf.into_inner();
    assert!(fixtures.insert_image(
        "https://cn.bing.com/img?id=lake_1920x1080.jpg",
        "image/png",
        bytes.clone().into()
    ));
    (fixtures, bytes)
}

#[tokio::test]
async fn wallpaper_archive_matches_the_offline_api_and_serves_only_local_images() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let (fixtures, bytes) = wallpaper_fixtures();
    let app = rosetta::app(db, ORIGIN)
        .await
        .unwrap()
        .layer(Extension(Arc::new(fixtures)));
    let guest = Client::install_router(app).await.visitor();
    let archive: Value =
        serde_json::from_str(&guest.get("/api/bing/image/archive?days=8", S::OK).await).unwrap();
    assert_eq!(archive["count"], 3);
    for (prefix, title) in
        PREFIXES
            .into_iter()
            .zip(["每日壁纸", "Daily wallpapers", "日替わり壁紙", "每日桌布"])
    {
        let path = format!("{prefix}{WALLPAPERS}");
        let page = guest.get(&path, S::OK).await;
        assert!(
            page.contains(title) && page.contains("rel=\"canonical\"") && !page.contains("noindex")
        );
        assert!(page.contains("Lake &lt;b&gt;untrusted") && page.contains("Local &amp; sample"));
        assert!(
            page.contains("Eighth")
                && page.contains("Lost photo")
                && page.contains("role=\"status\"")
        );
        for forbidden in [
            "bing.com",
            "<b>untrusted",
            "Duplicate",
            "Bad date",
            "Wrong domain",
            "invalid.example",
        ] {
            assert!(!page.contains(forbidden), "{forbidden}");
        }
        assert_eq!(page.matches("download=\"bing-").count(), 1);
        assert_eq!(page.matches("src=\"/api/bing/image?src=").count(), 3);
        for item in archive["data"].as_array().unwrap() {
            assert!(page.contains(item["date"].as_str().unwrap()));
        }
        assert!(
            guest
                .get(&format!("{prefix}/about"), S::OK)
                .await
                .contains(&format!("href=\"{path}\""))
        );
        let alias = guest
            .request(
                Method::GET,
                &format!("{prefix}/page/wallpapers"),
                None,
                None,
                S::MOVED_PERMANENTLY,
            )
            .await;
        assert_eq!(alias.headers[header::LOCATION], path);
    }
    let html = guest.get(WALLPAPERS, S::OK).await;
    let mut images = html
        .split("src=\"")
        .filter_map(|tail| tail.split('"').next())
        .filter(|url| url.starts_with("/api/bing/image?src="));
    let image = guest
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri(images.next().unwrap())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(image.status(), S::OK);
    assert_eq!(image.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(to_bytes(image.into_body(), 1024).await.unwrap(), bytes);
    let fallback = guest
        .request(
            Method::GET,
            images.next().unwrap(),
            None,
            None,
            S::TEMPORARY_REDIRECT,
        )
        .await;
    assert_eq!(fallback.headers[header::LOCATION], "/og-default.png");
}

#[tokio::test]
async fn wallpaper_empty_missing_and_disabled_states_do_not_advertise_content() {
    let guest = Client::installed_owner().await.visitor();
    let empty = guest.get("/en/wallpapers", S::OK).await;
    assert!(
        empty.contains("No wallpapers")
            && empty.contains("noindex, follow")
            && !empty.contains("rel=\"canonical\"")
    );
    for (flat, grouped, enabled) in [
        ("false", None, false),
        ("false", Some(true), true),
        ("true", Some(false), false),
    ] {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let mut fixtures = rosetta::bing::Fixtures::default();
        fixtures.insert_market("zh-CN",json!({"images":[{"startdate":"20250124","urlbase":"/img?id=none","title":"Offline title"}]}));
        let app = rosetta::app(db.clone(), ORIGIN)
            .await
            .unwrap()
            .layer(Extension(Arc::new(fixtures)));
        let guest = Client::install_router(app).await.visitor();
        db.save_seo_settings(
            &[
                ("ENABLE_BING_WALLPAPER".into(), flat.into()),
                (
                    "features".into(),
                    json!({"enable_bing_wallpaper":grouped}).to_string(),
                ),
            ]
            .into(),
        )
        .await
        .unwrap();
        let config: Value = serde_json::from_str(&guest.get("/api/config", S::OK).await).unwrap();
        assert_eq!(config["enable_bing_wallpaper"], enabled);
        let html = guest.get("/en/wallpapers", S::OK).await;
        assert!(
            html.contains("noindex, follow")
                && !html.contains("rel=\"canonical\"")
                && !html.contains("download=")
        );
        assert_eq!(html.contains("Offline title"), enabled);
        assert_eq!(html.contains("Image unavailable offline"), enabled);
        assert_eq!(html.contains("Wallpapers are disabled"), !enabled);
        assert_eq!(
            guest
                .get("/en/about", S::OK)
                .await
                .contains("href=\"/en/wallpapers\""),
            enabled
        );
    }
}

#[tokio::test]
async fn translation_preserves_text_as_text_and_rejects_invalid_choices() {
    let owner = Client::installed_owner().await;
    for prefix in PREFIXES {
        let path = format!("{prefix}{TRANSLATE}");
        let reply = owner
            .submit(
                &path,
                &[
                    ("source_lang", "zh"),
                    ("target_langs", "zh_Hant"),
                    ("text", "用户</textarea><script>bad</script>"),
                ],
                S::OK,
            )
            .await;
        assert!(
            reply.body.contains("使用者&lt;/textarea&gt;") && !reply.body.contains("<script>bad")
        );
        for fields in [
            vec![("source_lang", "zh"), ("target_langs", "en"), ("text", " ")],
            vec![("source_lang", "zh"), ("text", "用户")],
            vec![
                ("source_lang", "xx"),
                ("target_langs", "en"),
                ("text", "用户"),
            ],
            vec![
                ("source_lang", "zh"),
                ("target_langs", "xx"),
                ("text", "用户"),
            ],
            vec![
                ("source_lang", "zh"),
                ("target_langs", "en"),
                ("post", "999:1"),
            ],
        ] {
            let error = owner.submit(&path, &fields, S::UNPROCESSABLE_ENTITY).await;
            assert!(error.body.contains("role=\"alert\""));
        }
    }
    owner
        .submit(
            TRANSLATE,
            &[
                ("source_lang", "zh"),
                ("target_langs", "en"),
                ("text", &"字".repeat(10001)),
            ],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
}

#[tokio::test]
async fn about_form_escapes_legacy_text_and_preserves_the_other_fields() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let owner = Client::install_on(db.clone()).await;
    let (admin, _) = users::add(&owner, "pageadmin", "admin").await;
    let guest = owner.visitor();
    let key = "about_page_html";
    db.save_seo_settings(&[("basic".into(), json!({(key):"</textarea><script>legacy</script>","description":"Fallback","private":"Not shown"}).to_string())].into()).await.unwrap();
    let form = admin.get(ABOUT, S::OK).await;
    assert!(
        form.contains("&lt;/textarea&gt;&lt;script&gt;legacy")
            && !form.contains("<script>legacy")
            && !form.contains("Not shown")
    );
    let bad = admin
        .submit(
            ABOUT,
            &[(key, "</textarea><img src=x>")],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    assert!(
        bad.body.contains("role=\"alert\"")
            && bad.body.contains("&lt;img")
            && !bad.body.contains("<img src=x")
    );
    admin
        .submit(
            ABOUT,
            &[(key, "Override"), ("description", "lost")],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    assert!(
        guest
            .get("/about", S::OK)
            .await
            .contains("&lt;script&gt;legacy")
    );
    for prefix in PREFIXES {
        let path = format!("{prefix}{ABOUT}");
        let reply = admin
            .submit(&path, &[(key, "Tea & rice\r\nSecond line")], S::SEE_OTHER)
            .await;
        let location = format!("{path}?saved=true");
        assert_eq!(reply.headers[header::LOCATION], location);
        let html = admin.get(&location, S::OK).await;
        assert!(html.contains("role=\"status\"") && html.contains("Tea &amp; rice\nSecond line"));
        let public = format!("{prefix}/about");
        let html = guest.get(&public, S::OK).await;
        assert!(
            html.contains("Tea &amp; rice")
                && html.contains("<p>Second line</p>")
                && !html.contains("Fallback")
        );
        admin.submit(&path, &[(key, "")], S::SEE_OTHER).await;
        let html = guest.get(&public, S::OK).await;
        assert!(
            html.contains("Fallback") && !html.contains("legacy") && !html.contains("Second line")
        );
    }
}
