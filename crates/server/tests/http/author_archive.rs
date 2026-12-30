//! Author collection requests must not fall through to the unfiltered feed.
use super::*;
use StatusCode as S;

const LEGACY: &str = "/api/blog/posts?author=owner";
const CURRENT: &str = "/api/v1/posts?author=owner";
const PREFS: &str = "/api/users/me/preferences";

async fn archive(c: &Client, path: &str) -> Value {
    let reply = c.request(Method::GET, path, None, None, S::OK).await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    let mut body: Value = serde_json::from_str(&reply.body).unwrap();
    if path.starts_with("/api/v1/") {
        assert_eq!(body["success"], true);
        assert!(body["data"]["more"].is_boolean());
        body["data"].take()
    } else {
        assert!(body.get("data").is_none());
        body
    }
}

async fn publish(c: &Client, slug: &str, terms: Value) {
    let mut input = json!({"slug":slug, "title":slug, "body":"Public copy"});
    input
        .as_object_mut()
        .unwrap()
        .extend(terms.as_object().unwrap().clone());
    c.post(POSTS, &input, S::CREATED).await;
}

#[tokio::test]
async fn archive_honors_privacy_even_after_an_authorized_read() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    let password = format!("Aa9!{:032x}", rand::random::<u128>());
    for (username, role) in [("staff", "admin"), ("other", "subscriber")] {
        owner
            .post(
                "/api/v1/admin/users",
                &json!({"username":username,"role":role,"password":password}),
                S::CREATED,
            )
            .await;
    }
    let staff = owner.login_as("staff", &password).await;
    let stranger = owner.login_as("other", &password).await;
    publish(&owner, "one", json!({})).await;
    publish(&staff, "two", json!({})).await;
    owner
        .post(
            "/api/v1/drafts",
            &json!({"slug":"later","title":"Draft","body":"Draft"}),
            S::CREATED,
        )
        .await;
    owner
        .put(
            "/api/admin/users/1",
            &json!({"website":"hidden.example.test","email":"contact@example.test","qq":"555555"}),
            S::OK,
        )
        .await;
    for path in [LEGACY, CURRENT] {
        let all = archive(&guest, path).await;
        assert_eq!(all["total"], 1);
        assert_eq!(all["items"][0]["slug"], "one");
        for private in [
            "email",
            "website",
            "github",
            "role",
            "qq",
            "author_id",
            "version",
        ] {
            assert!(all["items"][0].get(private).is_none());
        }
        let missing = archive(&guest, &path.replace("owner", "absent")).await;
        assert_eq!(missing["total_pages"], 0);
        for changes in [
            json!({"show_posts":false}),
            json!({"show_posts":true,"public_profile":false}),
        ] {
            owner.put(PREFS, &changes, S::OK).await;
            for c in [&owner, &staff] {
                assert_eq!(archive(c, path).await["items"][0]["slug"], "one");
            }
            for c in [&stranger, &guest] {
                assert_eq!(archive(c, path).await, missing);
                assert_eq!(
                    archive(c, &path.replace("owner", "staff")).await["items"][0]["slug"],
                    "two"
                );
            }
            assert_eq!(
                guest.data(POSTS).await["items"].as_array().unwrap().len(),
                2
            );
            owner
                .put(
                    PREFS,
                    &json!({"show_posts":true,"public_profile":true}),
                    S::OK,
                )
                .await;
            assert_eq!(archive(&guest, path).await["total"], 1);
        }
    }
}

#[tokio::test]
async fn taxonomy_intersection_precedes_the_archive_count_and_page() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    for path in [CATEGORIES, TAGS] {
        owner
            .post(path, &json!({"slug":"a","name":"A"}), S::CREATED)
            .await;
    }
    publish(&owner, "match-one", json!({"category":"a","tags":["a"]})).await;
    publish(&owner, "match-two", json!({"category":"a","tags":["a"]})).await;
    publish(&owner, "category-only", json!({"category":"a"})).await;
    publish(&owner, "tag-only", json!({"tags":["a"]})).await;
    for path in [LEGACY, CURRENT] {
        let base = format!("{path}&category=a&tag=a&page_size=1&lang=zh_Hant");
        for (n, expected) in [
            (1, json!("match-two")),
            (2, json!("match-one")),
            (3, Value::Null),
        ] {
            let result = archive(&guest, &format!("{base}&page={n}")).await;
            assert_eq!(result["total"], 2);
            assert_eq!(result["total_pages"], 2);
            assert_eq!(result["items"][0]["slug"], expected);
            if path == LEGACY {
                assert_eq!(result["items"][0]["id"], expected);
            }
        }
        assert_eq!(
            archive(&guest, &format!("{path}&tag=absent")).await["total"],
            0
        );
        for suffix in ["&page=0", "&page_size=201", "&page_size=0"] {
            guest
                .get(&format!("{path}{suffix}"), S::UNPROCESSABLE_ENTITY)
                .await;
        }
    }
}

/// Each router has its own cache and sessions, but both read the same file.
#[tokio::test]
async fn author_filter_tracks_commits_from_a_different_router() {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}?mode=rwc", dir.path().join("test.db").display());
    let writer = Client::install_on(Database::connect(&url).await.unwrap()).await;
    publish(&writer, "visible", json!({})).await;
    let reader = Client {
        app: rosetta::app(Database::connect(&url).await.unwrap(), ORIGIN)
            .await
            .unwrap(),
        cookie: None,
    };
    for (changes, expected) in [
        (json!({}), 1),
        (json!({"show_posts":false}), 0),
        (json!({"public_profile":false,"show_posts":true}), 0),
        (json!({"public_profile":true}), 1),
    ] {
        writer.put(PREFS, &changes, S::OK).await;
        for path in [LEGACY, CURRENT] {
            assert_eq!(archive(&writer, path).await["total"], 1);
            assert_eq!(archive(&reader, path).await["total"], expected);
        }
    }
}
