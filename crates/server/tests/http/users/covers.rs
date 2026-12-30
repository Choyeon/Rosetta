use super::{image_helpers::*, *};
use image::{GenericImageView, ImageFormat};
use rosetta_database::ProfileImage::Cover;

const UPLOAD: &str = "/api/v1/media/cover";
const SAVE: &str = "/api/v1/users/me/cover";
const LEGACY: &str = "/api/users/me/cover";

fn banner_tag(page: &str) -> &str {
    let tag = page
        .split("<img ")
        .skip(1)
        .filter_map(|s| s.split_once('>'))
        .map(|(tag, _)| tag)
        .find(|tag| tag.contains("class=\"author-cover\""))
        .expect("missing cover image");
    assert!(
        tag.contains("alt=\"\"") && tag.contains("referrerpolicy=\"no-referrer\""),
        "{tag}"
    );
    tag
}

async fn stage(c: &Client) -> String {
    let png = fixture(ImageFormat::Png, 80, 40);
    let reply = upload(
        c,
        UPLOAD,
        multipart(&[("cover.png", "image/png", &png)]),
        S::OK,
    )
    .await;
    let v: Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(v["success"], true);
    let data = &v["data"];
    assert_eq!(data["width"], 80);
    assert_eq!(data["height"], 40);
    let url = data["url"].as_str().unwrap();
    assert!(Cover.matches(url));
    url.to_owned()
}

#[tokio::test]
async fn subscriber_can_preview_and_save_legacy_uploads_without_permanent_cropping() {
    let owner = Client::installed_owner().await;
    let (c, _) = add(&owner, "member", "subscriber").await;
    let guest = c.visitor();
    let mut prev: Option<String> = None;
    for (name, format, w, h, expected) in [
        ("forest.png", ImageFormat::Png, 2000, 600, (1600, 480)),
        ("forest.JPG", ImageFormat::Jpeg, 600, 1200, (450, 900)),
        ("forest.gif", ImageFormat::Gif, 72, 96, (72, 96)),
        ("forest.webp", ImageFormat::WebP, 450, 180, (450, 180)),
    ] {
        let bytes = fixture(format, w, h);
        let body = multipart(&[(name, format.to_mime_type(), &bytes)]);
        let data: Value =
            serde_json::from_str(&upload(&c, "/api/media/cover", body, S::OK).await).unwrap();
        assert_eq!(data.as_object().unwrap().len(), 4);
        let url = data["url"].as_str().unwrap();
        assert_eq!(
            url,
            format!("/media/covers/{}", data["filename"].as_str().unwrap())
        );
        assert!(!url.contains("forest"));
        assert_eq!(data["width"], expected.0);
        assert_eq!(data["height"], expected.1);
        assert_eq!(c.data(ME).await["cover_image"].as_str(), prev.as_deref());
        image(&owner, url, S::NOT_FOUND).await;
        image(&guest, url, S::NOT_FOUND).await;
        let jpeg = image(&c, url, S::OK).await;
        assert_eq!(image::guess_format(&jpeg).unwrap(), ImageFormat::Jpeg);
        assert_eq!(
            image::load_from_memory(&jpeg).unwrap().dimensions(),
            expected
        );
        let saved = value(c.put(LEGACY, &json!({"cover_image":url}), S::OK).await);
        assert_eq!(saved["cover_image"], url);
        assert_eq!(saved["avatar_source"], "auto");
        assert_eq!(image(&guest, url, S::OK).await, jpeg);
        if let Some(old) = prev {
            image(&c, &old, S::NOT_FOUND).await;
        }
        prev = Some(url.to_owned());
    }
}

#[tokio::test]
async fn claim_requires_owner_kind_version_and_live_preview() {
    let owner = Client::installed_owner().await;
    let (c, _) = add(&owner, "member", "subscriber").await;
    let expired = stage(&c).await;
    let banner = stage(&c).await;
    let face = avatars::stage(&c).await;
    image(&c, &expired, S::NOT_FOUND).await;
    for path in [LEGACY, "/api/users/me", "/api/admin/users/2"] {
        let r = owner
            .put(
                path,
                &json!({"cover_image":banner}),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
        assert_eq!(value(r)["error_code"], "COVER_UNAVAILABLE");
    }
    for bad in [
        json!({"version":1}),
        json!({"cover_image":banner}),
        json!({"cover_image":banner,"version":null}),
        json!({"cover_image":banner,"version":1,"avatar":face}),
        json!({"cover_image":expired,"version":1}),
        json!({"cover_image":face,"version":1}),
        json!({"cover_image":"/media/covers/r3-fake.jpg","version":1}),
    ] {
        c.put(SAVE, &bad, S::UNPROCESSABLE_ENTITY).await;
    }
    c.put(
        "/api/users/me/avatar",
        &json!({"avatar":banner}),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    c.put(
        ME,
        &json!({"version":1,"nickname":"no","avatar":face,"cover_image":expired}),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    assert_eq!(c.data(ME).await["version"], 1);
    image(&c.visitor(), &face, S::NOT_FOUND).await;
    let saved = value(
        c.put(
            ME,
            &json!({"version":1,"avatar":face,"avatar_source":"custom","cover_image":banner}),
            S::OK,
        )
        .await,
    );
    assert_eq!(saved["data"]["version"], 2);
    let new = stage(&c).await;
    c.put(SAVE, &json!({"cover_image":new,"version":1}), S::CONFLICT)
        .await;
    for bad in [json!({"avatar":banner}), json!({"cover_image":face})] {
        c.put("/api/users/me", &bad, S::UNPROCESSABLE_ENTITY).await;
    }
    image(&c.visitor(), &banner, S::OK).await;
    image(&c.visitor(), &face, S::OK).await;
    let saved = value(
        c.put(SAVE, &json!({"cover_image":new,"version":2}), S::OK)
            .await,
    );
    assert_eq!(saved["data"]["version"], 3);
    image(&c, &banner, S::NOT_FOUND).await;
    c.put("/api/users/me", &json!({"avatar":null}), S::OK).await;
    image(&c.visitor(), &new, S::OK).await;
    c.put(SAVE, &json!({"cover_image":null,"version":4}), S::OK)
        .await;
    image(&c, &new, S::NOT_FOUND).await;
}

#[tokio::test]
async fn only_verified_covers_reach_author_detail_and_privacy_applies_to_bookmarks() {
    let c = Client::installed_owner().await;
    let guest = c.visitor();
    let (staff, _) = add(&c, "editor", "admin").await;
    let (reader, _) = add(&c, "reader", "subscriber").await;
    post_as(&c, "with-banner").await;
    let url = stage(&c).await;
    c.put(
        "/api/users/me",
        &json!({"cover_image":url,"avatar_source":"github"}),
        S::OK,
    )
    .await;
    for path in ["/api/users/username/owner", "/api/v1/users/1"] {
        assert!(
            guest
                .get(path, S::OK)
                .await
                .contains(&format!("\"cover_image\":\"{url}\""))
        );
    }
    for prefix in ["", "/ja", "/en", "/zh_Hant"] {
        let account = c.get(&format!("{prefix}/account"), S::OK).await;
        assert!(banner_tag(&account).contains(&format!("src=\"{url}\"")));
        let page = guest.get(&format!("{prefix}/authors/owner"), S::OK).await;
        assert!(banner_tag(&page).contains(&format!("src=\"{url}\"")));
        assert!(
            !guest
                .get(&format!("{prefix}/authors"), S::OK)
                .await
                .contains(&url)
        );
    }
    for path in [
        "/api/users/authors",
        "/api/v1/users/authors",
        "/rss.xml",
        "/sitemap.xml",
        "/posts/with-banner",
    ] {
        assert!(!guest.get(path, S::OK).await.contains(&url));
    }
    let prefs = "/api/users/me/preferences";
    c.put(prefs, &json!({"public_profile":false}), S::OK).await;
    for viewer in [&guest, &reader] {
        for prefix in ["", "/api", "/api/v1"] {
            image(viewer, &format!("{prefix}{url}"), S::NOT_FOUND).await;
        }
        viewer.get("/api/users/1", S::NOT_FOUND).await;
    }
    for viewer in [&c, &staff] {
        image(viewer, &url, S::OK).await;
        viewer.get("/authors/owner?public=true", S::NOT_FOUND).await;
    }
    c.put(
        prefs,
        &json!({"public_profile":true,"show_posts":false}),
        S::OK,
    )
    .await;
    image(&guest, &format!("/api/v1{url}"), S::OK).await;
    assert_eq!(guest.data("/api/v1/users/1").await["cover_image"], url);
    for raw in [
        "https://outside.invalid/photo.jpg",
        "/media/covers/legacy.jpg",
    ] {
        c.put(LEGACY, &json!({"cover_image":raw}), S::OK).await;
        assert!(!c.get("/account", S::OK).await.contains(raw));
        assert!(guest.data("/api/v1/users/1").await["cover_image"].is_null());
        assert!(!guest.get("/authors/owner", S::OK).await.contains(raw));
        assert!(
            !c.get("/account/settings", S::OK)
                .await
                .contains(&format!("src=\"{raw}\""))
        );
        image(&c, &url, S::NOT_FOUND).await;
    }
}

#[tokio::test]
async fn discard_cannot_affect_another_user_kind_or_replacement() {
    let owner = Client::installed_owner().await;
    let (c, _) = add(&owner, "member", "subscriber").await;
    let a = avatars::stage(&c).await;
    let b = stage(&c).await;
    let stale = stage(&c).await;
    for (actor, route, url) in [
        (&owner, UPLOAD, &stale),
        (&c, UPLOAD, &b),
        (&c, UPLOAD, &a),
        (&c, "/api/v1/media/avatar", &stale),
    ] {
        actor
            .request(
                Method::DELETE,
                route,
                Some(ORIGIN),
                Some(&json!({"url":url})),
                S::NOT_FOUND,
            )
            .await;
    }
    image(&c, &stale, S::OK).await;
    c.request(
        Method::DELETE,
        UPLOAD,
        Some(ORIGIN),
        Some(&json!({"url":stale})),
        S::OK,
    )
    .await;
    image(&c, &stale, S::NOT_FOUND).await;
    image(&c, &a, S::OK).await;
    let saved = stage(&c).await;
    c.put(LEGACY, &json!({"cover_image":saved}), S::OK).await;
    let new = stage(&c).await;
    for path in [&saved, &stale, &a] {
        c.submit("/account/cover/discard", &[("url", path)], S::SEE_OTHER)
            .await;
    }
    image(&c, &new, S::OK).await;
    c.submit("/en/account/cover/discard", &[("url", &new)], S::SEE_OTHER)
        .await;
    image(&c, &new, S::NOT_FOUND).await;
    image(&c.visitor(), &saved, S::OK).await;
    image(&c, &a, S::OK).await;
    owner
        .put("/api/admin/users/2", &json!({"cover_image":null}), S::OK)
        .await;
    image(&c, &saved, S::NOT_FOUND).await;
    image(&c, &a, S::OK).await;
}

#[tokio::test]
async fn invalid_uploads_preserve_private_preview_and_use_cover_errors() {
    let c = Client::installed_owner().await;
    let preview = stage(&c).await;
    upload(&c.visitor(), UPLOAD, vec![], S::UNAUTHORIZED).await;
    c.request(Method::POST, UPLOAD, None, None, S::FORBIDDEN)
        .await;
    let png = fixture(ImageFormat::Png, 5, 4);
    let f = ("photo.png", "image/png", png.as_slice());
    upload(&c, UPLOAD, multipart(&[f, f]), S::UNPROCESSABLE_ENTITY).await;
    for (file, status, code) in [
        (
            ("wrong.jpg", "image/jpeg", png.as_slice()),
            S::UNSUPPORTED_MEDIA_TYPE,
            "COVER_TYPE",
        ),
        (
            ("bad.png", "image/png", &png[..png.len() - 1]),
            S::BAD_REQUEST,
            "INVALID_COVER",
        ),
        (
            ("bad.png", "image/png", &fixture(ImageFormat::Png, 1, 4097)),
            S::BAD_REQUEST,
            "INVALID_COVER",
        ),
        (
            ("huge.png", "image/png", &vec![0; 10 * 1024 * 1024 + 1]),
            S::PAYLOAD_TOO_LARGE,
            "COVER_TOO_LARGE",
        ),
    ] {
        assert!(
            upload(&c, UPLOAD, multipart(&[file]), status)
                .await
                .contains(code)
        );
    }
    image(&c, &preview, S::OK).await;
    image(&c, "/media/covers/old.jpg", S::NOT_FOUND).await;
}

#[tokio::test]
async fn native_cover_preview_is_localized_and_failed_claim_does_not_render_input() {
    let c = Client::installed_owner().await;
    let (other, _) = add(&c, "other", "subscriber").await;
    let foreign_url = stage(&other).await;
    let png = fixture(ImageFormat::Png, 12, 6);
    for (prefix, label) in [
        ("", "主页封面"),
        ("/en", "Profile cover"),
        ("/ja", "カバー画像"),
        ("/zh_Hant", "主頁封面"),
    ] {
        let path = format!("{prefix}/account/cover");
        let html = upload(&c, &path, multipart(&[("p.png", "image/png", &png)]), S::OK).await;
        assert!(html.contains(label) && html.contains(&format!("{path}/discard")));
        assert!(banner_tag(&html).contains("src=\"/media/covers/r3-"));
        assert!(c.data(ME).await["cover_image"].is_null());
        let reply = c
            .submit(
                &format!("{prefix}/account/settings"),
                &[("version", "1"), ("cover_image", &foreign_url)],
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
        assert!(!reply.body.contains(&foreign_url));
    }
}
