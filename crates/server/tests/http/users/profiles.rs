//! Cross-check the old unwrapped contracts and the versioned Rust API.
use super::*;

const OLD_ME: &str = "/api/users/me";
const MANAGED: &str = "/api/v1/admin/users/2";
const OLD_MANAGED: &str = "/api/admin/users/2";
const OWN: &str = "/api/admin/users/1";

#[tokio::test]
async fn partial_updates_preserve_devices_and_clear_only_named_fields() {
    let owner = Client::installed_owner().await;
    let (c, pwd) = add(&owner, "reader", "subscriber").await;
    let device = owner.login_as("reader", &pwd).await;
    let original = c.data(ME).await;
    assert!(original["email"].is_null() && original["nickname"].is_null());
    let data = json!({"nickname":" 昵称 ", "bio":"line 1\r\nline 2","qq":"7654321",
        "website":"example.test", "github":"octocat","avatar":"/media/sample.png",
        "cover_image":"https://example.test/sample.png","avatar_source":"qq"});
    let saved = value(c.put(OLD_ME, &data, S::OK).await);
    assert_eq!(saved["nickname"], "昵称");
    assert_eq!(saved["bio"], "line 1\nline 2");
    assert_eq!(saved["version"], 2);
    assert_eq!(saved["website"], "https://example.test");
    assert_eq!(saved["github"], "https://octocat");
    assert_eq!(saved["qq"], "7654321");
    assert_eq!(saved["avatar_source"], "qq");
    assert_eq!(saved["avatar"], "/media/sample.png");
    assert_eq!(saved, device.data(ME).await);
    assert_eq!(saved, owner.data(MANAGED).await);
    assert_eq!(
        saved,
        value(
            owner
                .request(Method::GET, OLD_MANAGED, None, None, S::OK)
                .await
        )
    );
    assert!(saved.get("session_version").is_none());
    assert_eq!(
        value(
            device
                .put(ME, &json!({"version":1,"bio":null}), S::CONFLICT)
                .await
        )["error_code"],
        "USER_CHANGED"
    );
    let same = value(
        c.put(ME, &json!({"version":2,"nickname":"昵称"}), S::OK)
            .await,
    );
    assert_eq!(same["data"], saved);
    let clear = value(
        device
            .put(
                ME,
                &json!({"version":2,"nickname":null,"website":"","avatar":null,"qq":null}),
                S::OK,
            )
            .await,
    );
    let mut expected = saved;
    for key in ["nickname", "website", "avatar", "qq"] {
        expected[key] = Value::Null;
    }
    expected["version"] = json!(3);
    assert_eq!(clear["data"], expected);
    assert_eq!(c.data(ME).await, expected);
    assert_eq!(
        owner.login_as("reader", &pwd).await.data(ME).await,
        expected
    );
}

#[tokio::test]
async fn profile_access_is_origin_checked_and_rejects_unlisted_or_invalid_fields() {
    let owner = Client::installed_owner().await;
    let (staff, _) = add(&owner, "helper", "admin").await;
    let guest = owner.visitor();
    let data = json!({"version":1,"nickname":"Sample"});
    for path in [ME, OLD_ME, MANAGED, OLD_MANAGED] {
        guest.get(path, S::UNAUTHORIZED).await;
        guest.put(path, &data, S::UNAUTHORIZED).await;
        let invalid = owner
            .request(Method::PUT, path, None, Some(&data), S::FORBIDDEN)
            .await;
        assert_eq!(value(invalid)["error_code"], "ORIGIN_MISMATCH");
    }
    for path in [MANAGED, OLD_MANAGED] {
        staff.get(path, S::FORBIDDEN).await;
        staff.put(path, &data, S::FORBIDDEN).await;
        owner
            .put(
                path,
                &json!({"version":1,"is_superuser":true}),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
        owner
            .put(
                path,
                &json!({"version":1,"title_id":2}),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
    }
    owner.put("/api/admin/users/999", &data, S::NOT_FOUND).await;
    owner
        .put(MANAGED, &json!({"nickname":"abc"}), S::UNPROCESSABLE_ENTITY)
        .await;
    staff
        .put(ME, &json!({"nickname":"abc"}), S::UNPROCESSABLE_ENTITY)
        .await;
    let old = staff.data(ME).await;
    for bad in [
        json!({"username":"owner"}),
        json!({"email":"other@example.test"}),
        json!({"role":"admin"}),
        json!({"is_banned":false}),
        json!({"is_active":true}),
        json!({"is_staff":true}),
        json!({"user_id":1}),
        json!({"password":"invalid"}),
        json!({"session_version":3}),
        json!({"nickname":"<b>name"}),
        json!({"nickname":"N".repeat(51)}),
        json!({"nickname":"a\u{0}b"}),
        json!({"bio":"述".repeat(501)}),
        json!({"qq":"1".repeat(21)}),
        json!({"avatar_source":"unknown"}),
        json!({"avatar_source":null}),
        json!({"avatar":"data:text/html,x"}),
        json!({"cover_image":"//outside.test"}),
        json!({"website":"javascript:alert(1)"}),
        json!({"website":"a".repeat(195)}),
        json!({"github":"ftp://bad.test"}),
    ] {
        let reply = staff.put(OLD_ME, &bad, S::UNPROCESSABLE_ENTITY).await;
        assert_eq!(value(reply)["error_code"], "VALIDATION_FAILED");
    }
    for bad in [
        json!({"email":null}),
        json!({"username":""}),
        json!({"username":"m".repeat(65)}),
        json!({"email":"x@x"}),
        json!({"email":"a@@example.test"}),
        json!({"email":format!("{}@example.test","m".repeat(242))}),
    ] {
        owner.put(OLD_MANAGED, &bad, S::UNPROCESSABLE_ENTITY).await;
    }
    assert_eq!(staff.data(ME).await, old);
}

#[tokio::test]
async fn owner_can_edit_self_without_self_demotion_or_duplicate_identity() {
    let owner = Client::installed_owner().await;
    let (member, password) = add(&owner, "reader", "subscriber").await;
    let saved=value(owner.put(OWN,&json!({"role":"super_admin","is_staff":true,"is_banned":false,"is_active":true,"email":"admin@example.test","nickname":"Same"}),S::OK).await);
    assert_eq!(owner.data(ME).await, saved);
    for bad in [
        json!({"role":"admin"}),
        json!({"is_active":false}),
        json!({"is_banned":true}),
        json!({"is_staff":false}),
    ] {
        assert_eq!(
            value(owner.put(OWN, &bad, S::BAD_REQUEST).await)["error_code"],
            "SELF_CHANGE"
        );
    }
    assert_eq!(owner.data(ME).await, saved);
    for (bad, key) in [
        (
            json!({"email":"admin@example.test","nickname":"bad","role":"admin"}),
            "EMAIL_TAKEN",
        ),
        (
            json!({"username":"owner","is_banned":true}),
            "USERNAME_TAKEN",
        ),
    ] {
        assert_eq!(
            value(owner.put(OLD_MANAGED, &bad, S::BAD_REQUEST).await)["error_code"],
            key
        );
        assert_eq!(member.data(ME).await["version"], 1);
    }
    let updated=value(owner.put(MANAGED,&json!({"version":1,"username":"changed","email":"Admin@example.test","nickname":"Same"}),S::OK).await);
    assert_eq!(updated["data"], member.data(ME).await);
    owner
        .post(
            LOGIN,
            &json!({"username":"reader","password":password}),
            S::UNAUTHORIZED,
        )
        .await;
    let new_device = owner.login_as("changed", &password).await;
    assert_eq!(new_device.data(ME).await["version"], 2);
    owner
        .put(OLD_MANAGED, &json!({"email":""}), S::UNPROCESSABLE_ENTITY)
        .await;
    owner
        .put(
            MANAGED,
            &json!({"version":2,"role":"super_admin"}),
            S::FORBIDDEN,
        )
        .await;
    patch(
        &owner,
        2,
        json!({"version":1,"is_banned":true}),
        S::CONFLICT,
    )
    .await;
    owner
        .put(
            MANAGED,
            &json!({"version":1,"is_active":false}),
            S::CONFLICT,
        )
        .await;
    let updated = value(
        owner
            .put(
                OLD_MANAGED,
                &json!({"nickname":"Writer","role":"admin","is_active":true,"is_banned":false}),
                S::OK,
            )
            .await,
    );
    assert_eq!(updated["version"], 3);
    assert_eq!(updated["role"], "admin");
    assert_eq!(updated["is_staff"], true);
    member.get(ME, S::UNAUTHORIZED).await;
    new_device.get(ME, S::UNAUTHORIZED).await;
    assert_eq!(
        owner.login_as("changed", &password).await.data(ME).await,
        updated
    );
    assert_eq!(owner.data(ME).await, saved);
}

#[tokio::test]
async fn profile_search_is_staff_only_and_projects_only_directory_fields() {
    let owner = Client::installed_owner().await;
    let (staff, _) = add(&owner, "manager", "admin").await;
    let (member, _) = add(&owner, "reader", "subscriber").await;
    owner.put("/api/admin/users/3",&json!({"email":"abc@example.test","nickname":"東京_%","qq":"1234567","github":"github.com/FindMe","bio":"private note"}),S::OK).await;
    for key in ["ABC%40", "%E6%9D%B1%E4%BA%AC_%25", "23456", "FINDME"] {
        let path = format!("/api/admin/users?search={key}&is_staff=false");
        let list = value(staff.request(Method::GET, &path, None, None, S::OK).await);
        assert_eq!(list["total"], 1);
        let item = &list["items"][0];
        assert_eq!(item["nickname"], "東京_%");
        assert_eq!(item["email"], "abc@example.test");
        for field in [
            "qq",
            "github",
            "bio",
            "session_version",
            "avatar",
            "website",
            "cover_image",
        ] {
            assert!(item.get(field).is_none());
        }
        member.get(&path, S::FORBIDDEN).await;
    }
    let html = staff.get("/admin/users", S::OK).await;
    assert!(html.contains("abc@example.test") && html.contains("東京_%"));
    assert!(!html.contains("private note") && !html.contains("1234567"));
    assert_eq!(
        staff.data("/api/v1/admin/users?search=private").await["total"],
        0
    );
}

#[tokio::test]
async fn native_settings_and_owner_forms_preserve_locale_and_reject_stale_edits() {
    let owner = Client::installed_owner().await;
    let (c, _) = add(&owner, "reader", "subscriber").await;
    for (prefix, button) in [
        ("", "保存资料"),
        ("/en", "Save profile"),
        ("/ja", "プロフィールを保存"),
        ("/zh_Hant", "儲存資料"),
    ] {
        let path = format!("{prefix}/account/settings");
        assert!(
            c.get(&format!("{prefix}/account"), S::OK)
                .await
                .contains(&path)
        );
        let html = c.get(&path, S::OK).await;
        assert!(html.contains(button) && !html.contains("name=\"email\""));
        c.visitor().get(&path, S::SEE_OTHER).await;
        let own = owner
            .get(&format!("{prefix}/admin/users/1/edit"), S::OK)
            .await;
        assert!(own.contains(button) && own.contains("name=\"email\""));
        assert!(!own.contains("name=\"role\"") && !own.contains("reset-password"));
    }
    let path = "/ja/account/settings";
    let fields = [
        ("version", "1"),
        ("nickname", "日本語"),
        ("bio", "a & \"b\""),
    ];
    let saved = c.submit(path, &fields, S::SEE_OTHER).await;
    assert_eq!(
        saved.headers[header::LOCATION],
        "/ja/account/settings?saved=2"
    );
    let stale = c.submit(path, &fields, S::CONFLICT).await;
    assert!(stale.body.contains("role=\"alert\"") && stale.body.contains("日本語"));
    let admin = "/en/admin/users/2/profile";
    let r = owner
        .submit(
            admin,
            &[("version", "2"), ("email", ""), ("nickname", "New")],
            S::SEE_OTHER,
        )
        .await;
    assert_eq!(
        r.headers[header::LOCATION],
        "/en/admin/users/2/edit?saved=3"
    );
    assert_eq!(c.data(ME).await["nickname"], "New");
    owner
        .submit(
            admin,
            &[("version", "3"), ("role", "admin")],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    assert_eq!(c.data(ME).await["role"], "subscriber");
}

#[tokio::test]
async fn invalid_fields_keep_unrelated_edits_but_conflicts_show_only_current_data() {
    let owner = Client::installed_owner().await;
    let (c, _) = add(&owner, "sample", "subscriber").await;
    let path = "/account/settings";
    let draft = [
        ("version", "1"),
        ("nickname", "Unsaved"),
        ("bio", "Text"),
        ("website", "ftp://example.test"),
    ];
    let rejected = c.submit(path, &draft, S::UNPROCESSABLE_ENTITY).await;
    assert!(rejected.body.contains("Unsaved"));
    assert!(c.data(ME).await["nickname"].is_null());
    let admin = "/admin/users/2/profile";
    let invalid = owner
        .submit(
            admin,
            &[
                ("version", "1"),
                ("nickname", "KeepMe"),
                ("email", "invalid"),
            ],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    assert!(invalid.body.contains("KeepMe"));
    let ok = owner
        .put(MANAGED, &json!({"version":1,"nickname":"Newer"}), S::OK)
        .await;
    assert_eq!(value(ok)["data"]["nickname"], "Newer");
    let conflict = c.submit(path, &draft, S::CONFLICT).await;
    assert!(conflict.body.contains("Newer") && !conflict.body.contains("Unsaved"));
    let conflict = owner.submit(admin, &draft, S::CONFLICT).await;
    assert!(conflict.body.contains("Newer") && !conflict.body.contains("Unsaved"));
}

#[tokio::test]
async fn simultaneous_owner_and_member_edits_commit_once_and_keep_sessions() {
    let owner = Client::installed_owner().await;
    let (member, _) = add(&owner, "writer", "author").await;
    let edit = |client: &Client, path: &str, name: &str| {
        let request = Request::builder()
            .method(Method::PUT)
            .uri(path)
            .header(header::COOKIE, client.cookie.as_ref().unwrap())
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({"version":1,"nickname":name}).to_string()))
            .unwrap();
        client.app.clone().oneshot(request)
    };
    let (a, b) = tokio::join!(
        edit(&owner, MANAGED, "ByOwner"),
        edit(&member, ME, "ByMember")
    );
    let codes = (a.unwrap().status(), b.unwrap().status());
    assert!(matches!(codes, (S::CONFLICT, S::OK) | (S::OK, S::CONFLICT)));
    let saved = member.data(ME).await;
    assert_eq!(
        saved["nickname"],
        if codes.0 == S::OK {
            "ByOwner"
        } else {
            "ByMember"
        }
    );
    assert_eq!(saved["version"], 2);
    assert_eq!(owner.data(MANAGED).await, saved);
}
