use super::*;
use rosetta::CommentPolicy;

const LEGACY: &str = "/api/posts/1/comments";
const V1: &str = "/api/v1/posts/note/comments";
const GATE: &str = "/api/v1/posts/note/comments/settings";

async fn site(policy: CommentPolicy) -> anyhow::Result<Client> {
    let db = Database::connect("sqlite::memory:").await?;
    let c =
        Client::install_router(rosetta::app_with_comment_policy(db.clone(), ORIGIN, policy).await?)
            .await;
    for slug in ["note", "second", "third"] {
        db.publish(slug, "Story", "Body").await?;
    }
    Ok(c)
}
fn draft() -> Value {
    json!({"author_name":" Summer ","content":"<em>Visit</em>","author_email":"marker@example.test",
    "author_website":"https://example.test/","qq":"12345678","github":"synthetic-name","author_avatar_source":"github"})
}

#[tokio::test]
async fn guests_have_public_byline_but_no_owner_or_private_fields() -> anyhow::Result<()> {
    let c = site(Default::default()).await?;
    let guest = c.visitor();
    guest
        .request(Method::POST, V1, None, Some(&draft()), S::FORBIDDEN)
        .await;
    for (k, v) in [
        ("author_name", "x"),
        ("author_name", "  "),
        ("author_name", "<em>"),
        ("author_email", "invalid"),
        ("author_website", "javascript:alert(1)"),
        ("github", "name--2"),
        ("qq", "1234"),
        ("avatar_source", "invalid"),
    ] {
        let mut d = draft();
        d[k] = json!(v);
        guest.post(V1, &d, S::UNPROCESSABLE_ENTITY).await;
    }
    let root =
        value(c.post(V1, &json!({"content":"Root"}), S::CREATED).await)["data"]["id"].clone();
    let mut d = draft();
    d["parent_id"] = root;
    let reply = value(guest.post(LEGACY, &d, S::CREATED).await);
    assert!(reply["user_id"].is_null() && reply["is_guest"] == true);
    assert_eq!(reply["author_name"], "Summer");
    let bad = guest.post(V1, &d, S::TOO_MANY_REQUESTS).await;
    assert_eq!(bad.headers[header::RETRY_AFTER], "30");
    d["parent_id"] = reply["id"].clone();
    assert_eq!(
        value(guest.post(LEGACY, &d, S::UNPROCESSABLE_ENTITY).await)["error_code"],
        "NESTED_REPLY_TOO_DEEP"
    );
    d["parent_id"] = json!(1);
    assert_eq!(
        value(
            guest
                .post("/api/posts/2/comments", &d, S::UNPROCESSABLE_ENTITY)
                .await
        )["error_code"],
        "COMMENT_PARENT_WRONG_POST"
    );
    for path in [
        LEGACY,
        V1,
        "/api/blog/posts/1/comments",
        "/api/comments/1/replies",
        "/en/comments/note",
        "/comments/note/all",
        "/comments/note?thread=1",
    ] {
        let body = guest.get(path, S::OK).await;
        assert!(body.contains("Summer") && body.contains("https://example.test/"));
        for hidden in [
            "marker@",
            "12345678",
            "synthetic-name",
            "guest_network",
            "0.0.x.x",
        ] {
            assert!(!body.contains(hidden));
        }
    }
    assert_eq!(c.data("/api/v1/users/me/comments").await["total"], 1);
    Ok(())
}

#[tokio::test]
async fn guest_policy_order_and_captcha_consumption() -> anyhow::Result<()> {
    let c = site(CommentPolicy {
        captcha: true,
        max_length: 10,
        nested: false,
        ..Default::default()
    })
    .await?;
    let g = c.visitor();
    let key = g.data("/api/v1/captcha").await["key"].clone();
    let mut d =
        json!({"content":"hello","author_name":"Visitor","captcha_code":"?","captcha_key":key});
    for (body, code, status) in [
        (draft(), "COMMENT_TOO_LONG", S::UNPROCESSABLE_ENTITY),
        (
            json!({"content":"abc","parent_id":1}),
            "COMMENT_NESTING_DISABLED",
            S::UNPROCESSABLE_ENTITY,
        ),
        (json!({"content":"abc"}), "CAPTCHA_REQUIRED", S::BAD_REQUEST),
        (d.clone(), "CAPTCHA_INVALID", S::BAD_REQUEST),
        (d.clone(), "CAPTCHA_EXPIRED", S::BAD_REQUEST),
    ] {
        assert_eq!(
            value(g.post(LEGACY, &body, status).await)["error_code"],
            code
        );
    }
    let issue: Value = serde_json::from_str(&g.get("/api/captcha", S::OK).await)?;
    assert!(
        issue["image"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,iVBOR")
    );
    for (path, code) in [
        ("/api/v1/captcha/verify", "CAPTCHA_INVALID"),
        ("/api/captcha/verify", "CAPTCHA_EXPIRED"),
    ] {
        let error = g
            .post(
                path,
                &json!({"key":issue["key"],"code":"?"}),
                S::BAD_REQUEST,
            )
            .await;
        assert_eq!(value(error)["error_code"], code);
    }
    d["captcha_key"] = issue["key"].clone();
    assert_eq!(
        value(g.post(V1, &d, S::BAD_REQUEST).await)["error_code"],
        "CAPTCHA_EXPIRED"
    );
    c.post(V1, &json!({"content":"hello"}), S::CREATED).await;
    assert!(!c.get("/comments/note", S::OK).await.contains("reply-form"));
    let html = g.get("/comments/note", S::OK).await;
    assert!(html.contains("captcha_key") && !html.contains("guest-reply"));
    Ok(())
}

#[tokio::test]
async fn staff_close_reopen_preserves_reads_and_precedes_guest_gate() -> anyhow::Result<()> {
    for enabled in [false, true] {
        let c = site(CommentPolicy {
            enabled,
            guests: false,
            ..Default::default()
        })
        .await?;
        let g = c.visitor();
        let (reader, _) = add(&c, "reader", "subscriber").await;
        assert_eq!(g.data("/api/v1/posts/note").await["allow_comments"], true);
        if enabled {
            c.post(LEGACY, &json!({"content":"kept"}), S::CREATED).await;
        }
        let allow = |v| json!({"allow_comments":v});
        reader
            .request(
                Method::PATCH,
                GATE,
                Some(ORIGIN),
                Some(&allow(false)),
                S::FORBIDDEN,
            )
            .await;
        c.request(
            Method::PATCH,
            GATE,
            Some(ORIGIN),
            Some(&allow(false)),
            S::OK,
        )
        .await;
        assert_eq!(g.data("/api/v1/posts/note").await["allow_comments"], false);
        assert_eq!(g.data(V1).await["total"], i32::from(enabled));
        for a in [&c, &g] {
            let error = value(a.post(V1, &json!({"content":"closed"}), S::FORBIDDEN).await);
            assert_eq!(
                error["error_code"],
                if enabled {
                    "COMMENT_POST_CLOSED"
                } else {
                    "COMMENTS_DISABLED"
                }
            );
            assert!(!a.get("/comments/note", S::OK).await.contains("reply-form"));
        }
        c.request(Method::PATCH, GATE, Some(ORIGIN), Some(&allow(true)), S::OK)
            .await;
        assert_eq!(
            value(g.post(V1, &draft(), S::FORBIDDEN).await)["error_code"],
            if enabled {
                "COMMENT_GUEST_NOT_ALLOWED"
            } else {
                "COMMENTS_DISABLED"
            }
        );
        assert_eq!(
            value(
                g.post("/api/posts/missing/comments", &draft(), S::NOT_FOUND)
                    .await
            )["error_code"],
            "POST_NOT_FOUND"
        );
    }
    Ok(())
}

#[tokio::test]
async fn sensitive_terms_force_review_or_rejection_without_rewriting_content() -> anyhow::Result<()>
{
    for antispam in [true, false] {
        let c = site(CommentPolicy {
            antispam,
            ..Default::default()
        })
        .await?;
        for (id, text, status) in [
            (1, "加微群领资料", "rejected"),
            (2, "Click HERE", "pending"),
            (3, "广告 ca<b>sino</b>", "rejected"),
        ] {
            let path = format!("/api/posts/{id}/comments");
            for a in [&c.visitor(), &c] {
                let mut d = json!({"content":text});
                if a.cookie.is_none() {
                    d["author_name"] = json!("Visitor")
                }
                let row = value(a.post(&path, &d, S::CREATED).await);
                assert_eq!(row["status"], if antispam { status } else { "approved" });
                assert_eq!(row["content"], text);
            }
            let list: Value = serde_json::from_str(&c.visitor().get(&path, S::OK).await)?;
            assert_eq!(list["total"], if antispam { 0 } else { 2 });
        }
    }
    Ok(())
}
