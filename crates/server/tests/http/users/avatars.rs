use super::image_helpers::*;
use super::*;
use image::{GenericImageView, ImageFormat};

const UPLOAD: &str = "/api/v1/media/avatar";
const SAVE: &str = "/api/v1/users/me/avatar";
const OLD: &str = "/api/users/me/avatar";

pub(super) async fn stage(c: &Client) -> String {
    let png = fixture(ImageFormat::Png, 32, 48);
    let v: Value = serde_json::from_str(
        &upload(
            c,
            UPLOAD,
            multipart(&[("self.png", "image/png", &png)]),
            S::OK,
        )
        .await,
    )
    .unwrap();
    assert_eq!(v["success"], true);
    v["data"]["url"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn old_client_can_preview_then_save_each_supported_format_without_leaking_originals() {
    let owner = Client::installed_owner().await;
    let (c, _) = add(&owner, "member", "subscriber").await;
    let guest = c.visitor();
    let mut prior: Option<String> = None;
    for (name, kind) in [
        ("one.JPEG", ImageFormat::Jpeg),
        ("two.png", ImageFormat::Png),
        ("three.webp", ImageFormat::WebP),
        ("four.gif", ImageFormat::Gif),
    ] {
        let bytes = fixture(kind, 800, 400);
        let body = multipart(&[(name, kind.to_mime_type(), &bytes)]);
        let v: Value =
            serde_json::from_str(&upload(&c, "/api/media/avatar", body, S::OK).await).unwrap();
        assert_eq!(v.as_object().unwrap().len(), 4);
        assert_eq!(
            (v["width"].as_i64(), v["height"].as_i64()),
            (Some(512), Some(256))
        );
        let url = v["url"].as_str().unwrap();
        assert!(rosetta_database::is_local_avatar(url));
        assert_eq!(
            url,
            format!("/media/avatars/{}", v["filename"].as_str().unwrap())
        );
        assert_eq!(c.data(ME).await["avatar"].as_str(), prior.as_deref());
        image(&guest, url, S::NOT_FOUND).await;
        image(&owner, url, S::NOT_FOUND).await;
        let out = image(&c, url, S::OK).await;
        assert_eq!(image::guess_format(&out).unwrap(), ImageFormat::Jpeg);
        assert_eq!(
            image::load_from_memory(&out).unwrap().dimensions(),
            (512, 256)
        );
        let res = value(c.put(OLD, &json!({"avatar":url}), S::OK).await);
        assert_eq!(res["avatar"], url);
        assert_eq!(res["avatar_source"], "custom");
        assert_eq!(image(&guest, url, S::OK).await, out);
        assert_eq!(image(&guest, &format!("/api{url}"), S::OK).await, out);
        if let Some(old) = prior {
            image(&c, &old, S::NOT_FOUND).await;
        }
        prior = Some(url.to_string());
    }
}

#[tokio::test]
async fn claim_requires_owned_current_preview_and_matching_profile_version() {
    let owner = Client::installed_owner().await;
    let (c, _) = add(&owner, "reader", "subscriber").await;
    let first = stage(&c).await;
    let next = stage(&c).await;
    assert_ne!(first, next);
    image(&c, &first, S::NOT_FOUND).await;
    for (path, input) in [
        (SAVE, json!({"version":1,"avatar":next})),
        ("/api/users/me", json!({"avatar":next})),
        ("/api/admin/users/2", json!({"avatar":next})),
    ] {
        assert_eq!(
            value(owner.put(path, &input, S::UNPROCESSABLE_ENTITY).await)["error_code"],
            "AVATAR_UNAVAILABLE"
        );
    }
    for bad in [
        json!({"avatar":next}),
        json!({"version":1}),
        json!({"version":null,"avatar":next}),
        json!({"version":1,"avatar":next,"user_id":1}),
        json!({"version":1,"avatar":first}),
    ] {
        c.put(SAVE, &bad, S::UNPROCESSABLE_ENTITY).await;
    }
    c.put(SAVE, &json!({"avatar":next,"version":2}), S::CONFLICT)
        .await;
    let r = value(
        c.put(
            ME,
            &json!({"version":1,"avatar":next,"avatar_source":"auto"}),
            S::OK,
        )
        .await,
    );
    assert_eq!(r["data"]["version"], 2);
    let new = stage(&c).await;
    c.put(SAVE, &json!({"avatar":new,"version":1}), S::CONFLICT)
        .await;
    image(&c.visitor(), &next, S::OK).await;
    image(&c.visitor(), &new, S::NOT_FOUND).await;
    c.put(SAVE, &json!({"avatar":new,"version":2}), S::OK).await;
    image(&owner, &next, S::NOT_FOUND).await;
    image(&c.visitor(), &new, S::OK).await;
    c.put(SAVE, &json!({"avatar":null,"version":3}), S::OK)
        .await;
    image(&c, &new, S::NOT_FOUND).await;
    assert_eq!(c.data(ME).await["avatar_source"], "auto");
}

#[tokio::test]
async fn profile_directory_and_bookmarks_follow_privacy_and_source_immediately() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    let (admin, _) = add(&owner, "editor", "admin").await;
    let (member, _) = add(&owner, "plain", "subscriber").await;
    post_as(&owner, "with-photo").await;
    let url = stage(&owner).await;
    owner
        .put(SAVE, &json!({"avatar":url,"version":1}), S::OK)
        .await;
    for path in [
        "/api/users/1",
        "/api/v1/users/username/owner",
        "/api/users/authors",
        "/api/v1/users/authors",
    ] {
        let response = guest.get(path, S::OK).await;
        assert!(response.contains(&format!("\"resolved_avatar_url\":\"{url}\"")));
        assert!(!response.contains(&format!("\"avatar\":\"{url}\"")));
    }
    for prefix in ["", "/ja", "/en", "/zh_Hant"] {
        for path in ["/authors", "/authors/owner"] {
            assert!(
                guest
                    .get(&format!("{prefix}{path}"), S::OK)
                    .await
                    .contains(&format!("src=\"{url}\""))
            );
        }
    }
    let prefs = "/api/v1/users/me/preferences";
    owner
        .put(prefs, &json!({"version":0,"public_profile":false}), S::OK)
        .await;
    for c in [&guest, &member] {
        image(c, &url, S::NOT_FOUND).await;
        c.get("/authors/owner", S::NOT_FOUND).await;
        assert!(!c.get("/authors", S::OK).await.contains(&url));
    }
    for c in [&owner, &admin] {
        image(c, &url, S::OK).await;
        c.get("/authors/owner?public=true", S::NOT_FOUND).await;
        assert!(!c.get("/authors", S::OK).await.contains(&url));
    }
    owner
        .put(
            prefs,
            &json!({"version":1,"public_profile":true,"show_posts":false}),
            S::OK,
        )
        .await;
    image(&guest, &url, S::OK).await;
    assert!(!guest.get("/authors", S::OK).await.contains(&url));
    owner
        .put(
            "/api/users/me",
            &json!({"avatar_source":"qq","qq":"11223344"}),
            S::OK,
        )
        .await;
    image(&guest, &url, S::NOT_FOUND).await;
    assert!(!guest.get("/authors/owner", S::OK).await.contains(&url));
    owner
        .put("/api/users/me", &json!({"avatar_source":"auto"}), S::OK)
        .await;
    image(&guest, &url, S::OK).await;
    for raw in [
        "https://private.invalid/me.jpg",
        "/media/avatars/1_20260101000000.jpg",
        "/media/other.png",
    ] {
        assert_eq!(
            value(owner.put(OLD, &json!({"avatar":raw}), S::OK).await)["avatar"],
            raw
        );
        let p = guest.data("/api/v1/users/1").await;
        for key in ["avatar", "avatar_source", "resolved_avatar_url"] {
            assert!(p[key].is_null());
        }
        assert!(!guest.get("/authors/owner", S::OK).await.contains(raw));
        image(&owner, &url, S::NOT_FOUND).await;
    }
}

#[tokio::test]
async fn malformed_files_never_replace_a_preview_and_authorization_precedes_decoding() {
    let c = Client::installed_owner().await;
    let preview = stage(&c).await;
    upload(&c.visitor(), UPLOAD, vec![], S::UNAUTHORIZED).await;
    c.request(Method::POST, UPLOAD, None, None, S::FORBIDDEN)
        .await;
    let png = fixture(ImageFormat::Png, 2, 3);
    let f = ("local.png", "image/png", png.as_slice());
    for (name, mime, data) in [
        ("local.svg", "image/svg+xml", b"<svg/>".as_slice()),
        ("local.jpg", "image/jpeg", png.as_slice()),
        ("local.png", "text/html", png.as_slice()),
        ("../local.png", "image/png", png.as_slice()),
        ("fake.png", "image/png", b"bad"),
    ] {
        let body = upload(
            &c,
            UPLOAD,
            multipart(&[(name, mime, data)]),
            S::UNSUPPORTED_MEDIA_TYPE,
        )
        .await;
        assert!(body.contains("AVATAR_TYPE") && body.contains("Choose a JPEG"));
    }
    upload(&c, UPLOAD, multipart(&[f, f]), S::UNPROCESSABLE_ENTITY).await;
    for invalid in [&png[..png.len() - 4], &fixture(ImageFormat::Png, 4097, 1)] {
        let body = upload(
            &c,
            UPLOAD,
            multipart(&[("x.png", "image/png", invalid)]),
            S::BAD_REQUEST,
        )
        .await;
        assert!(body.contains("INVALID_AVATAR"));
    }
    for over in [1, 20_000] {
        let body = upload(
            &c,
            UPLOAD,
            multipart(&[("x.png", "image/png", &vec![0; 10 * 1024 * 1024 + over])]),
            S::PAYLOAD_TOO_LARGE,
        )
        .await;
        assert!(body.contains("AVATAR_TOO_LARGE"));
    }
    image(&c, &preview, S::OK).await;
    image(&c, "/media/avatars/not-an-upload.jpg", S::NOT_FOUND).await;
}

#[tokio::test]
async fn discard_only_removes_the_same_accounts_unpublished_preview() {
    let c = Client::installed_owner().await;
    let (other, _) = add(&c, "other", "subscriber").await;
    let url = stage(&c).await;
    let discard = json!({"url":url});
    other
        .request(
            Method::DELETE,
            UPLOAD,
            Some(ORIGIN),
            Some(&discard),
            S::NOT_FOUND,
        )
        .await;
    c.request(Method::DELETE, UPLOAD, Some(ORIGIN), Some(&discard), S::OK)
        .await;
    image(&c, &url, S::NOT_FOUND).await;
    let active = stage(&c).await;
    c.put(OLD, &json!({"avatar":active}), S::OK).await;
    let preview = stage(&c).await;
    for path in [&url, &active] {
        c.submit("/account/avatar/discard", &[("url", path)], S::SEE_OTHER)
            .await;
    }
    image(&c, &preview, S::OK).await;
    c.submit(
        "/ja/account/avatar/discard",
        &[("url", &preview)],
        S::SEE_OTHER,
    )
    .await;
    image(&c, &preview, S::NOT_FOUND).await;
    image(&c.visitor(), &active, S::OK).await;
}

#[tokio::test]
async fn native_preview_uses_settings_form_and_localized_feedback() {
    let c = Client::installed_owner().await;
    for (prefix, word) in [
        ("", "仅你可见"),
        ("/en", "Only you can see"),
        ("/ja", "本人だけ"),
        ("/zh_Hant", "僅你可見"),
    ] {
        let path = format!("{prefix}/account/avatar");
        let page = c.get(&format!("{prefix}/account/settings"), S::OK).await;
        assert!(page.contains(&path) && page.contains("multipart/form-data"));
        let png = fixture(ImageFormat::Png, 4, 4);
        let html = upload(&c, &path, multipart(&[("x.png", "image/png", &png)]), S::OK).await;
        assert!(html.contains(word) && html.contains("/media/avatars/r3-"));
        assert!(c.data(ME).await["avatar"].is_null());
        let error = upload(
            &c,
            &path,
            multipart(&[("x.svg", "image/svg+xml", b"<svg/>")]),
            S::UNSUPPORTED_MEDIA_TYPE,
        )
        .await;
        assert!(error.contains("role=\"alert\""));
    }
}
