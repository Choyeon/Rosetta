use super::*;

const LEGACY: &str = "/api/admin/titles";
const LIST: &str = "/api/v1/admin/titles";
const HOLDER: &str = "/api/v1/admin/users/2/title";
const OLD_HOLDER: &str = "/api/admin/users/2/title";
const PAGE: &str = "/admin/users/titles";

#[tokio::test]
async fn only_staff_manage_titles_and_the_origin_is_checked() {
    let owner = Client::installed_owner().await;
    let guest = Client {
        app: owner.app.clone(),
        cookie: None,
    };
    let (member, _) = add(&owner, "reader", "subscriber").await;
    for root in [LEGACY, LIST] {
        for (method, path) in [
            (Method::GET, root.to_owned()),
            (Method::POST, root.to_owned()),
            (Method::GET, format!("{root}/1")),
            (Method::PATCH, format!("{root}/1")),
            (Method::PUT, format!("{root}/1")),
            (Method::DELETE, format!("{root}/1")),
            (Method::POST, format!("{root}/assign")),
            (Method::DELETE, HOLDER.into()),
        ] {
            guest
                .request(method.clone(), &path, Some(ORIGIN), None, S::UNAUTHORIZED)
                .await;
            member
                .request(method.clone(), &path, Some(ORIGIN), None, S::FORBIDDEN)
                .await;
            if method != Method::GET {
                owner.request(method, &path, None, None, S::FORBIDDEN).await;
            }
        }
    }
    for path in [OLD_HOLDER, HOLDER] {
        guest.get(path, S::UNAUTHORIZED).await;
        member
            .request(Method::DELETE, path, Some(ORIGIN), None, S::FORBIDDEN)
            .await;
    }
    assert_eq!(member.data(HOLDER).await, json!({"user_id":2,"title":null}));
    assert_eq!(owner.data(HOLDER).await["version"], 0);
    assert_eq!(
        member
            .request(Method::GET, PAGE, None, None, S::SEE_OTHER)
            .await
            .headers[header::LOCATION],
        "/account"
    );
    assert_eq!(
        guest
            .request(
                Method::GET,
                "/ja/admin/users/titles",
                None,
                None,
                S::SEE_OTHER
            )
            .await
            .headers[header::LOCATION],
        "/ja/login"
    );
}

#[tokio::test]
async fn multilingual_validation_exact_uniqueness_and_partial_edits() {
    let c = Client::installed_owner().await;
    let t=value(c.post(LEGACY,&json!({"name":{"ja":"  銀賞  ","en":"Silver"},"icon":"star","description":{"zh_Hant":"得獎者"}}),S::OK).await);
    assert_eq!(t.as_object().unwrap().len(), 7);
    assert_eq!(
        t["name"],
        json!({"zh":"","en":"Silver","ja":"銀賞","zh_Hant":""})
    );
    assert_eq!(t["description"]["en"], "");
    assert_eq!(t["users_count"], 0);
    assert_eq!(t["color"], "#3B82F6");
    let old = format!("{LEGACY}/1");
    let path = format!("{LIST}/1");
    for bad in [
        json!({"name":null}),
        json!({"name":{"en":" "}}),
        json!({"color":null}),
        json!({"icon":"<svg>"}),
        json!({"icon":"x>"}),
        json!({"icon":"X".repeat(51)}),
        json!({"icon":"line\nbreak"}),
        json!({"name":{"en":"<em>"}}),
        json!({"name":{"fr":"test"}}),
        json!({"description":{"ja":"bad>"}}),
        json!({"description":{"zh":"水".repeat(501)}}),
        json!({"color":"red"}),
        json!({"color":"#fff00"}),
        json!({"color":"#abc;display:none"}),
        json!({"users_count":3}),
        json!({"name":{"en":"x".repeat(51)}}),
    ] {
        c.put(&old, &bad, S::UNPROCESSABLE_ENTITY).await;
        let mut create = json!({"name":{"zh":"未写入"}});
        create
            .as_object_mut()
            .unwrap()
            .extend(bad.as_object().unwrap().clone());
        c.post(LIST, &create, S::UNPROCESSABLE_ENTITY).await;
    }
    assert_eq!(
        value(c.request(Method::GET, &old, None, None, S::OK).await),
        t
    );
    assert_eq!(c.data(LIST).await.as_array().unwrap().len(), 1);
    c.post(LEGACY, &json!({"name":{"zh":"silVER"}}), S::BAD_REQUEST)
        .await;
    c.post(LIST, &json!({"name":{"zh":"Silver Pro"}}), S::CREATED)
        .await;
    let conflict = c
        .put(
            &format!("{LIST}/2"),
            &json!({"name":{"zh":"銀賞"},"version":1}),
            S::BAD_REQUEST,
        )
        .await;
    assert_eq!(value(conflict)["error_code"], "TITLE_NAME_TAKEN");
    c.put(&path, &json!({"icon":null}), S::UNPROCESSABLE_ENTITY)
        .await;
    let updated = value(
        c.request(
            Method::PATCH,
            &path,
            Some(ORIGIN),
            Some(&json!({"version":1,"icon":null,"color":"#FfF0"})),
            S::OK,
        )
        .await,
    );
    assert!(updated["data"]["icon"].is_null());
    assert_eq!(updated["data"]["description"], t["description"]);
    c.put(&path, &json!({"version":1,"color":"#fff"}), S::CONFLICT)
        .await;
    c.request(
        Method::DELETE,
        &path,
        Some(ORIGIN),
        None,
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    c.request(
        Method::DELETE,
        &path,
        Some(ORIGIN),
        Some(&json!({"version":1})),
        S::CONFLICT,
    )
    .await;
    c.request(
        Method::PATCH,
        &old,
        Some(ORIGIN),
        Some(&json!({"color":"#aaa","icon":"🏆","description":null})),
        S::OK,
    )
    .await;
    let cleared = c.data(&path).await;
    assert!(cleared["description"].is_null());
    assert_eq!(cleared["icon"], "🏆");
    assert_eq!(cleared["name"], t["name"]);
    let gone = c
        .request(Method::DELETE, &old, Some(ORIGIN), None, S::NO_CONTENT)
        .await;
    assert!(gone.body.is_empty());
    c.get(&path, S::NOT_FOUND).await;
}

#[tokio::test]
async fn grants_hidden_profiles_replacement_and_delete_are_live() {
    let owner = Client::installed_owner().await;
    let guest = Client {
        app: owner.app.clone(),
        cookie: None,
    };
    let (m, _) = add(&owner, "Mika", "author").await;
    let (staff, _) = add(&owner, "staff", "admin").await;
    let (reader, _) = add(&owner, "reader", "subscriber").await;
    let name = json!({"zh":"策展人","en":"Arts & Culture","ja":"学芸員","zh_Hant":"策展師"});
    let created = value(
        staff
            .post(
                LIST,
                &json!({"name":name,"icon":"crown","color":"#12345678"}),
                S::CREATED,
            )
            .await,
    );
    assert_eq!(created["data"]["version"], 1);
    let grant = format!("{LIST}/assign");
    let legacy = format!("{LEGACY}/assign");
    let badge = json!({"id":1,"name":name,"color":"#12345678","icon":"crown","description":null});
    let before = m.data(ME).await;
    staff
        .post(
            &grant,
            &json!({"user_id":2,"title_id":1}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    staff
        .post(&legacy, &json!({"user_id":200,"title_id":1}), S::NOT_FOUND)
        .await;
    staff
        .post(&legacy, &json!({"user_id":2,"title_id":200}), S::NOT_FOUND)
        .await;
    let g = json!({"user_id":2,"title_id":1,"version":0,"title_version":1});
    assert_eq!(
        value(staff.post(&grant, &g, S::OK).await)["data"]["version"],
        1
    );
    staff.post(&grant, &g, S::CONFLICT).await;
    assert_eq!(
        reader.data(HOLDER).await,
        json!({"user_id":2,"title":badge})
    );
    assert_eq!(
        value(
            owner
                .request(Method::GET, "/api/admin/users/2", None, None, S::OK)
                .await
        )["title_id"],
        1
    );
    assert_eq!(m.data(ME).await["title_id"], 1);
    assert_eq!(staff.data(LIST).await[0]["users_count"], 1);
    for (prefix, text) in [
        ("", "策展人"),
        ("/en", "Arts &amp; Culture"),
        ("/ja", "学芸員"),
        ("/zh_Hant", "策展師"),
    ] {
        let html = guest.get(&format!("{prefix}/authors/Mika"), S::OK).await;
        assert!(html.contains(text) && html.contains("👑") && html.contains("#12345678"));
    }
    let prefs = "/api/v1/users/me/preferences";
    m.put(prefs, &json!({"version":0,"public_profile":false}), S::OK)
        .await;
    for path in [
        "/api/users/username/Mika",
        "/api/v1/users/2",
        OLD_HOLDER,
        HOLDER,
    ] {
        for c in [&staff, &m] {
            let reply = c.request(Method::GET, path, None, None, S::OK).await;
            assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store, private");
            let obj = value(reply);
            assert_eq!(obj.get("data").unwrap_or(&obj)["title"], badge);
        }
        assert!(!reader.get(path, S::NOT_FOUND).await.contains("策展人"));
    }
    for path in [
        "/authors/Mika",
        "/api/users/2",
        "/api/v1/users/username/Mika",
    ] {
        assert!(!guest.get(path, S::NOT_FOUND).await.contains("策展人"));
    }
    staff.get("/authors/Mika?public=true", S::NOT_FOUND).await;
    staff
        .put(
            &format!("{LEGACY}/1"),
            &json!({"name":{"en":"New badge"}}),
            S::OK,
        )
        .await;
    m.put(prefs, &json!({"version":1,"public_profile":true}), S::OK)
        .await;
    assert!(
        guest
            .get("/ja/authors/Mika", S::OK)
            .await
            .contains("New badge")
    );
    staff
        .request(
            Method::DELETE,
            HOLDER,
            Some(ORIGIN),
            Some(&json!({"version":0})),
            S::CONFLICT,
        )
        .await;
    staff
        .request(
            Method::DELETE,
            HOLDER,
            Some(ORIGIN),
            Some(&json!({"version":1})),
            S::OK,
        )
        .await;
    assert!(guest.data("/api/v1/users/2").await["title"].is_null());
    staff
        .post(LEGACY, &json!({"name":{"zh":"其他"}}), S::OK)
        .await;
    for id in [2, 3] {
        staff
            .post(&legacy, &json!({"user_id":id,"title_id":1}), S::OK)
            .await;
        staff
            .post(&legacy, &json!({"user_id":id,"title_id":2}), S::OK)
            .await;
    }
    assert_eq!(staff.data(LIST).await[0]["users_count"], 2);
    assert_eq!(staff.data(LIST).await[1]["users_count"], 0);
    let path = format!("{LIST}/2");
    staff
        .request(
            Method::DELETE,
            &path,
            Some(ORIGIN),
            Some(&json!({"version":1})),
            S::CONFLICT,
        )
        .await;
    staff
        .request(
            Method::DELETE,
            &path,
            Some(ORIGIN),
            Some(&json!({"version":3})),
            S::OK,
        )
        .await;
    for id in [2, 3] {
        assert!(guest.data(&format!("/api/v1/users/{id}")).await["title"].is_null());
    }
    assert_eq!(staff.data(HOLDER).await["version"], 5);
    staff.delete(OLD_HOLDER).await;
    assert_eq!(m.data(ME).await, before);
}

#[tokio::test]
async fn directory_joins_titles_only_for_listed_authors() {
    let owner = Client::installed_owner().await;
    let visitor = owner.visitor();
    post_as(&owner, "by-owner").await;
    owner
        .post(LEGACY, &json!({"name":{"en":"First badge"}}), S::OK)
        .await;
    owner
        .post(
            &format!("{LEGACY}/assign"),
            &json!({"user_id":1,"title_id":1}),
            S::OK,
        )
        .await;
    let badge = visitor.data("/api/v1/users/1").await["title"].clone();
    assert_eq!(badge.as_object().unwrap().len(), 5);
    assert_eq!(
        visitor.data("/api/v1/users/authors").await["items"][0]["title"],
        badge
    );
    assert!(visitor.get("/authors", S::OK).await.contains("First badge"));
    owner
        .put(
            "/api/users/me/preferences",
            &json!({"public_profile":false}),
            S::OK,
        )
        .await;
    for c in [&owner, &visitor] {
        assert_eq!(c.data("/api/v1/users/authors").await["total"], 0);
        for path in [
            "/authors",
            "/api/users/authors",
            "/rss.xml",
            "/posts/by-owner",
        ] {
            assert!(!c.get(path, S::OK).await.contains("First badge"));
        }
    }
}

#[tokio::test]
async fn native_title_forms_check_stale_edits_and_require_delete_confirmation() {
    let owner = Client::installed_owner().await;
    let (staff, _) = add(&owner, "chief", "admin").await;
    let input = [
        ("name_en", "Journalist"),
        ("name_zh", ""),
        ("name_ja", ""),
        ("name_zh_hant", ""),
        ("description_en", ""),
        ("description_zh", ""),
        ("description_ja", ""),
        ("description_zh_hant", ""),
        ("icon", "star"),
        ("color", ""),
    ];
    let created = staff.submit(PAGE, &input, S::SEE_OTHER).await;
    assert_eq!(
        created.headers[header::LOCATION],
        "/admin/users/titles#title-1"
    );
    let mut edit = input.to_vec();
    edit.push(("version", "1"));
    let target = "/admin/users/2/title";
    staff
        .submit(target, &[("version", "0"), ("choice", "1:1")], S::SEE_OTHER)
        .await;
    staff
        .submit(target, &[("version", "0"), ("choice", "none")], S::CONFLICT)
        .await;
    assert!(
        staff
            .submit("/en/admin/users/titles/1", &edit, S::CONFLICT)
            .await
            .body
            .contains("holders changed")
    );
    let delete = "/admin/users/titles/1/delete";
    staff
        .submit(delete, &[("version", "2")], S::UNPROCESSABLE_ENTITY)
        .await;
    staff
        .submit(
            delete,
            &[("version", "1"), ("confirm", "delete")],
            S::CONFLICT,
        )
        .await;
    assert_eq!(staff.data(HOLDER).await["title"]["id"], 1);
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let list = staff.get(&format!("{prefix}{PAGE}"), S::OK).await;
        assert!(list.contains(&format!("{prefix}{delete}")) && list.contains("Journalist"));
        let select = staff.get(&format!("{prefix}{target}"), S::OK).await;
        assert!(select.contains("1:2") && select.contains("noindex, follow"));
    }
    staff
        .submit(
            delete,
            &[("version", "2"), ("confirm", "delete")],
            S::SEE_OTHER,
        )
        .await;
    assert!(staff.data(HOLDER).await["title"].is_null());
}
