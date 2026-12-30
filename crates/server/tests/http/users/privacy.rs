//! The two lookup keys, both API generations and SSR must agree on visibility.
use super::*;
use std::collections::BTreeSet;

const PREFS: &str = "/api/v1/users/me/preferences";
const OLD: &str = "/api/users/me/preferences";
const PAGE: &str = "/authors/owner";
const EMAIL: &str = "writer+public@example.test";
const SITE: &str = "https://personal.example.test";
const SOCIAL: &str = "https://github.com/author";
const PRIVATE: &str = "900123456";
const KEYS: [&str; 13] = [
    "id",
    "username",
    "nickname",
    "bio",
    "avatar",
    "cover_image",
    "avatar_source",
    "resolved_avatar_url",
    "title",
    "created_at",
    "email",
    "website",
    "github",
];

async fn seed(owner: &Client) {
    owner
        .put(
            "/api/admin/users/1",
            &json!({"nickname":"Writer & Co","bio":"About me","email":EMAIL,
        "qq":PRIVATE,"website":SITE,"github":SOCIAL,"avatar":"/media/internal.jpg",
        "cover_image":"https://private.example.test/user","avatar_source":"qq"}),
            S::OK,
        )
        .await;
    owner
        .post(
            POSTS,
            &json!({"slug":"first-post","title":"Published story","body":"Article"}),
            S::CREATED,
        )
        .await;
    owner
        .post(
            DRAFTS,
            &json!({"slug":"next","title":"Draft only","body":"Notes"}),
            S::CREATED,
        )
        .await;
}

async fn read(c: &Client, path: &str) -> Value {
    let reply = c.request(Method::GET, path, None, None, S::OK).await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
    let mut v = value(reply);
    if path.starts_with("/api/v1/") {
        v["data"].take()
    } else {
        v
    }
}

async fn check(c: &Client, email: &str, social: bool) {
    for base in ["/api/users", "/api/v1/users"] {
        for path in ["/1", "/username/owner"] {
            let a = read(c, &format!("{base}{path}")).await;
            assert_eq!(
                a.as_object()
                    .unwrap()
                    .keys()
                    .map(String::as_str)
                    .collect::<BTreeSet<_>>(),
                KEYS.into_iter().collect()
            );
            assert_eq!(a["email"], email);
            assert_eq!(a["nickname"], "Writer & Co");
            assert_eq!(a["website"].as_str(), social.then_some(SITE));
            assert_eq!(a["github"].as_str(), social.then_some(SOCIAL));
            assert!(a["avatar"].is_null() && a["cover_image"].is_null());
            assert!(!a.to_string().contains(PRIVATE));
        }
    }
}

#[tokio::test]
async fn profile_lookups_never_expand_to_account_metadata_or_share_privileged_results() {
    let owner = Client::installed_owner().await;
    seed(&owner).await;
    let guest = owner.visitor();
    let (other, _) = add(&owner, "subscriber", "subscriber").await;
    let (admin, _) = add(&owner, "admin", "admin").await;
    check(&owner, EMAIL, true).await;
    check(&guest, "***", true).await;
    check(&admin, EMAIL, true).await;
    check(&other, "***", true).await;
    let switches = read(&guest, "/api/users/username/owner/preferences").await;
    assert_eq!(
        switches,
        json!({"public_profile":true,"show_email":false,"show_posts":true,
        "show_social_links":true,"show_stats":true,"show_comments":true})
    );
    assert_eq!(read(&owner, PREFS).await["version"], 0);
    let data =
        json!({"show_email":true,"show_social_links":false,"theme":"dark","notify_by_email":false});
    let saved = value(owner.put(OLD, &data, S::OK).await);
    assert_eq!(saved.as_object().unwrap().len(), 8);
    assert_eq!(saved, read(&owner, OLD).await);
    check(&guest, EMAIL, false).await;
    check(&admin, EMAIL, true).await;
    check(&other, EMAIL, false).await;
    let html = guest.get(PAGE, S::OK).await;
    assert!(html.contains("mailto:writer+public@example.test"));
    assert!(!html.contains(SOCIAL) && !html.contains(SITE));
    owner
        .put(PREFS, &json!({"version":1,"show_email":false}), S::OK)
        .await;
    check(&guest, "***", false).await;
    check(&owner, EMAIL, true).await;
    let html = guest.get(PAGE, S::OK).await;
    assert!(
        !html.contains("mailto:") && !html.contains("***") && !html.contains("author-contacts")
    );
    assert_eq!(read(&owner, ME).await["qq"], PRIVATE);
    assert_eq!(read(&owner, PREFS).await["theme"], "dark");
    for path in [
        "/",
        "/posts",
        "/posts/first-post",
        "/api/v1/posts",
        ARTICLE,
        "/rss.xml",
        "/sitemap.xml",
        "/authors",
        "/api/users/authors",
    ] {
        let body = guest.get(path, S::OK).await;
        for text in [
            EMAIL,
            SITE,
            SOCIAL,
            PRIVATE,
            "private.example.test",
            "internal.jpg",
            "Draft only",
            "notify_by_email",
            "session_version",
        ] {
            assert!(!body.contains(text), "{path} included {text}");
        }
    }
}

#[tokio::test]
async fn closing_profile_hides_every_subresource_and_directory_even_after_warm_reads() {
    let owner = Client::installed_owner().await;
    seed(&owner).await;
    let guest = owner.visitor();
    let (staff, _) = add(&owner, "staff", "admin").await;
    let (other, _) = add(&owner, "reader", "author").await;
    let paths = [
        "/1",
        "/username/owner",
        "/username/owner/preferences",
        "/1/posts",
        "/1/stats",
        "/username/owner/posts",
        "/username/owner/stats",
    ];
    for root in ["/api/users", "/api/v1/users"] {
        for tail in paths {
            read(&guest, &format!("{root}{tail}")).await;
        }
        assert_eq!(read(&guest, &format!("{root}/authors")).await["total"], 1);
    }
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        for suffix in [PAGE, "/authors"] {
            assert!(
                guest
                    .get(&format!("{prefix}{suffix}"), S::OK)
                    .await
                    .contains("Writer &amp; Co")
            );
        }
    }
    owner
        .put(
            OLD,
            &json!({"public_profile":false,"show_social_links":false,"show_posts":false}),
            S::OK,
        )
        .await;
    for root in ["/api/users", "/api/v1/users"] {
        for tail in paths {
            let url = format!("{root}{tail}");
            for client in [&guest, &other] {
                let r = client
                    .request(Method::GET, &url, None, None, S::NOT_FOUND)
                    .await;
                assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
                assert_eq!(
                    r.body,
                    guest.get(&format!("{root}/999"), S::NOT_FOUND).await
                );
            }
            for client in [&owner, &staff] {
                read(client, &url).await;
            }
        }
        assert_eq!(read(&staff, &format!("{root}/authors")).await["total"], 0);
    }
    check(&staff, EMAIL, true).await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let url = format!("{prefix}{PAGE}");
        let missing = guest.get(&url, S::NOT_FOUND).await;
        assert!(missing.contains("noindex, follow") && !missing.contains("canonical"));
        assert_eq!(
            missing,
            guest
                .get(&format!("{prefix}/authors/unknown"), S::NOT_FOUND)
                .await
        );
        assert!(
            !guest
                .get(&format!("{prefix}/authors"), S::OK)
                .await
                .contains("Writer")
        );
        let elevated = staff.get(&url, S::OK).await;
        assert!(elevated.contains("noindex, follow") && elevated.contains(EMAIL));
        assert!(!elevated.contains("canonical") && !elevated.contains(PRIVATE));
        owner.get(&format!("{url}?public=true"), S::NOT_FOUND).await;
    }
    assert!(guest.get(ARTICLE, S::OK).await.contains("Published story"));
    owner.put(OLD, &json!({"public_profile":true}), S::OK).await;
    check(&guest, "***", false).await;
    assert_eq!(read(&guest, "/api/users/1/posts").await["total"], 0);
    assert_eq!(read(&staff, "/api/users/1/posts").await["total"], 1);
}

#[tokio::test]
async fn preferences_are_partial_owner_only_versioned_and_strictly_typed() {
    let owner = Client::installed_owner().await;
    let guest = owner.visitor();
    for path in [OLD, PREFS] {
        guest.get(path, S::UNAUTHORIZED).await;
        guest
            .put(path, &json!({"version":0}), S::UNAUTHORIZED)
            .await;
        owner
            .request(
                Method::PUT,
                path,
                None,
                Some(&json!({"version":0})),
                S::FORBIDDEN,
            )
            .await;
        for bad in [
            json!({"version":0,"show_email":null}),
            json!({"version":null}),
            json!({"version":-1}),
            json!({"version":0,"theme":"night"}),
            json!({"version":0,"user_id":1}),
            json!({"version":0,"show_posts":"false"}),
        ] {
            owner.put(path, &bad, S::UNPROCESSABLE_ENTITY).await;
        }
    }
    owner
        .put(PREFS, &json!({"show_email":true}), S::UNPROCESSABLE_ENTITY)
        .await;
    let before = owner.data(ME).await;
    let first =
        json!({"version":0,"show_email":true,"notify_by_email":false,"show_comments":false});
    owner.put(PREFS, &first, S::OK).await;
    owner.put(PREFS, &first, S::CONFLICT).await;
    let no_op = value(
        owner
            .put(PREFS, &json!({"version":1,"show_email":true}), S::OK)
            .await,
    );
    assert_eq!(no_op["data"]["version"], 1);
    owner.put(OLD, &json!({"show_stats":false}), S::OK).await;
    let p = owner.data(PREFS).await;
    assert_eq!(p["version"], 2);
    assert_eq!(p["notify_by_email"], false);
    assert_eq!(p["show_comments"], false);
    assert_eq!(p["show_email"], true);
    assert_eq!(owner.data(ME).await, before);
}

#[tokio::test]
async fn posts_and_counts_have_independent_visibility_and_only_list_live_articles() {
    let owner = Client::installed_owner().await;
    seed(&owner).await;
    let guest = owner.visitor();
    let (writer, _) = add(&owner, "second", "admin").await;
    writer
        .post(
            POSTS,
            &json!({"slug":"elsewhere","title":"Different author","body":"Article"}),
            S::CREATED,
        )
        .await;
    let list = "/api/users/1/posts";
    let stats = "/api/v1/users/username/owner/stats";
    assert_eq!(read(&guest, stats).await["posts_count"], 1);
    let posts = read(&guest, list).await;
    assert_eq!(posts["total"], 1);
    assert_eq!(posts["items"][0]["excerpt"], "Article");
    assert_eq!(
        read(&guest, "/api/users/authors?page_size=1&page=2").await["items"][0]["username"],
        "second"
    );
    owner.put(OLD, &json!({"show_stats":false}), S::OK).await;
    assert_eq!(read(&guest, stats).await["posts_count"], 0);
    assert_eq!(read(&guest, list).await["total"], 1);
    assert_eq!(read(&owner, stats).await["posts_count"], 1);
    let page = guest.get(PAGE, S::OK).await;
    assert!(page.contains("Published story") && !page.contains("1 篇文章"));
    assert!(!page.contains("Different author") && !page.contains("Draft only"));
    owner
        .put(OLD, &json!({"show_posts":false,"show_stats":true}), S::OK)
        .await;
    assert_eq!(read(&guest, stats).await["posts_count"], 0);
    assert_eq!(
        read(&guest, list).await,
        json!({"items":[],"total":0,"total_pages":0,"page":1,"page_size":10})
    );
    assert!(!guest.get(PAGE, S::OK).await.contains("Published story"));
    let directory = read(&guest, "/api/v1/users/authors").await;
    assert_eq!(directory["total"], 1);
    assert_eq!(directory["items"][0]["username"], "second");
    guest
        .get("/api/users/authors?page_size=101", S::UNPROCESSABLE_ENTITY)
        .await;
    guest
        .get("/api/users/1/posts?page=0", S::UNPROCESSABLE_ENTITY)
        .await;
    guest
        .get("/api/users/1/posts?page_size=51", S::UNPROCESSABLE_ENTITY)
        .await;
    guest.get("/authors?page=2", S::NOT_FOUND).await;
    guest.get("/authors/owner?page=2", S::NOT_FOUND).await;
    writer.delete("/api/v1/posts/elsewhere").await;
    assert_eq!(read(&guest, "/api/users/authors").await["total"], 0);
}

#[tokio::test]
async fn native_privacy_form_preserves_locale_and_displays_fresh_state_after_conflict() {
    let owner = Client::installed_owner().await;
    seed(&owner).await;
    owner
        .put(
            OLD,
            &json!({"show_comments":false,"theme":"system","notify_by_email":false}),
            S::OK,
        )
        .await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let path = format!("{prefix}/account/settings");
        let html = owner.get(&path, S::OK).await;
        assert!(
            html.contains(&format!("{prefix}/account/preferences"))
                && html.contains("name=\"show_email\"")
        );
        let url = format!("{prefix}{PAGE}");
        let public = owner.visitor().get(&url, S::OK).await;
        assert!(
            public.contains(&format!("{ORIGIN}{url}"))
                && public.contains(&format!("{prefix}/posts/first-post"))
        );
        assert!(!public.contains("mailto:"));
        let view = owner.get(&format!("{url}?public=true"), S::OK).await;
        assert!(!view.contains(EMAIL) && view.contains("/ja/authors/owner?public=true"));
    }
    let action = "/ja/account/preferences";
    let fields = [
        ("version", "1"),
        ("public_profile", "true"),
        ("show_email", "true"),
    ];
    let r = owner.submit(action, &fields, S::SEE_OTHER).await;
    assert_eq!(
        r.headers[header::LOCATION],
        "/ja/account/settings?preferences=2#privacy"
    );
    let p = owner.data(PREFS).await;
    assert_eq!(p["show_social_links"], false);
    assert_eq!(p["theme"], "system");
    assert_eq!(p["notify_by_email"], false);
    assert_eq!(p["show_comments"], false);
    check(&owner.visitor(), EMAIL, false).await;
    let stale = owner.submit(action, &[("version", "1")], S::CONFLICT).await;
    assert!(stale.body.contains("role=\"alert\""));
    assert_eq!(owner.data(PREFS).await, p);
    owner
        .submit(
            action,
            &[("version", "2"), ("notify_by_email", "true")],
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
}

#[tokio::test]
async fn username_links_are_encoded_and_changes_or_disabled_accounts_are_immediate() {
    let owner = Client::installed_owner().await;
    let (writer, _) = add(&owner, "first", "admin").await;
    writer
        .post(
            POSTS,
            &json!({"slug":"book","title":"Book","body":"Story"}),
            S::CREATED,
        )
        .await;
    let guest = owner.visitor();
    guest.get("/authors/first", S::OK).await;
    for (name, route) in [
        ("林 /?+#", "/authors/%E6%9E%97%20%2F%3F%2B%23"),
        ("..", "/authors/id/2"),
    ] {
        owner
            .put("/api/admin/users/2", &json!({"username":name}), S::OK)
            .await;
        let index = guest.get("/authors", S::OK).await;
        assert!(index.contains(route));
        let page = guest.get(route, S::OK).await;
        assert!(page.contains(&format!("{ORIGIN}{route}")));
        guest.get("/authors/first", S::NOT_FOUND).await;
    }
    patch(&owner, 2, json!({"version":3,"is_banned":true}), S::OK).await;
    for client in [&guest, &writer] {
        client.get("/authors/id/2", S::NOT_FOUND).await;
        client.get("/api/users/2", S::NOT_FOUND).await;
        assert_eq!(read(client, "/api/users/authors").await["total"], 0);
    }
    writer.get(PREFS, S::UNAUTHORIZED).await;
}

#[tokio::test]
async fn direct_preference_changes_take_effect_without_an_invalidation_event() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    seed(&owner).await;
    let mut p = db.preferences(1).await.unwrap();
    p.privacy.show_email = true;
    let mut p = db.save_preferences(1, &p).await.unwrap().unwrap();
    check(&guest, EMAIL, true).await;
    assert!(guest.get(PAGE, S::OK).await.contains(EMAIL));
    assert!(guest.get("/authors", S::OK).await.contains(PAGE));
    assert_eq!(read(&guest, "/api/users/1/stats").await["posts_count"], 1);

    // Skip both the HTTP write handler and the process-local cache invalidator.
    p.privacy.show_email = false;
    p.privacy.show_social_links = false;
    p.privacy.show_posts = false;
    let mut p = db.save_preferences(1, &p).await.unwrap().unwrap();
    check(&guest, "***", false).await;
    let page = guest.get(PAGE, S::OK).await;
    for text in [EMAIL, SITE, SOCIAL, "Published story"] {
        assert!(!page.contains(text));
    }
    assert!(!guest.get("/authors", S::OK).await.contains(PAGE));
    assert_eq!(read(&guest, "/api/users/1/stats").await["posts_count"], 0);
    assert_eq!(read(&guest, "/api/users/1/posts").await["total"], 0);
    p.privacy.public_profile = false;
    db.save_preferences(1, &p).await.unwrap().unwrap();
    for path in [
        PAGE,
        "/api/users/1",
        "/api/v1/users/username/owner",
        "/api/users/username/owner/preferences",
    ] {
        guest.get(path, S::NOT_FOUND).await;
    }
    check(&owner, EMAIL, true).await;
}

#[tokio::test]
async fn contributions_respect_profile_comment_and_stat_visibility_independently()
-> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let staff = Client::install_on(db.clone()).await;
    let (reader, _) = add(&staff, "contributor", "subscriber").await;
    let guest = staff.visitor();
    let list = "/api/users/2/comments";
    let newer = "/api/v1/users/2/comments";
    let stats = "/api/users/2/stats";
    let html = "/authors/id/2/comments";
    for slug in ["one", "two", "three"] {
        db.publish(slug, "Title", "Article").await?;
    }
    let text = "界".repeat(201);
    reader
        .post(
            "/api/posts/1/comments",
            &json!({"content":text}),
            S::CREATED,
        )
        .await;
    staff
        .post(
            "/api/posts/2/comments",
            &json!({"content":"Parent"}),
            S::CREATED,
        )
        .await;
    reader
        .post(
            "/api/posts/2/comments",
            &json!({"parent_id":2,"content":"<b>Reply</b>"}),
            S::CREATED,
        )
        .await;
    reader
        .post(
            "/api/posts/3/comments",
            &json!({"content":"广告"}),
            S::CREATED,
        )
        .await;
    reader
        .post("/api/blog/posts/1/like", &json!({}), S::OK)
        .await;
    assert_eq!(read(&guest, "/api/users/1/stats").await["total_likes"], 1);
    let first = read(&guest, &format!("{list}?page_size=1")).await;
    assert_eq!(
        first["items"][0]["post"],
        json!({"id":2,"title":"Title","slug":"two"})
    );
    assert_eq!(first["total_pages"], 2);
    assert_eq!(
        read(&guest, &format!("{newer}?page_size=1&page=2")).await["items"][0]["content"],
        "界".repeat(200) + "..."
    );
    assert_eq!(
        read(&guest, &format!("{list}?page=99")).await["items"],
        json!([])
    );
    guest
        .get(&format!("{list}?page_size=51"), S::UNPROCESSABLE_ENTITY)
        .await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let page = guest.get(&format!("{prefix}{html}"), S::OK).await;
        assert!(
            page.contains(&format!("{prefix}/comments/two/all#comment-3"))
                && page.contains("&lt;b&gt;Reply")
        );
    }
    reader.put(OLD, &json!({"show_posts":false}), S::OK).await;
    assert_eq!(read(&guest, stats).await["comments_count"], 2);
    reader.put(OLD, &json!({"show_stats":false}), S::OK).await;
    assert_eq!(read(&guest, stats).await["comments_count"], 0);
    assert_eq!(read(&guest, list).await["total"], 2);
    reader
        .put(
            OLD,
            &json!({"show_stats":true,"show_comments":false}),
            S::OK,
        )
        .await;
    assert_eq!(read(&guest, newer).await["total"], 0);
    assert_eq!(read(&guest, stats).await["comments_count"], 0);
    assert_eq!(read(&staff, newer).await["total"], 2);
    assert_eq!(read(&reader, list).await["total"], 2);
    assert!(
        !reader
            .get(&format!("{html}?public=true"), S::OK)
            .await
            .contains("Reply")
    );
    reader
        .put(OLD, &json!({"public_profile":false}), S::OK)
        .await;
    for path in [html, list, newer] {
        guest.get(path, S::NOT_FOUND).await;
    }
    db.withdraw("one", "base", None).await?;
    assert_eq!(read(&reader, list).await["total"], 1);
    assert_eq!(read(&guest, "/api/users/1/stats").await["total_likes"], 0);
    Ok(())
}
