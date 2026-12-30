use super::history::call;
use super::*;

const OLD: &str = "/api/blog/users/me/likes";
const NEW: &str = "/api/v1/users/me/likes";
const TOGGLE: &str = "/api/blog/posts/1/like";
const LIKE: &str = "/api/v1/posts/hot/like";
const VIEW: &str = "/api/blog/posts/1/view";

#[tokio::test]
async fn readers_only_toggle_their_own_pair_and_share_only_the_total() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let guest = owner.visitor();
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("hot", "Title", "Text").await?;
    for path in [TOGGLE, LIKE] {
        call(&guest, Method::POST, path, S::UNAUTHORIZED).await;
        owner
            .request(Method::POST, path, None, None, S::FORBIDDEN)
            .await;
    }
    let empty = json!({"page":1,"page_size":20,"total":0,"total_pages":0,"items":[]});
    for path in [OLD, NEW] {
        call(&guest, Method::GET, path, S::UNAUTHORIZED).await;
    }
    assert_eq!(call(&reader, Method::GET, OLD, S::OK).await, empty);
    let html = "/en/posts/slug/hot";
    let plain = guest.get(html, S::OK).await;
    assert!(plain.contains("0 likes"));
    assert!(!plain.contains("aria-pressed") && !plain.contains("data-edition"));
    let old = call(&reader, Method::POST, &format!("{TOGGLE}?user_id=1"), S::OK).await;
    assert_eq!(
        old,
        json!({"success":true,"liked":true,"likes_count":1,"message":"点赞成功"})
    );
    assert_eq!(owner.data(&format!("{NEW}?user_id=2")).await, empty);
    for (client, liked) in [(&owner, false), (&reader, true)] {
        let snapshot = call(client, Method::POST, VIEW, S::OK).await;
        assert_eq!(snapshot["liked"], liked);
        assert_eq!(snapshot["likes_count"], 1);
        let page = client.get(html, S::OK).await;
        assert!(page.contains(&format!("aria-pressed=\"{liked}\"")));
        assert!(page.contains("1 like"));
    }
    let public = guest.get(html, S::OK).await;
    assert!(
        public.contains("1 like")
            && !public.contains("aria-pressed")
            && !public.contains("data-edition")
    );
    assert_eq!(
        call(&owner, Method::POST, LIKE, S::OK).await["data"],
        json!({"liked":true,"likes_count":2})
    );
    for path in [
        "/api/blog/posts/id/1",
        "/api/blog/posts/slug/hot",
        "/api/v1/posts/hot",
    ] {
        let result = call(&guest, Method::GET, path, S::OK).await;
        let article = result.get("data").unwrap_or(&result);
        assert_eq!(article["likes_count"], 2);
        assert!(article.get("liked").is_none());
    }
    let list = call(&reader, Method::GET, OLD, S::OK).await;
    assert_eq!(list, reader.data(NEW).await);
    assert_eq!(list["items"][0]["likes_count"], 2);
    assert_eq!(list["items"][0]["id"], 1);
    assert_eq!(
        call(&owner, Method::POST, TOGGLE, S::OK).await,
        json!({"success":true,"liked":false,"likes_count":1,"message":"已取消点赞"})
    );
    assert_eq!(
        call(&owner, Method::POST, "/api/v1/posts/hot/view", S::OK).await["data"],
        json!({"recorded":true,"liked":false,"likes_count":1})
    );
    patch(&owner, 2, json!({"version":1,"is_banned":true}), S::OK).await;
    call(&reader, Method::POST, TOGGLE, S::UNAUTHORIZED).await;
    call(&reader, Method::GET, NEW, S::UNAUTHORIZED).await;
    Ok(())
}

#[tokio::test]
async fn numeric_slug_validation_and_visibility_apply_before_paging() -> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await;
    db.publish("id", "First", "Body").await?;
    db.publish("1", "Second", "Text").await?;
    for raw in ["id", "nope", "1.1", "9223372036854775808", "%FF"] {
        let err = call(
            &c,
            Method::POST,
            &format!("/api/blog/posts/{raw}/like"),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert_eq!(err["errors"][0]["field"], "path.post_id");
    }
    for raw in ["0", "-1", "3"] {
        call(
            &c,
            Method::POST,
            &format!("/api/blog/posts/{raw}/like"),
            S::NOT_FOUND,
        )
        .await;
    }
    for path in [OLD, NEW] {
        let err = call(
            &c,
            Method::GET,
            &format!("{path}?page=0&page_size=101"),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
        assert_eq!(err["errors"].as_array().unwrap().len(), 2);
    }
    call(&c, Method::POST, TOGGLE, S::OK).await;
    assert_eq!(c.data(NEW).await["items"][0]["slug"], "id");
    call(&c, Method::POST, "/api/v1/posts/1/like", S::OK).await;
    let first = c.data(&format!("{NEW}?page_size=1")).await;
    assert_eq!(first["items"][0]["slug"], "1");
    assert_eq!(first["total_pages"], 2);
    db.withdraw("1", "base", None).await?;
    let first = c.data(&format!("{NEW}?page_size=1")).await;
    assert_eq!(first["total"], 1);
    assert_eq!(first["items"][0]["slug"], "id");
    call(&c, Method::POST, "/api/v1/posts/1/like", S::NOT_FOUND).await;
    assert_eq!(c.data(&format!("{NEW}?page=2")).await["items"], json!([]));
    Ok(())
}

#[tokio::test]
async fn localized_forms_are_idempotent_and_bound_to_the_reader_and_publication()
-> anyhow::Result<()> {
    let db = Database::connect("sqlite::memory:").await?;
    let c = Client::install_on(db.clone()).await;
    let (other, _) = add(&c, "other", "subscriber").await;
    db.publish("hot", "<em>Note</em>", "SecretBody").await?;
    for (prefix, title) in [
        ("", "我的点赞"),
        ("/en", "Liked posts"),
        ("/ja", "いいねした記事"),
        ("/zh_Hant", "我的按讚"),
    ] {
        let url = format!("{prefix}/account/likes");
        let article = format!("{prefix}/posts/slug/hot");
        c.visitor().get(&url, S::SEE_OTHER).await;
        assert!(
            c.get(&format!("{prefix}/account"), S::OK)
                .await
                .contains(&url)
        );
        let html = c.get(&article, S::OK).await;
        let stamp = html
            .split_once("data-edition=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let yes = [("slug", "hot"), ("liked", "true"), ("confirm", stamp)];
        other.submit(&url, &yes, S::CONFLICT).await;
        for _ in 0..2 {
            assert_eq!(
                c.submit(&url, &yes, S::SEE_OTHER).await.headers[header::LOCATION],
                article
            );
        }
        let list = c.get(&url, S::OK).await;
        assert!(list.contains(title) && list.contains("noindex, follow"));
        assert!(list.contains("&lt;em&gt;Note&lt;/em&gt;") && list.contains(&article));
        assert!(!list.contains("SecretBody"));
        let no = [
            ("slug", "hot"),
            ("liked", "false"),
            ("confirm", stamp),
            ("page", "1"),
        ];
        for _ in 0..2 {
            assert_eq!(
                c.submit(&url, &no, S::SEE_OTHER).await.headers[header::LOCATION],
                url
            );
        }
        assert_eq!(c.data(NEW).await["total"], 0);
        db.trash_post("hot", None).await?;
        db.publish("hot", "<em>Note</em>", "SecretBody").await?;
        c.submit(&url, &yes, S::CONFLICT).await;
        assert_eq!(c.data(NEW).await["total"], 0);
    }
    Ok(())
}

#[tokio::test]
async fn snapshot_failure_rolls_back_history_and_preserves_likes() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("likes.db").display());
    let db = Database::connect(&url).await?;
    let c = Client::install_on(db.clone()).await;
    db.publish("hot", "Title", "Text").await?;
    call(&c, Method::POST, TOGGLE, S::OK).await;
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("ALTER TABLE post_likes RENAME TO offline_likes")
        .execute(&pool)
        .await?;
    for (method, path, code) in [
        (Method::POST, VIEW, "INTERNAL_SERVER_ERROR"),
        (Method::POST, TOGGLE, "INTERNAL_SERVER_ERROR"),
        (Method::POST, LIKE, "SERVER_ERROR"),
        (Method::GET, OLD, "INTERNAL_SERVER_ERROR"),
        (Method::GET, NEW, "SERVER_ERROR"),
    ] {
        let result = call(&c, method, path, S::INTERNAL_SERVER_ERROR).await;
        assert_eq!(result["error_code"], code);
        assert!(!result.to_string().contains("post_likes"));
    }
    let page = c.get("/en/account/likes", S::INTERNAL_SERVER_ERROR).await;
    assert!(page.contains("noindex") && !page.contains("post_likes"));
    assert_eq!(c.data("/api/v1/users/me/history").await["total"], 0);
    sqlx::query("ALTER TABLE offline_likes RENAME TO post_likes")
        .execute(&pool)
        .await?;
    assert_eq!(c.data(NEW).await["total"], 1);
    assert_eq!(call(&c, Method::POST, VIEW, S::OK).await["liked"], true);
    pool.close().await;
    Ok(())
}
