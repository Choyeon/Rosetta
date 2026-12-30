//! User and article rules exercised through the production router.
use super::*;
use StatusCode as S;

#[path = "users/account.rs"]
mod account;
#[path = "users/avatars.rs"]
mod avatars;
#[path = "users/byline.rs"]
mod byline;
#[path = "users/comments.rs"]
mod comments;
#[path = "users/covers.rs"]
mod covers;
#[path = "users/guests.rs"]
mod guests;
#[path = "users/image_helpers.rs"]
mod image_helpers;
#[path = "users/moderation.rs"]
mod moderation;
#[path = "users/reactions.rs"]
mod reactions;
#[path = "users/reports.rs"]
mod reports;

#[path = "users/directory.rs"]
mod directory;
#[path = "users/favorites.rs"]
mod favorites;
#[path = "users/history.rs"]
mod history;
#[path = "users/likes.rs"]
mod likes;
#[path = "users/messages.rs"]
mod messages;
#[path = "users/my_posts.rs"]
mod my_posts;
#[path = "users/notifications.rs"]
mod notifications;
#[path = "users/privacy.rs"]
mod privacy;
#[path = "users/profiles.rs"]
mod profiles;
#[path = "users/titles.rs"]
mod titles;

const USERS: &str = "/api/v1/admin/users";
const ME: &str = "/api/v1/users/me";
const PASSWORD: &str = "/api/v1/users/me/password";
const LOGIN: &str = "/api/v1/auth/login";
const BATCH: &str = "/api/v1/admin/posts";
const DRAFTS: &str = "/api/v1/drafts";

fn fresh() -> String {
    format!("Aa9!{:032x}", rand::random::<u128>())
}
fn value(reply: Reply) -> Value {
    let result: Value = serde_json::from_str(&reply.body).unwrap();
    assert!(!reply.body.contains("password_hash"));
    result
}
pub(super) async fn add(owner: &Client, username: &str, role: &str) -> (Client, String) {
    let password = fresh();
    let reply = value(
        owner
            .post(
                USERS,
                &json!({"username":username,"password":password,"role":role}),
                S::CREATED,
            )
            .await,
    );
    let user = owner.login_as(username, &password).await;
    assert_eq!(user.data(ME).await, reply["data"]);
    (user, password)
}

async fn patch(c: &Client, id: i64, data: Value, expected: S) -> Value {
    value(
        c.request(
            Method::PATCH,
            &format!("{USERS}/{id}"),
            Some(ORIGIN),
            Some(&data),
            expected,
        )
        .await,
    )
}

#[tokio::test]
async fn directory_is_staff_readable_but_only_owner_manages_access() {
    let owner = Client::installed_owner().await;
    let guest = Client {
        app: owner.app.clone(),
        cookie: None,
    };
    guest.get(USERS, S::UNAUTHORIZED).await;
    guest.get(ME, S::UNAUTHORIZED).await;
    let root = owner.data(ME).await;
    assert_eq!(root["role"], "super_admin");
    assert_eq!(root["is_superuser"], true);
    let new = json!({"username":"member","password":fresh()});
    owner
        .request(Method::POST, USERS, None, Some(&new), S::FORBIDDEN)
        .await;
    let created = value(owner.post(USERS, &new, S::CREATED).await);
    assert_eq!(created["data"]["role"], "subscriber");
    assert_eq!(
        value(owner.post(USERS, &new, S::BAD_REQUEST).await)["error_code"],
        "USERNAME_TAKEN"
    );
    let (admin, _) = add(&owner, "manager", "admin").await;
    assert_eq!(
        admin.data(USERS).await["items"].as_array().unwrap().len(),
        3
    );
    admin.get(&format!("{USERS}/2"), S::FORBIDDEN).await;
    admin.post(USERS, &new, S::FORBIDDEN).await;
    patch(&admin, 2, json!({"version":1,"role":"admin"}), S::FORBIDDEN).await;
    patch(
        &owner,
        2,
        json!({"version":1,"role":"super_admin"}),
        S::FORBIDDEN,
    )
    .await;
    patch(
        &owner,
        2,
        json!({"version":1,"is_superuser":true}),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    patch(
        &owner,
        1,
        json!({"version":1,"is_active":false}),
        S::BAD_REQUEST,
    )
    .await;
    patch(
        &owner,
        2,
        json!({"version":1,"role":"unknown"}),
        S::BAD_REQUEST,
    )
    .await;
    patch(
        &owner,
        999,
        json!({"version":1,"is_active":true}),
        S::NOT_FOUND,
    )
    .await;
    assert_eq!(
        owner.data(&format!("{USERS}/2")).await["role"],
        "subscriber"
    );
    assert_eq!(owner.data(ME).await, root);
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let path = format!("{prefix}/admin/users");
        let edit = format!("{path}/2/edit");
        assert!(owner.get(&path, S::OK).await.contains(&edit));
        assert!(!admin.get(&path, S::OK).await.contains("name=\"password\""));
        admin.get(&edit, S::FORBIDDEN).await;
        let response = owner.request(Method::GET, &edit, None, None, S::OK).await;
        assert!(response.body.contains("noindex, follow"));
        assert!(response.body.contains("name=\"version\""));
        assert_eq!(response.headers[header::CACHE_CONTROL], "no-store, private");
        guest.get(&path, S::SEE_OTHER).await;
    }
}

#[tokio::test]
async fn below_staff_roles_can_manage_their_account_but_not_content() {
    let owner = Client::installed_owner().await;
    for role in ["subscriber", "contributor", "author", "editor"] {
        let (member, _) = add(&owner, role, role).await;
        assert_eq!(member.data(ME).await["is_staff"], false);
        for path in [
            USERS,
            BATCH,
            DRAFTS,
            "/api/v1/trash",
            "/api/v1/scheduled",
            REVISIONS,
        ] {
            member.get(path, S::FORBIDDEN).await;
        }
        for path in [
            POSTS,
            TAGS,
            "/api/blog/posts/batch-status",
            "/api/admin/posts/batch",
            "/api/v1/preview",
        ] {
            member.post(path, &json!({}), S::FORBIDDEN).await;
        }
        for prefix in ["", "/en", "/ja", "/zh_Hant"] {
            let account = format!("{prefix}/account");
            assert!(member.get(&account, S::OK).await.contains("old_password"));
            let reply = member
                .request(
                    Method::GET,
                    &format!("{prefix}/admin"),
                    None,
                    None,
                    S::SEE_OTHER,
                )
                .await;
            assert_eq!(reply.headers[header::LOCATION], account);
        }
    }
}

#[tokio::test]
async fn access_changes_revoke_every_device_and_never_revive_an_old_session() {
    let owner = Client::installed_owner().await;
    let (a, password) = add(&owner, "visitor", "admin").await;
    let b = owner.login_as("visitor", &password).await;
    let same = patch(&owner, 2, json!({"version":1,"role":"admin"}), S::OK).await;
    assert_eq!(same["data"]["version"], 1);
    a.get(BATCH, S::OK).await;
    let banned = patch(&owner, 2, json!({"version":1,"is_banned":true}), S::OK).await;
    assert_eq!(banned["data"]["version"], 2);
    a.get(BATCH, S::UNAUTHORIZED).await;
    b.get(ME, S::UNAUTHORIZED).await;
    let guest = Client {
        app: owner.app.clone(),
        cookie: None,
    };
    let login = json!({"username":"visitor","password":password});
    guest.post(LOGIN, &login, S::FORBIDDEN).await;
    let stale = patch(
        &owner,
        2,
        json!({"version":1,"is_banned":false}),
        S::CONFLICT,
    )
    .await;
    assert_eq!(stale["error_code"], "USER_CHANGED");
    patch(
        &owner,
        2,
        json!({"version":2,"is_active":false,"is_banned":false}),
        S::OK,
    )
    .await;
    guest.post(LOGIN, &login, S::FORBIDDEN).await;
    patch(&owner, 2, json!({"version":3,"is_active":true}), S::OK).await;
    a.get(ME, S::UNAUTHORIZED).await;
    let active = owner.login_as("visitor", &password).await;
    patch(&owner, 2, json!({"version":4,"role":"author"}), S::OK).await;
    active.get(BATCH, S::UNAUTHORIZED).await;
    owner
        .login_as("visitor", &password)
        .await
        .get(BATCH, S::FORBIDDEN)
        .await;
    owner.get(BATCH, S::OK).await;
}

#[tokio::test]
async fn invalid_password_changes_keep_the_session_and_success_signs_out_all_devices() {
    let owner = Client::installed_owner().await;
    let (a, password) = add(&owner, "reader", "subscriber").await;
    let b = owner.login_as("reader", &password).await;
    let next = fresh();
    let wrong = value(
        a.post(
            PASSWORD,
            &json!({"old_password":fresh(),"new_password":next}),
            S::BAD_REQUEST,
        )
        .await,
    );
    assert_eq!(wrong["error_code"], "WRONG_PASSWORD");
    a.post(
        PASSWORD,
        &json!({"old_password":password,"new_password":"short"}),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    a.post(
        PASSWORD,
        &json!({"old_password":password,"new_password":password}),
        S::BAD_REQUEST,
    )
    .await;
    a.get(ME, S::OK).await;
    a.post(
        PASSWORD,
        &json!({"old_password":password,"new_password":next}),
        S::OK,
    )
    .await;
    a.get(ME, S::UNAUTHORIZED).await;
    b.get(ME, S::UNAUTHORIZED).await;
    a.post(
        LOGIN,
        &json!({"username":"reader","password":password}),
        S::UNAUTHORIZED,
    )
    .await;
    let c = owner.login_as("reader", &next).await;
    assert_eq!(c.data(ME).await["version"], 2);
    owner.get(USERS, S::OK).await;
}

async fn post_as(c: &Client, slug: &str) {
    c.post(
        POSTS,
        &json!({"slug":slug,"title":slug,"body":"Article"}),
        S::CREATED,
    )
    .await;
}

#[tokio::test]
async fn private_content_and_article_writes_follow_the_author() {
    let root = Client::installed_owner().await;
    let (admin, _) = add(&root, "writer", "admin").await;
    post_as(&root, "first-post").await;
    post_as(&admin, "mine").await;
    root.put(ARTICLE, &json!({"title":"Revision","body":"Text"}), S::OK)
        .await;
    let v = root.data(&format!("{ARTICLE}/edit")).await["version"].clone();
    root.post(
        DRAFTS,
        &json!({"slug":"first-post","title":"Hidden","body":"Private","base_version":v}),
        S::CREATED,
    )
    .await;
    let path = "/api/v1/drafts/first-post";
    let token = root.data(path).await["version"].clone();
    let schedule = json!({"version":token,"scheduled_at":"2096-03-01T12:00:00Z"});
    admin
        .put(&format!("{path}/schedule"), &schedule, S::FORBIDDEN)
        .await;
    root.put(&format!("{path}/schedule"), &schedule, S::OK)
        .await;
    assert_eq!(admin.data("/api/v1/scheduled").await["items"], json!([]));
    assert_eq!(admin.data(DRAFTS).await["total"], 0);
    assert_eq!(admin.data(BATCH).await["items"][0]["author_id"], 2);
    for url in [
        path,
        REVISIONS,
        "/api/v1/posts/first-post/edit",
        "/ja/admin/drafts/first-post/edit",
        "/admin/posts/first-post/edit",
    ] {
        assert!(!admin.get(url, S::FORBIDDEN).await.contains("Private"));
    }
    admin
        .put(
            ARTICLE,
            &json!({"title":"Other","body":"Text"}),
            S::FORBIDDEN,
        )
        .await;
    admin
        .request(Method::DELETE, ARTICLE, Some(ORIGIN), None, S::FORBIDDEN)
        .await;
    admin
        .post(
            &format!("{path}/publish"),
            &json!({"version":token}),
            S::FORBIDDEN,
        )
        .await;
    admin
        .post(
            &format!("{ARTICLE}/withdraw"),
            &json!({"version":v}),
            S::FORBIDDEN,
        )
        .await;
    root.put(
        "/api/v1/posts/mine",
        &json!({"title":"Approved","body":"Reviewed"}),
        S::OK,
    )
    .await;
    assert_eq!(admin.data(BATCH).await["items"][0]["author_id"], 2);
    assert_eq!(admin.data(ARTICLE).await["title"], "Revision");
    assert!(admin.data(ARTICLE).await.get("author_id").is_none());
    assert_ne!(
        admin.get("/admin/posts/new", S::OK).await,
        root.get("/admin/posts/new", S::OK).await
    );
}

#[tokio::test]
async fn native_batch_rejects_mixed_authors_legacy_status_skips_and_admin_matches_all() {
    let root = Client::installed_owner().await;
    let (admin, _) = add(&root, "writer", "admin").await;
    post_as(&root, "first-post").await;
    post_as(&admin, "mine").await;
    let rows = root.data(BATCH).await["items"].as_array().unwrap().clone();
    let ids: Vec<_> = rows.iter().map(|r| &r["id"]).collect();
    let items: Vec<_> = rows
        .iter()
        .map(|r| json!({"id":r["id"],"revision":r["revision"],"draft_version":r["draft_version"]}))
        .collect();
    admin
        .post(
            &format!("{BATCH}/batch"),
            &json!({"action":"delete","items":items}),
            S::FORBIDDEN,
        )
        .await;
    assert_eq!(root.data(BATCH).await["items"].as_array().unwrap().len(), 2);
    let status = "/api/blog/posts/batch-status";
    let result = value(
        admin
            .post(status, &json!({"post_ids":ids,"status":"draft"}), S::OK)
            .await,
    );
    assert_eq!(result["data"]["updated_count"], 1);
    root.get(ARTICLE, S::OK).await;
    admin.get("/api/v1/posts/mine", S::NOT_FOUND).await;
    let result = value(
        admin
            .post(
                "/api/admin/posts/batch",
                &json!({"post_ids":ids,"action":"pin"}),
                S::OK,
            )
            .await,
    );
    assert_eq!(result["affected_count"], 2);
    assert_eq!(root.data(ARTICLE).await["is_pinned"], true);
    let result = value(
        root.post(status, &json!({"post_ids":ids,"status":"published"}), S::OK)
            .await,
    );
    assert_eq!(result["data"]["updated_count"], 2);
    assert_eq!(admin.data(BATCH).await["items"][0]["author_id"], 2);
}
