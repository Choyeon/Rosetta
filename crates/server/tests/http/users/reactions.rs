use super::history::call;
use super::*;

const OLD: &str = "/api/comments/1/reactions";
const NEW: &str = "/api/v1/comments/1/reactions";
const HEART: &str = "%E2%9D%A4%EF%B8%8F";

async fn site() -> anyhow::Result<(Database, Client, Client)> {
    let db = Database::connect("sqlite::memory:").await?;
    let owner = Client::install_on(db.clone()).await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    db.publish("note", "Sample", "Body").await?;
    let comments = "/api/v1/posts/note/comments";
    owner
        .post(comments, &json!({"content":"Main comment"}), S::CREATED)
        .await;
    reader
        .post(
            comments,
            &json!({"content":"Reply","parent_id":1}),
            S::CREATED,
        )
        .await;
    Ok((db, owner, reader))
}

#[tokio::test]
async fn reactions_use_a_private_flag_and_repeat_the_same_receipt() -> anyhow::Result<()> {
    let (_, owner, reader) = site().await?;
    let guest = owner.visitor();
    let input = json!({"emoji":"❤️"});
    assert_eq!(
        call(&guest, Method::GET, OLD, S::OK).await,
        json!({"comment_id":1,"reactions":[],"total":0})
    );
    let receipt = value(reader.post(OLD, &input, S::CREATED).await);
    assert_eq!(receipt["user_id"], reader.data(ME).await["id"]);
    assert_eq!(receipt["comment_id"], 1);
    assert_eq!(receipt["emoji"], "❤️");
    assert!(receipt["created_at"].as_str().unwrap().ends_with('Z'));
    assert!(receipt["id"].as_i64().unwrap() > 0);
    assert_eq!(receipt.as_object().unwrap().len(), 5);
    assert_eq!(
        value(reader.post(NEW, &input, S::CREATED).await)["data"],
        receipt
    );
    assert_eq!(
        call(
            &owner,
            Method::DELETE,
            &format!("{OLD}/{HEART}"),
            S::NOT_FOUND
        )
        .await["error_code"],
        "NOT_FOUND"
    );
    assert_eq!(
        call(
            &owner,
            Method::DELETE,
            &format!("{NEW}/{HEART}"),
            S::NOT_FOUND
        )
        .await["error_code"],
        "REACTION_NOT_FOUND"
    );
    for (c, yes) in [(&guest, false), (&reader, true), (&owner, false)] {
        let expected =
            json!({"comment_id":1,"total":1,"reactions":[{"emoji":"❤️","count":1,"reacted":yes}]});
        assert_eq!(call(c, Method::GET, OLD, S::OK).await, expected);
        assert_eq!(c.data(NEW).await, expected);
    }
    owner.post(OLD, &input, S::CREATED).await;
    assert_eq!(guest.data(NEW).await["reactions"][0]["count"], 2);
    assert_eq!(
        call(&reader, Method::DELETE, &format!("{OLD}/{HEART}"), S::OK).await,
        json!({"success":true,"message":"表情反应已取消"})
    );
    call(
        &reader,
        Method::DELETE,
        &format!("{OLD}/{HEART}"),
        S::NOT_FOUND,
    )
    .await;
    assert_eq!(
        call(&owner, Method::DELETE, &format!("{NEW}/{HEART}"), S::OK).await,
        json!({"success":true,"data":{"comment_id":1,"emoji":"❤️"}})
    );
    assert_eq!(guest.data(NEW).await["total"], 0);
    Ok(())
}

#[tokio::test]
async fn reactions_validate_origin_identity_path_and_exact_text() -> anyhow::Result<()> {
    let (_, owner, reader) = site().await?;
    let guest = owner.visitor();
    let emoji = json!({"emoji":"👍"});
    for (path, unauthorized, invalid) in [
        (OLD, "UNAUTHORIZED", "VALIDATION_ERROR"),
        (NEW, "LOGIN_REQUIRED", "VALIDATION_FAILED"),
    ] {
        let remove = format!("{path}/{HEART}");
        assert_eq!(
            value(guest.post(path, &emoji, S::UNAUTHORIZED).await)["error_code"],
            unauthorized
        );
        assert_eq!(
            call(&guest, Method::DELETE, &remove, S::UNAUTHORIZED).await["error_code"],
            unauthorized
        );
        reader
            .request(Method::POST, path, None, Some(&emoji), S::FORBIDDEN)
            .await;
        reader
            .request(Method::DELETE, &remove, None, None, S::FORBIDDEN)
            .await;
        for payload in [
            json!({}),
            json!({"emoji":null}),
            json!({"emoji":2}),
            json!({"emoji":""}),
            json!({"emoji":"👍".repeat(21)}),
            json!({"emoji":"👍","user_id":1}),
            json!({"emoji":"<tag>"}),
        ] {
            assert_eq!(
                value(reader.post(path, &payload, S::UNPROCESSABLE_ENTITY).await)["error_code"],
                invalid
            );
        }
        for raw in ["bad", "%FF", "9223372036854775808"] {
            let broken = path.replace("/1/", &format!("/{raw}/"));
            assert_eq!(
                call(&guest, Method::GET, &broken, S::UNPROCESSABLE_ENTITY).await["error_code"],
                invalid
            );
            reader.post(&broken, &emoji, S::UNPROCESSABLE_ENTITY).await;
            call(
                &reader,
                Method::DELETE,
                &format!("{broken}/{HEART}"),
                S::UNPROCESSABLE_ENTITY,
            )
            .await;
        }
        for raw in ["0", "-1", "999"] {
            let absent = path.replace("/1/", &format!("/{raw}/"));
            call(&guest, Method::GET, &absent, S::NOT_FOUND).await;
            reader.post(&absent, &emoji, S::NOT_FOUND).await;
        }
    }
    assert_eq!(guest.data(NEW).await["total"], 0);
    for label in [
        "❤️",
        "❤",
        "👨‍👩‍👧",
        "different",
        "👍👍👍👍👍👍👍👍👍👍👍👍👍👍👍👍👍👍👍👍",
    ] {
        reader.post(OLD, &json!({"emoji":label}), S::CREATED).await;
    }
    assert_eq!(guest.data(NEW).await["total"], 5);
    Ok(())
}

#[tokio::test]
async fn reactions_allow_only_personal_retraction_after_loss_of_post_access() -> anyhow::Result<()>
{
    let (db, owner, reader) = site().await?;
    let guest = owner.visitor();
    let reply = "/api/comments/2/reactions";
    let input = json!({"emoji":"❤️"});
    call(&owner, Method::POST, "/api/admin/comments/1/reject", S::OK).await;
    for path in [OLD, reply] {
        reader.post(path, &input, S::CREATED).await;
        assert_eq!(call(&guest, Method::GET, path, S::OK).await["total"], 1);
    }
    db.withdraw("note", "base", None).await?;
    for path in [OLD, reply] {
        for c in [&guest, &reader] {
            assert_eq!(
                call(c, Method::GET, path, S::NOT_FOUND).await["error_code"],
                "NOT_FOUND"
            );
        }
        reader.post(path, &input, S::NOT_FOUND).await;
        let remove = format!("{path}/{HEART}");
        call(&owner, Method::DELETE, &remove, S::NOT_FOUND).await;
        call(&reader, Method::DELETE, &remove, S::OK).await;
        assert_eq!(call(&owner, Method::GET, path, S::OK).await["total"], 0);
    }
    Ok(())
}

#[tokio::test]
async fn reactions_render_only_the_selected_panel_and_keep_thread_and_identity()
-> anyhow::Result<()> {
    let (_, owner, reader) = site().await?;
    let guest = owner.visitor();
    owner
        .post(OLD, &json!({"emoji":"A & \"B\""}), S::CREATED)
        .await;
    for (prefix, label) in [
        ("", "表情反应"),
        ("/en", "Reactions"),
        ("/ja", "リアクション"),
        ("/zh_Hant", "表情反應"),
    ] {
        let path = format!("{prefix}/comments/note");
        let closed = reader.get(&path, S::OK).await;
        assert!(closed.contains("reactions=2#reactions-2"));
        assert!(!closed.contains("class=\"reaction-panel\""));
        let open = guest.get(&format!("{path}?reactions=1"), S::OK).await;
        assert!(open.contains(label) && open.contains("A &amp;"));
        assert!(!open.contains("name=\"emoji\""));
        assert!(
            !guest
                .get(&format!("{path}?reactions=99"), S::OK)
                .await
                .contains("class=\"reaction-panel\"")
        );
        let thread = format!("{path}?thread=1&reactions=2");
        let page = reader.get(&thread, S::OK).await;
        assert_eq!(page.matches("class=\"reaction-panel\"").count(), 1);
        assert_eq!(page.matches("name=\"emoji\"").count(), 6);
        let stamp = page
            .split_once("name=\"confirm\" value=\"")
            .unwrap()
            .1
            .split('"')
            .next()
            .unwrap();
        let action = format!("{path}/reactions");
        let mut form = [
            ("id", "2"),
            ("page", "1"),
            ("thread", "1"),
            ("confirm", stamp),
            ("emoji", "❤️"),
            ("action", "add"),
        ];
        owner.submit(&action, &form, S::CONFLICT).await;
        for _ in 0..2 {
            let r = reader.submit(&action, &form, S::SEE_OTHER).await;
            assert_eq!(r.headers[header::LOCATION], format!("{thread}#reactions-2"));
        }
        let active = reader.get(&thread, S::OK).await;
        assert_eq!(active.matches("aria-pressed=\"true\"").count(), 1);
        assert!(
            !guest
                .get(&thread, S::OK)
                .await
                .contains("aria-pressed=\"true\"")
        );
        form[5] = ("action", "remove");
        reader.submit(&action, &form, S::SEE_OTHER).await;
        reader.submit(&action, &form, S::NOT_FOUND).await;
        assert!(
            !reader
                .get(&thread, S::OK)
                .await
                .contains("aria-pressed=\"true\"")
        );
    }
    Ok(())
}
