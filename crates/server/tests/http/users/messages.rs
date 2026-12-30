use super::{history::call, notifications::fields, *};

const OLD: &str = "/api/messages";
const NEW: &str = "/api/v1/messages";
const PAGE: &str = "/account/messages";

async fn request(c: &Client, root: &str, method: Method, suffix: &str) -> Value {
    let mut result = call(c, method, &format!("{root}{suffix}"), S::OK).await;
    if root == NEW {
        assert_eq!(result["success"], true);
        result["data"].take()
    } else {
        assert!(result.get("data").is_none());
        result
    }
}

async fn send(c: &Client, root: &str, id: i64, content: &str) -> i64 {
    let mut result = value(
        c.post(
            root,
            &json!({"recipient_id":id,"content":content}),
            S::CREATED,
        )
        .await,
    );
    if root == NEW {
        result = result["data"].take();
    }
    assert_eq!(result["recipient_id"], id);
    assert_eq!(result["content"], content);
    assert!(result["created_at"].is_string());
    result["id"].as_i64().unwrap()
}

#[tokio::test]
async fn both_namespaces_enforce_participants_and_per_peer_read_state() {
    let owner = Client::installed_owner().await;
    let (a, _) = add(&owner, "amber", "subscriber").await;
    let (b, _) = add(&owner, "blue", "subscriber").await;
    for root in [OLD, NEW] {
        let empty = request(&a, root, Method::GET, "/conversations").await;
        assert_eq!(empty["total_pages"], 1);
        assert_eq!(empty["items"], json!([]));
        let thread = request(&a, root, Method::GET, "/3").await;
        assert_eq!(thread["total_pages"], 0);
        assert_eq!(thread["page_size"], 50);
        assert_eq!(thread["other_user"]["username"], "blue");
        assert!(thread["other_user"].get("email").is_none());
    }
    let one = send(&owner, OLD, 2, "first message").await;
    let two = send(&owner, NEW, 2, "second message").await;
    send(&b, NEW, 2, "blue message").await;
    send(&b, OLD, 1, "a separate conversation").await;
    let ack = format!("/{one}/read");
    for root in [OLD, NEW] {
        for who in [&owner, &b] {
            call(who, Method::PUT, &format!("{root}{ack}"), S::NOT_FOUND).await;
        }
        let rows = request(&a, root, Method::GET, "/conversations?page=2&page_size=1").await;
        assert_eq!(rows["total"], 2);
        assert_eq!(rows["items"][0]["user"]["id"], 1);
        assert_eq!(rows["items"][0]["unread_count"], 2);
        assert_eq!(
            rows["items"][0]["last_message"]["content"],
            "second message"
        );
        assert_eq!(rows["items"][0]["last_message"]["is_mine"], false);
        assert_eq!(
            request(&a, root, Method::GET, "/unread/count").await["count"],
            3
        );
        a.request(Method::HEAD, &format!("{root}/1"), None, None, S::OK)
            .await;
        assert_eq!(
            request(&a, root, Method::GET, "/unread/count").await["count"],
            3
        );
    }
    for root in [OLD, NEW] {
        assert_eq!(
            request(&a, root, Method::PUT, &ack).await,
            json!({"success":true})
        );
        assert_eq!(
            request(&a, root, Method::GET, "/unread/count").await["count"],
            2
        );
    }
    let segment = request(&a, OLD, Method::GET, "/1?page_size=1&page=2").await;
    assert_eq!(segment["total_pages"], 2);
    assert_eq!(segment["items"][0]["id"], one);
    assert_eq!(
        request(&a, NEW, Method::GET, "/unread/count").await["count"],
        1
    );
    let thread = request(&a, NEW, Method::GET, "/1").await;
    assert_eq!(thread["items"][1]["id"], two);
    assert_eq!(thread["items"][1]["is_read"], true);
    assert!(!thread.to_string().contains("separate conversation"));
    for root in [OLD, NEW] {
        assert_eq!(
            request(&a, root, Method::PUT, "/read-all/3").await,
            json!({"success":true})
        );
        assert_eq!(
            request(&a, root, Method::GET, "/unread/count").await["count"],
            0
        );
        assert_eq!(
            request(&owner, root, Method::GET, "/unread/count").await["count"],
            1
        );
    }
}

#[tokio::test]
async fn login_origin_bounds_and_request_body_are_required() {
    let owner = Client::installed_owner().await;
    let (member, _) = add(&owner, "reader", "subscriber").await;
    let payload = json!({"recipient_id":2,"content":"message"});
    for root in [OLD, NEW] {
        for (method, suffix) in [
            (Method::GET, "/conversations"),
            (Method::GET, "/unread/count"),
            (Method::GET, "/2"),
            (Method::POST, ""),
            (Method::PUT, "/1/read"),
            (Method::PUT, "/read-all/2"),
        ] {
            let path = format!("{root}{suffix}");
            owner
                .visitor()
                .request(
                    method.clone(),
                    &path,
                    Some(ORIGIN),
                    Some(&payload),
                    S::UNAUTHORIZED,
                )
                .await;
            if method != Method::GET {
                owner
                    .request(method, &path, None, Some(&payload), S::FORBIDDEN)
                    .await;
            }
        }
        for suffix in [
            "/2?page=0",
            "/conversations?page_size=101",
            "/conversations?page=bad",
            "/2?page_size=0",
        ] {
            owner
                .get(&format!("{root}{suffix}"), S::UNPROCESSABLE_ENTITY)
                .await;
        }
        owner
            .post(
                root,
                &json!({"recipient_id":1,"content":"self"}),
                S::BAD_REQUEST,
            )
            .await;
        owner
            .post(
                root,
                &json!({"recipient_id":777,"content":"missing"}),
                S::NOT_FOUND,
            )
            .await;
        owner.get(&format!("{root}/777"), S::NOT_FOUND).await;
        owner
            .post(
                &format!("{root}?recipient_id=2&content=ignored"),
                &json!({}),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
        for body in ["", " \n ", "a\0b", &"界".repeat(5001)] {
            owner
                .post(
                    root,
                    &json!({"recipient_id":2,"content":body}),
                    S::UNPROCESSABLE_ENTITY,
                )
                .await;
        }
    }
    assert_eq!(
        request(&member, NEW, Method::GET, "/unread/count").await["count"],
        0
    );
    send(&owner, NEW, 2, &"界".repeat(5000)).await;
    assert_eq!(
        request(&member, OLD, Method::GET, "/1").await["items"][0]["content"],
        "界".repeat(5000)
    );
}

#[tokio::test]
async fn localized_pages_escape_text_and_bind_both_actions_to_reader_and_peer() {
    let owner = Client::installed_owner().await;
    let (member, _) = add(&owner, "reader", "subscriber").await;
    let (third, _) = add(&owner, "other", "subscriber").await;
    let guest = owner.visitor();
    for (prefix, title) in [
        ("", "私信"),
        ("/en", "Messages"),
        ("/ja", "メッセージ"),
        ("/zh_Hant", "私訊"),
    ] {
        let path = format!("{prefix}{PAGE}");
        guest.get(&path, S::SEE_OTHER).await;
        let profile = format!("{prefix}/authors/owner");
        assert!(
            member
                .get(&profile, S::OK)
                .await
                .contains(&format!("{path}?to=1"))
        );
        assert!(
            !guest
                .get(&profile, S::OK)
                .await
                .contains(&format!("{path}?to=1"))
        );
        assert!(
            member
                .get(&format!("{prefix}/account"), S::OK)
                .await
                .contains(&path)
        );
        let r = member
            .request(Method::GET, &format!("{path}?to=1"), None, None, S::OK)
            .await;
        assert_eq!(r.headers[header::CACHE_CONTROL], "no-store, private");
        assert!(r.body.contains(title) && r.body.contains("noindex, follow"));
        assert!(r.body.contains("name=\"content\""));
    }
    let path = "/en/account/messages";
    let html = member.get(&format!("{path}?to=1"), S::OK).await;
    let mut send = fields(&html, path, "send");
    send.push(("content", "<script>sample</script> & text"));
    third.submit(path, &send, S::CONFLICT).await;
    let mut changed = send.clone();
    changed.iter_mut().find(|x| x.0 == "peer").unwrap().1 = "3";
    member.submit(path, &changed, S::CONFLICT).await;
    let reply = member.submit(path, &send, S::SEE_OTHER).await;
    assert_eq!(reply.headers[header::LOCATION], "/en/account/messages?to=1");
    let list = owner.get(path, S::OK).await;
    assert!(list.contains("1 unread") && list.contains("&lt;script&gt;sample&lt;/script&gt;"));
    assert!(!list.contains("<script>sample"));
    let read = fields(&list, path, "read");
    third.submit(path, &read, S::CONFLICT).await;
    owner.submit(path, &read, S::SEE_OTHER).await;
    assert!(owner.get(path, S::OK).await.contains("0 unread"));
    let thread = owner.get(&format!("{path}?to=2"), S::OK).await;
    assert!(thread.contains("&lt;script&gt;sample&lt;/script&gt; &amp; text"));
    assert!(
        !third
            .get(&format!("{path}?to=2"), S::OK)
            .await
            .contains("sample")
    );
    owner.get(&format!("{path}?to=777"), S::NOT_FOUND).await;
    owner.get(&format!("{path}?to=1"), S::BAD_REQUEST).await;
}
