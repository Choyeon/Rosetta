use super::*;
use rosetta_database::Role;

const LEGACY: &str = "/api/admin/users";
const RESET: &str = "/api/v1/admin/users/2/reset-password";
const OLD_RESET: &str = "/api/admin/users/2/reset-password";

async fn directory_fixture() -> Client {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let client = Client::install_on(db.clone()).await;
    for (name, role, active, banned) in [
        ("alex +&", Role::Author, true, false),
        ("Alex +&2", Role::Author, true, false),
        ("alex +&3", Role::Author, false, true),
        ("alex +&4", Role::Editor, true, true),
        ("alex +&5", Role::Admin, true, false),
        ("alex +&6", Role::Author, false, false),
    ] {
        let mut u = db
            .create_user(name, "fixture", role, active)
            .await
            .unwrap()
            .unwrap();
        if banned {
            u.is_banned = true;
            db.change_access(&u).await.unwrap();
        }
    }
    client
}

#[tokio::test]
async fn directory_preserves_false_flags_role_groups_and_both_pagination_contracts() {
    let owner = directory_fixture().await;
    for (query, ids) in [
        ("is_staff=1", vec![6, 1]),
        ("is_staff=true&is_superuser=false", vec![6]),
        ("is_superuser=true", vec![1]),
        ("is_staff=false&is_banned=false", vec![7, 3, 2]),
        ("is_active=true", vec![6, 5, 3, 2, 1]),
        ("is_active=false&is_banned=1", vec![4]),
        ("role=normal&status=inactive", vec![7, 4]),
        ("role=staff&status=active", vec![6]),
        ("role=super_admin", vec![1]),
        ("role=editor&status=banned", vec![5]),
        (
            "role=author&status=active&search=%20AlEx+%2B%26%20",
            vec![3, 2],
        ),
        ("search=nomatch", vec![]),
    ] {
        let data = owner.data(&format!("{USERS}?{query}")).await;
        let bare: Value =
            serde_json::from_str(&owner.get(&format!("{LEGACY}?{query}"), S::OK).await).unwrap();
        assert!(bare.get("data").is_none() && bare.get("success").is_none());
        for key in ["items", "total", "page", "page_size", "total_pages"] {
            assert_eq!(data[key], bare[key], "{query} {key}");
        }
        assert_eq!(data["total"], ids.len());
        assert_eq!(data["total_pages"], usize::from(!ids.is_empty()));
        assert_eq!(data["more"], false);
        let rows = data["items"].as_array().unwrap();
        assert_eq!(
            rows.iter()
                .map(|r| r["id"].as_i64().unwrap())
                .collect::<Vec<_>>(),
            ids
        );
        assert!(rows.iter().all(|r| {
            r.as_object().unwrap().len() == 10
                && [
                    "id",
                    "username",
                    "nickname",
                    "email",
                    "role",
                    "is_staff",
                    "is_superuser",
                    "is_active",
                    "is_banned",
                    "version",
                ]
                .iter()
                .all(|key| r.get(*key).is_some())
        }));
    }
    let q = "role=author&status=active&page_size=1";
    let first = owner.data(&format!("{USERS}?{q}")).await;
    assert_eq!(first["total_pages"], 2);
    assert_eq!(first["more"], true);
    assert_eq!(first["items"][0]["id"], 3);
    let last = owner.data(&format!("{USERS}?{q}&page=2")).await;
    assert_eq!(last["items"][0]["id"], 2);
    assert_eq!(last["more"], false);
    owner
        .get(&format!("{USERS}?{q}&page=3"), S::NOT_FOUND)
        .await;
    let past: Value =
        serde_json::from_str(&owner.get(&format!("{LEGACY}?{q}&page=3"), S::OK).await).unwrap();
    assert_eq!(past["total"], 2);
    assert_eq!(past["items"], json!([]));
    for param in [
        "page=0",
        "page_size=0",
        "page_size=101",
        "page_size=no",
        "is_active=maybe",
        "status=unknown",
        "status=active&is_banned=1",
        "search=%00",
        "page=1&page=2",
    ] {
        for api in [USERS, LEGACY] {
            let result = owner
                .get(&format!("{api}?{param}"), S::UNPROCESSABLE_ENTITY)
                .await;
            assert!(result.contains("VALIDATION_FAILED"));
        }
    }
    assert!(
        owner
            .get(&format!("{USERS}?role=invalid"), S::BAD_REQUEST)
            .await
            .contains("INVALID_ROLE")
    );
    owner.visitor().get(LEGACY, S::UNAUTHORIZED).await;
}

#[tokio::test]
async fn filtered_native_links_encode_the_search_and_keep_the_page_in_every_language() {
    let owner = directory_fixture().await;
    let query = "search=alex+%2B%26&role=author&status=active&page_size=1";
    let filtered = owner
        .get(
            "/en/admin/users?is_staff=0&is_banned=false&page_size=1",
            S::OK,
        )
        .await;
    assert!(filtered.contains("Dashboard access") && filtered.contains("Banned"));
    assert!(filtered.contains("is_staff=false&amp;is_banned=false&amp;page_size=1&amp;page=2"));
    assert!(filtered.contains("name=\"is_staff\" value=\"false\""));
    let encoded = query.replace('&', "&amp;");
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let path = format!("{prefix}/admin/users");
        let html = owner.get(&format!("{path}?{query}"), S::OK).await;
        assert!(html.contains(&format!("{path}?{encoded}&amp;page=2")));
        assert!(html.contains("/admin/users/3/edit"));
        assert!(!html.contains("/admin/users/2/edit"));
        let last = owner.get(&format!("{path}?{query}&page=2"), S::OK).await;
        assert!(last.contains(&format!("/ja/admin/users?{encoded}&amp;page=2")));
        assert!(last.contains(&format!("{path}?{encoded}\"")));
        assert!(last.contains("/admin/users/2/edit"));
        assert!(!last.contains("rel=\"next\""));
        let empty = owner
            .get(&format!("{path}?search=%22%3E%3Ctest%3E"), S::OK)
            .await;
        assert!(!empty.contains("<test>"));
        assert!(empty.contains("class=\"empty\""));
        owner
            .get(&format!("{path}?{query}&page=3"), S::NOT_FOUND)
            .await;
    }
}

#[tokio::test]
async fn reset_errors_do_not_change_sessions_or_versions() {
    let owner = Client::installed_owner().await;
    let (target, old) = add(&owner, "reader", "subscriber").await;
    let (staff, _) = add(&owner, "staff", "admin").await;
    let input = json!({"version":1,"new_password":fresh()});
    staff.get(LEGACY, S::OK).await;
    target.get(LEGACY, S::FORBIDDEN).await;
    for (path, new) in [
        (RESET, input.clone()),
        (OLD_RESET, json!({"new_password":fresh()})),
    ] {
        owner.visitor().post(path, &new, S::UNAUTHORIZED).await;
        staff.post(path, &new, S::FORBIDDEN).await;
        target.post(path, &new, S::FORBIDDEN).await;
        owner
            .request(Method::POST, path, None, Some(&new), S::FORBIDDEN)
            .await;
        let own = path.replace("/2/", "/1/");
        assert_eq!(
            value(owner.post(&own, &new, S::BAD_REQUEST).await)["error_code"],
            "SELF_CHANGE"
        );
        owner
            .post(&path.replace("/2/", "/999/"), &new, S::NOT_FOUND)
            .await;
    }
    for (data, status, code) in [
        (
            json!({"new_password":fresh()}),
            S::UNPROCESSABLE_ENTITY,
            "VALIDATION_FAILED",
        ),
        (
            json!({"version":1,"new_password":fresh(),"role":"admin"}),
            S::UNPROCESSABLE_ENTITY,
            "VALIDATION_FAILED",
        ),
        (
            json!({"version":1,"new_password":"short"}),
            S::UNPROCESSABLE_ENTITY,
            "WEAK_PASSWORD",
        ),
        (
            json!({"version":1,"new_password":old}),
            S::BAD_REQUEST,
            "PASSWORD_UNCHANGED",
        ),
        (
            json!({"version":1,"new_password":fresh(),"confirm_password":fresh()}),
            S::BAD_REQUEST,
            "PASSWORD_MISMATCH",
        ),
        (
            json!({"version":2,"new_password":fresh()}),
            S::CONFLICT,
            "USER_CHANGED",
        ),
    ] {
        let reply = owner.post(RESET, &data, status).await;
        assert!(!reply.body.contains(data["new_password"].as_str().unwrap()));
        assert_eq!(value(reply)["error_code"], code);
    }
    assert_eq!(target.data(ME).await["version"], 1);
    assert_eq!(owner.data(ME).await["version"], 1);
}

#[tokio::test]
async fn concurrent_resets_of_the_same_version_commit_once() {
    let owner = Client::installed_owner().await;
    let (target, _) = add(&owner, "author", "author").await;
    let send = |password: &str| {
        let req = Request::builder()
            .method(Method::POST)
            .uri(RESET)
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::COOKIE, owner.cookie.as_ref().unwrap())
            .body(Body::from(
                json!({"new_password": password, "version":1}).to_string(),
            ))
            .unwrap();
        owner.app.clone().oneshot(req)
    };
    let a = fresh();
    let b = fresh();
    let (one, two) = tokio::join!(send(&a), send(&b));
    let (winner, loser) = match (one.unwrap().status(), two.unwrap().status()) {
        (S::OK, S::CONFLICT) => (a, b),
        (S::CONFLICT, S::OK) => (b, a),
        statuses => panic!("expected one committed reset and one conflict, got {statuses:?}"),
    };
    target.get(ME, S::UNAUTHORIZED).await;
    owner
        .post(
            LOGIN,
            &json!({"username":"author","password":loser}),
            S::UNAUTHORIZED,
        )
        .await;
    let logged_in = owner.login_as("author", &winner).await;
    assert_eq!(logged_in.data(ME).await["version"], 2);
}

#[tokio::test]
async fn reset_invalidates_all_target_devices_and_rejects_replay() {
    let owner = Client::installed_owner().await;
    let (first, old) = add(&owner, "operator", "admin").await;
    let second = owner.login_as("operator", &old).await;
    let next = fresh();
    let payload = json!({"new_password":next,"version":1});
    let reply = owner.post(RESET, &payload, S::OK).await;
    assert!(!reply.headers.contains_key(header::SET_COOKIE));
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    assert_eq!(
        value(reply),
        json!({"success":true,"data":{"id":2,"version":2}})
    );
    for c in [&first, &second] {
        c.get(ME, S::UNAUTHORIZED).await;
        c.get(USERS, S::UNAUTHORIZED).await;
    }
    owner.post(RESET, &payload, S::CONFLICT).await;
    owner
        .post(
            LOGIN,
            &json!({"username":"operator","password":old}),
            S::UNAUTHORIZED,
        )
        .await;
    let third = owner.login_as("operator", &next).await;
    assert_eq!(third.data(ME).await["version"], 2);
    let final_pw = fresh();
    let result = owner
        .post(OLD_RESET, &json!({"new_password":final_pw}), S::OK)
        .await;
    assert_eq!(
        value(result),
        json!({"success":true,"message":"密码已重置"})
    );
    third.get(ME, S::UNAUTHORIZED).await;
    let fourth = owner.login_as("operator", &final_pw).await;
    assert_eq!(fourth.data(ME).await["version"], 3);
    assert_eq!(owner.data(ME).await["id"], 1);
}

#[tokio::test]
async fn native_reset_requires_confirmation_never_echoes_passwords_and_keeps_restrictions() {
    let owner = Client::installed_owner().await;
    let (staff, _) = add(&owner, "operator", "admin").await;
    let next = fresh();
    let fields = [
        ("version", "1"),
        ("new_password", next.as_str()),
        ("confirm_password", next.as_str()),
    ];
    staff
        .submit("/admin/users/2/reset-password", &fields, S::FORBIDDEN)
        .await;
    owner
        .submit("/admin/users/1/reset-password", &fields, S::BAD_REQUEST)
        .await;
    for (prefix, label) in [
        ("", "确认新密码"),
        ("/en", "Confirm new password"),
        ("/ja", "新しいパスワードの確認"),
        ("/zh_Hant", "確認新密碼"),
    ] {
        let path = format!("{prefix}/admin/users/2/reset-password");
        let edit = owner
            .get(&format!("{prefix}/admin/users/2/edit"), S::OK)
            .await;
        assert!(edit.contains(label) && edit.contains(&path));
        let mut mismatch = fields;
        mismatch[2].1 = "different";
        for payload in [&fields[..2], &mismatch[..]] {
            let bad = owner.submit(&path, payload, S::BAD_REQUEST).await;
            assert!(bad.body.contains("role=\"alert\"") && bad.body.contains(label));
            assert!(!bad.body.contains(&next));
        }
    }
    let path = "/en/admin/users/2/reset-password";
    patch(
        &owner,
        2,
        json!({"version":1,"is_banned":true,"is_active":false}),
        S::OK,
    )
    .await;
    owner.submit(path, &fields, S::CONFLICT).await;
    let mut latest = fields;
    latest[0].1 = "2";
    let ok = owner.submit(path, &latest, S::SEE_OTHER).await;
    let location = ok.headers[header::LOCATION].to_str().unwrap();
    assert!(location.starts_with("/en/admin/users/2/edit?") && !location.contains(&next));
    let result = owner.get(location, S::OK).await;
    assert!(result.contains("Password reset.") && !result.contains(&next));
    let user = owner.data(&format!("{USERS}/2")).await;
    assert_eq!(user["version"], 3);
    assert_eq!(user["is_banned"], true);
    assert_eq!(user["is_active"], false);
    owner
        .post(
            LOGIN,
            &json!({"username":"operator","password":next}),
            S::FORBIDDEN,
        )
        .await;
}

#[tokio::test]
async fn roster_is_staff_only_searchable_and_limited_to_public_columns() {
    let owner = Client::installed_owner().await;
    let (member, _) = add(&owner, "zulu", "subscriber").await;
    let (admin, _) = add(&owner, "alpha", "admin").await;
    member
        .put(
            "/api/users/me",
            &json!({"nickname":"Summer","bio":"private-marker","qq":"7654321"}),
            S::OK,
        )
        .await;
    let old = "/api/users/";
    let new = "/api/v1/users/";
    for root in [old, new] {
        owner.visitor().get(root, S::UNAUTHORIZED).await;
        member.get(root, S::FORBIDDEN).await;
        for key in [
            "page=0",
            "page_size=101",
            "page_size=nonsense",
            &format!("search={}", "x".repeat(101)),
        ] {
            admin
                .get(&format!("{root}?{key}"), S::UNPROCESSABLE_ENTITY)
                .await;
        }
    }
    for (q, name, total) in [
        ("sort=username&order=asc&page_size=1", "alpha", 3),
        ("sort=username&order=desc&page_size=1&page=2", "owner", 3),
        ("search=SuMMer", "zulu", 1),
        ("search=ZUL", "zulu", 1),
    ] {
        let legacy: Value =
            serde_json::from_str(&admin.get(&format!("{old}?{q}"), S::OK).await).unwrap();
        assert_eq!(legacy["total"], total);
        assert_eq!(legacy["total_pages"], total);
        assert!(legacy.get("data").is_none());
        let page = owner.data(&format!("{new}?{q}")).await;
        assert_eq!(page["items"], legacy["items"]);
        let row = &page["items"][0];
        assert_eq!(row["username"], name);
        let keys = [
            "id",
            "username",
            "nickname",
            "role",
            "is_active",
            "created_at",
            "avatar",
            "resolved_avatar_url",
            "title",
        ];
        assert_eq!(row.as_object().unwrap().len(), keys.len());
        assert!(keys.iter().all(|k| row.get(k).is_some()));
        assert!(!row.to_string().contains("private-marker"));
    }
    let past = admin.data("/api/v1/users/?page=4&page_size=1").await;
    assert_eq!(past["total"], 3);
    assert_eq!(past["items"], json!([]));
    assert_eq!(past["more"], false);
}

#[tokio::test]
async fn legacy_password_uses_current_password_and_revokes_all_devices() {
    let owner = Client::installed_owner().await;
    let (member, old) = add(&owner, "member", "subscriber").await;
    let device = owner.login_as("member", &old).await;
    let path = "/api/users/me/change-password";
    let next = fresh();
    let change = json!({"current_password":old,"new_password":next});
    owner.visitor().post(path, &change, S::UNAUTHORIZED).await;
    member
        .request(Method::POST, path, None, Some(&change), S::FORBIDDEN)
        .await;
    member
        .post(
            path,
            &json!({"old_password":old,"new_password":next}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    member
        .post(
            path,
            &json!({"current_password":fresh(),"new_password":next}),
            S::BAD_REQUEST,
        )
        .await;
    member
        .post(
            path,
            &json!({"current_password":old,"new_password":"short"}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    let response = value(member.post(path, &change, S::OK).await);
    assert_eq!(response, json!({"success":true,"message":"密码修改成功"}));
    for client in [&member, &device] {
        client.get(ME, S::UNAUTHORIZED).await;
    }
    let signed_in = owner.login_as("member", &next).await;
    let changed = value(
        signed_in
            .post(
                "/api/users/me/password",
                &json!({"old_password":next,"new_password":fresh()}),
                S::OK,
            )
            .await,
    );
    assert_eq!(changed["success"], true);
    signed_in.get(ME, S::UNAUTHORIZED).await;
}
