use super::*;

const ROTATE: &str = "/api/users/refresh";
const DELETE_ME: &str = "/api/users/me";

fn anonymous(client: &Client) -> Client {
    Client {
        app: client.app.clone(),
        cookie: None,
    }
}

fn signed(client: &Client, headers: &HeaderMap) -> Client {
    let cookie = headers[header::SET_COOKIE].to_str().unwrap();
    assert!(cookie.contains("HttpOnly; SameSite=Lax; Max-Age=43200"));
    Client {
        app: client.app.clone(),
        cookie: Some(cookie.split_once(';').unwrap().0.to_owned()),
    }
}

async fn raw(
    client: &Client,
    method: Method,
    path: &str,
    input: &Value,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ORIGIN, ORIGIN);
    if let Some(cookie) = &client.cookie {
        request = request.header(header::COOKIE, cookie);
    }
    client
        .app
        .clone()
        .oneshot(request.body(Body::from(input.to_string())).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn rotation_is_atomic_and_logout_ends_the_new_session() {
    let owner = Client::installed_owner().await;
    let empty = json!({});
    anonymous(&owner)
        .post(ROTATE, &empty, S::UNAUTHORIZED)
        .await;
    owner
        .request(Method::POST, ROTATE, None, Some(&empty), S::FORBIDDEN)
        .await;
    owner
        .post(
            ROTATE,
            &json!({"refresh_token":fresh()}),
            S::UNPROCESSABLE_ENTITY,
        )
        .await;
    let (a, b) = tokio::join!(
        raw(&owner, Method::POST, ROTATE, &empty),
        raw(&owner, Method::POST, "/api/v1/auth/refresh", &empty)
    );
    let (ok, revoked) = if a.status() == S::OK { (a, b) } else { (b, a) };
    assert_eq!(ok.status(), S::OK);
    assert_eq!(revoked.status(), S::UNAUTHORIZED);
    assert!(!revoked.headers().contains_key(header::SET_COOKIE));
    let next = signed(&owner, ok.headers());
    assert!(owner.cookie != next.cookie);
    let body = to_bytes(ok.into_body(), 2048).await.unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&body).unwrap(),
        json!({"success":true,"data":{"authenticated":true,"expires_in":43200}})
    );
    owner.get(ME, S::UNAUTHORIZED).await;
    owner.post(ROTATE, &empty, S::UNAUTHORIZED).await;
    next.get(ME, S::OK).await;
    next.post("/api/v1/auth/logout", &empty, S::OK).await;
    next.post(ROTATE, &empty, S::UNAUTHORIZED).await;
}

#[tokio::test]
async fn self_deactivation_requires_password_forbids_owner_and_revokes_all_devices() {
    let owner = Client::installed_owner().await;
    let (a, pw) = add(&owner, "ordinary_admin", "admin").await;
    let b = owner.login_as("ordinary_admin", &pw).await;
    let data = json!({"password":pw});
    let guest = anonymous(&owner);
    guest
        .request(
            Method::DELETE,
            DELETE_ME,
            Some(ORIGIN),
            Some(&data),
            S::UNAUTHORIZED,
        )
        .await;
    owner
        .request(
            Method::DELETE,
            DELETE_ME,
            Some(ORIGIN),
            Some(&data),
            S::FORBIDDEN,
        )
        .await;
    a.request(
        Method::DELETE,
        DELETE_ME,
        Some("http://127.0.0.1:9"),
        Some(&data),
        S::FORBIDDEN,
    )
    .await;
    let wrong = value(
        a.request(
            Method::DELETE,
            ME,
            Some(ORIGIN),
            Some(&json!({"password":fresh()})),
            S::BAD_REQUEST,
        )
        .await,
    );
    assert_eq!(wrong["error_code"], "WRONG_PASSWORD");
    a.request(
        Method::DELETE,
        DELETE_ME,
        Some(ORIGIN),
        Some(&json!({"password":pw,"id":1})),
        S::UNPROCESSABLE_ENTITY,
    )
    .await;
    let (first, second) = tokio::join!(
        raw(&a, Method::DELETE, DELETE_ME, &data),
        raw(&b, Method::DELETE, ME, &data)
    );
    let (ok, stale) = if first.status() == S::OK {
        (first, second)
    } else {
        (second, first)
    };
    assert_eq!(ok.status(), S::OK);
    assert!(matches!(stale.status(), S::UNAUTHORIZED | S::CONFLICT));
    assert!(
        ok.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    for c in [a, b] {
        c.get(ME, S::UNAUTHORIZED).await;
        c.post(ROTATE, &json!({}), S::UNAUTHORIZED).await;
    }
    guest
        .post(
            LOGIN,
            &json!({"username":"ordinary_admin","password":pw}),
            S::FORBIDDEN,
        )
        .await;
    owner.get(ME, S::OK).await;
    assert_eq!(
        owner.data("/api/v1/admin/users/2").await["is_active"],
        false
    );
}

const REGISTER: &str = "/api/users/register";

async fn form(client: &Client, path: &str, input: &str, status: S) -> Reply {
    let req = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(input.to_owned()))
        .unwrap();
    let response = client.app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), status, "POST {path}");
    let (parts, body) = response.into_parts();
    let bytes = to_bytes(body, 512 * 1024).await.unwrap();
    Reply {
        headers: parts.headers,
        body: String::from_utf8(bytes.to_vec()).unwrap(),
    }
}

fn signup(username: &str) -> Value {
    json!({"username":username,"nickname":"Test reader","email":format!("{username}@example.invalid"),"password":fresh()})
}

#[tokio::test]
async fn registration_is_subscriber_only_unique_and_obeys_live_switch() {
    let owner = Client::installed_owner().await;
    let guest = anonymous(&owner);
    let data = signup("reader");
    let mut invalid = data.clone();
    invalid["role"] = json!("admin");
    guest
        .post(REGISTER, &invalid, S::UNPROCESSABLE_ENTITY)
        .await;
    invalid = data.clone();
    invalid["password"] = json!("onlylowercase");
    let err = value(
        guest
            .post(REGISTER, &invalid, S::UNPROCESSABLE_ENTITY)
            .await,
    );
    assert_eq!(err["error_code"], "WEAK_PASSWORD");
    let (a, b) = tokio::join!(
        raw(&guest, Method::POST, REGISTER, &data),
        raw(&guest, Method::POST, "/api/v1/auth/register", &data)
    );
    let (ok, duplicate) = if a.status() == S::CREATED {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(ok.status(), S::CREATED);
    assert!(matches!(
        duplicate.status(),
        S::CONFLICT | S::UNPROCESSABLE_ENTITY
    ));
    assert!(!duplicate.headers().contains_key(header::SET_COOKIE));
    let me = signed(&guest, ok.headers()).data(ME).await;
    assert_eq!(me["role"], "subscriber");
    assert_eq!(me["nickname"], data["nickname"]);
    assert_eq!(me["email"], data["email"]);
    let duplicate = value(guest.post(REGISTER, &data, S::UNPROCESSABLE_ENTITY).await);
    assert_eq!(duplicate["error_code"], "USERNAME_EXISTS");
    let mut other = data.clone();
    other["username"] = json!("other");
    assert_eq!(
        value(guest.post(REGISTER, &other, S::UNPROCESSABLE_ENTITY).await)["error_code"],
        "EMAIL_TAKEN"
    );
    owner
        .request(
            Method::PATCH,
            "/api/settings/features",
            Some(ORIGIN),
            Some(&json!({"enable_registration":false})),
            S::OK,
        )
        .await;
    let denied = value(guest.post(REGISTER, &signup("new"), S::FORBIDDEN).await);
    assert_eq!(denied["error_code"], "REGISTRATION_DISABLED");
    assert!(
        !guest
            .get("/register", S::FORBIDDEN)
            .await
            .contains("name=\"password\"")
    );
    guest
        .request(Method::POST, REGISTER, None, Some(&data), S::FORBIDDEN)
        .await;
    owner
        .request(
            Method::PATCH,
            "/api/settings/features",
            Some(ORIGIN),
            Some(&json!({"enable_registration":true})),
            S::OK,
        )
        .await;
    guest.post(REGISTER, &signup("new"), S::CREATED).await;
}

#[tokio::test]
async fn native_signup_is_localized_and_never_refills_secrets() {
    let guest = anonymous(&Client::installed_owner().await);
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let path = format!("{prefix}/register");
        let login = guest.get(&format!("{prefix}/login"), S::OK).await;
        assert!(login.contains(&path));
        let page = guest.request(Method::GET, &path, None, None, S::OK).await;
        assert_eq!(page.headers[header::CACHE_CONTROL], "no-store, private");
        assert!(page.body.contains("noindex, follow"));
        assert!(page.body.contains(&format!("action=\"{path}\"")));
        assert!(page.body.contains("name=\"consent\""));
    }
    let pw = fresh();
    let input =
        format!("nickname=Alice&email=alice%40example.invalid&password={pw}&confirm_password={pw}");
    let failed = form(&guest, "/en/register", &input, S::UNPROCESSABLE_ENTITY).await;
    assert!(!failed.body.contains(&pw));
    assert!(failed.body.contains("Accept the terms"));
    let mismatch = form(
        &guest,
        "/en/register",
        &format!("{input}x&consent=yes"),
        S::BAD_REQUEST,
    )
    .await;
    assert!(!mismatch.body.contains(&pw));
    let success = form(
        &guest,
        "/en/register",
        &format!("{input}&consent=yes"),
        S::SEE_OTHER,
    )
    .await;
    assert_eq!(success.headers[header::LOCATION], "/en/account");
    assert_eq!(
        signed(&guest, &success.headers).data(ME).await["username"],
        "alice"
    );
}

const REQUEST: &str = "/api/users/password-reset-request";
const CONFIRM: &str = "/api/users/password-reset";

#[derive(Clone, Default)]
struct Inbox(std::sync::Arc<std::sync::Mutex<Vec<String>>>);

impl Inbox {
    fn adapter(&self, accept: bool) -> axum::Extension<rosetta::ResetDelivery> {
        let inbox = self.clone();
        axum::Extension(rosetta::ResetDelivery::new(move |address, code| {
            assert!(address.ends_with("@example.invalid"));
            assert!(code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()));
            inbox.0.lock().unwrap().push(code);
            async move { accept }
        }))
    }
    fn take(&self) -> String {
        self.0.lock().unwrap().pop().unwrap()
    }
}

async fn registered(app: &Client, name: &str) -> (Client, Value) {
    let input = signup(name);
    let response = app.post(REGISTER, &input, S::CREATED).await;
    let client = signed(app, &response.headers);
    (client, input)
}

async fn request_code(c: &Client, account: &str) -> Value {
    let resp = c
        .post(REQUEST, &json!({"email_or_username":account}), S::OK)
        .await;
    assert_eq!(resp.headers[header::CACHE_CONTROL], "no-store, private");
    let body = value(resp);
    assert_eq!(body.as_object().unwrap().len(), 2);
    assert_eq!(body["success"], true);
    assert!(body["message"].is_string());
    body
}

async fn invalid(c: &Client, input: &Value) {
    let result = value(c.post(CONFIRM, input, S::UNPROCESSABLE_ENTITY).await);
    assert_eq!(result["error_code"], "RESET_CODE_INVALID");
    assert_eq!(result["success"], false);
    assert!(result["message"].is_string());
}

async fn recovery_flow(owner: Client) {
    let inbox = Inbox::default();
    let guest = Client {
        app: owner.app.clone().layer(inbox.adapter(true)),
        cookie: None,
    };
    let (reader, registration) = registered(&guest, "reader").await;
    let other = guest
        .login_as("reader", registration["password"].as_str().unwrap())
        .await;
    let unknown = request_code(&guest, "nosuch").await;
    assert!(inbox.0.lock().unwrap().is_empty());
    assert_eq!(unknown, request_code(&guest, "reader").await);
    let old = inbox.take();
    assert_eq!(
        unknown,
        request_code(&guest, "reader@example.invalid").await
    );
    let code = inbox.take();
    assert!(old != code);
    let new = fresh();
    let mut body = json!({"token_or_email":"reader","code":old,"new_password":new});
    invalid(&guest, &body).await;
    body["code"] = json!(code);
    body["new_password"] = json!("weak");
    assert_eq!(
        value(guest.post(CONFIRM, &body, S::UNPROCESSABLE_ENTITY).await)["error_code"],
        "WEAK_PASSWORD"
    );
    body["new_password"] = json!(new);
    guest
        .request(Method::POST, CONFIRM, None, Some(&body), S::FORBIDDEN)
        .await;
    let (a, b) = tokio::join!(
        raw(&reader, Method::POST, CONFIRM, &body),
        raw(&other, Method::POST, "/api/v1/auth/password-reset", &body)
    );
    let (ok, spent) = if a.status() == S::OK { (a, b) } else { (b, a) };
    assert_eq!(ok.status(), S::OK);
    assert!(
        ok.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("Max-Age=0")
    );
    assert_eq!(spent.status(), S::UNPROCESSABLE_ENTITY);
    invalid(&guest, &body).await;
    for c in [&reader, &other] {
        c.get(ME, S::UNAUTHORIZED).await;
        c.post(ROTATE, &json!({}), S::UNAUTHORIZED).await;
    }
    owner.get(ME, S::OK).await;
    guest
        .post(
            LOGIN,
            &json!({"username":"reader","password":registration["password"]}),
            S::UNAUTHORIZED,
        )
        .await;
    guest.login_as("reader", &new).await.get(ME, S::OK).await;
}

#[tokio::test]
async fn recovery_is_one_time_and_revokes_every_reader_session() {
    recovery_flow(Client::installed_owner().await).await;
}

#[tokio::test]
async fn undelivered_codes_five_guesses_or_password_change_end_recovery() {
    let owner = Client::installed_owner().await;
    let anonymous = anonymous(&owner);
    let (reader, registration) = registered(&anonymous, "reader").await;
    let inbox = Inbox::default();
    let with = |accept| Client {
        app: owner.app.clone().layer(inbox.adapter(accept)),
        cookie: None,
    };
    let failed = with(false);
    let guest = with(true);
    let expected = request_code(&anonymous, "reader").await;
    assert_eq!(request_code(&failed, "reader").await, expected);
    let mut body = json!({"token_or_email":"reader@example.invalid","code":inbox.take(),"new_password":fresh()});
    invalid(&guest, &body).await;
    request_code(&guest, "reader").await;
    let code = inbox.take();
    body["code"] = json!(if code == "000000" { "111111" } else { "000000" });
    for _ in 0..5 {
        invalid(&guest, &body).await;
    }
    body["code"] = json!(code);
    invalid(&guest, &body).await;
    request_code(&guest, "reader").await;
    body["code"] = json!(inbox.take());
    body["new_password"] = registration["password"].clone();
    assert_eq!(
        value(guest.post(CONFIRM, &body, S::UNPROCESSABLE_ENTITY).await)["error_code"],
        "PASSWORD_UNCHANGED"
    );
    invalid(&guest, &body).await;
    request_code(&guest, "reader").await;
    body["code"] = json!(inbox.take());
    reader
        .post(
            PASSWORD,
            &json!({"old_password":registration["password"],"new_password":fresh()}),
            S::OK,
        )
        .await;
    invalid(&guest, &body).await;
    guest
        .request(
            Method::POST,
            REQUEST,
            None,
            Some(&json!({"email_or_username":"reader"})),
            S::FORBIDDEN,
        )
        .await;
}

#[tokio::test]
async fn native_reset_is_two_steps_and_does_not_echo_codes_or_passwords() {
    let inbox = Inbox::default();
    let owner = Client::installed_owner().await;
    let guest = Client {
        app: owner.app.clone().layer(inbox.adapter(true)),
        cookie: None,
    };
    let (reader, _) = registered(&guest, "reader").await;
    for prefix in ["", "/en", "/ja", "/zh_Hant"] {
        let path = format!("{prefix}/forgot-password");
        assert!(
            guest
                .get(&format!("{prefix}/login"), S::OK)
                .await
                .contains(&path)
        );
        let page = guest.get(&path, S::OK).await;
        assert!(page.contains("noindex, follow") && !page.contains("name=\"code\""));
        let step = form(&guest, &path, "email_or_username=reader", S::OK).await;
        assert_eq!(step.headers[header::CACHE_CONTROL], "no-store, private");
        assert!(
            step.body.contains("one-time-code") && step.body.contains(&format!("{path}/confirm"))
        );
        assert!(step.body.contains("value=\"reader\""));
        let code = inbox.take();
        assert!(!step.body.contains(&code));
        if prefix != "/en" {
            continue;
        }
        let pw = fresh();
        let body =
            format!("token_or_email=reader&code={code}&new_password={pw}&confirm_password={pw}");
        let bad = form(
            &guest,
            "/en/forgot-password/confirm",
            &format!("{body}x"),
            S::BAD_REQUEST,
        )
        .await;
        assert!(bad.body.contains("do not match"));
        assert!(!bad.body.contains(&code) && !bad.body.contains(&pw));
        let done = form(&guest, "/en/forgot-password/confirm", &body, S::OK).await;
        assert!(done.body.contains("Sign in again") && !done.body.contains("name=\"code\""));
        reader.get(ME, S::UNAUTHORIZED).await;
        guest.login_as("reader", &pw).await;
    }
}

#[tokio::test]
async fn https_cookie_and_public_throttling() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let origin = "https://127.0.0.1:8187";
    let app = rosetta::app(db, origin).await.unwrap();
    let guest = Client { app, cookie: None };
    let setup = json!({"site_name":"Test","username":"owner","password":fresh()});
    guest
        .request(
            Method::POST,
            "/api/v1/setup",
            Some(origin),
            Some(&setup),
            S::CREATED,
        )
        .await;
    let reply = guest
        .request(
            Method::POST,
            REGISTER,
            Some(origin),
            Some(&signup("reader")),
            S::CREATED,
        )
        .await;
    assert!(
        reply.headers[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("; Secure")
    );
    let client = signed(&guest, &reply.headers);
    let refreshed = client
        .request(Method::POST, ROTATE, Some(origin), None, S::OK)
        .await;
    assert!(
        refreshed.headers[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .contains("; Secure")
    );
    for i in 0..13 {
        let status = if i == 12 { S::TOO_MANY_REQUESTS } else { S::OK };
        let body = value(
            guest
                .request(
                    Method::POST,
                    REQUEST,
                    Some(origin),
                    Some(&json!({"email_or_username":format!("acct{i}")})),
                    status,
                )
                .await,
        );
        if i == 12 {
            assert_eq!(body["error_code"], "RATE_LIMITED");
        }
    }
}

#[tokio::test]
async fn live_loopback_rejects_wrong_origin_and_issues_private_cookie() {
    use std::io::{Read, Write};
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let origin = format!("http://{address}");
    let app = rosetta::app(db, &origin).await.unwrap();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap()
    });
    tokio::task::spawn_blocking(move || {
        let send=|path:&str,site:&str,payload:Value| {
            let mut stream=std::net::TcpStream::connect(address).unwrap();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
            let body=payload.to_string();
            write!(stream,"POST {path} HTTP/1.1\r\nHost: {address}\r\nOrigin: {site}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
            let mut result=String::new();
            stream.read_to_string(&mut result).unwrap();
            result
        };
        let setup=json!({"site_name":"Test","username":"owner","password":fresh()});
        assert!(send("/api/v1/setup",&origin,setup).starts_with("HTTP/1.1 201"));
        assert!(send(REGISTER,"http://127.0.0.1:1",signup("reader")).starts_with("HTTP/1.1 403"));
        let success=send(REGISTER,&origin,signup("reader"));
        assert!(success.starts_with("HTTP/1.1 201"));
        assert!(success.contains("HttpOnly; SameSite=Lax") && success.contains("no-store, private"));
    }).await.unwrap();
    server.abort();
}

#[tokio::test]
#[ignore = "requires a disposable v61 PostgreSQL cluster on loopback"]
async fn postgres_recovery_and_deactivation() -> anyhow::Result<()> {
    use sqlx::{Connection, PgConnection};
    let port = std::env::var("ROSETTA_V61_PG_PORT")?.parse::<u16>()?;
    let root = format!("postgres://v61_synthetic@127.0.0.1:{port}");
    let mut admin = PgConnection::connect(&format!("{root}/postgres?sslmode=disable")).await?;
    let name = format!("v61_{:032x}", rand::random::<u128>());
    sqlx::query(&format!("CREATE DATABASE {name}"))
        .execute(&mut admin)
        .await?;
    let db = Database::connect(&format!("{root}/{name}?sslmode=disable")).await?;
    let owner = Client::install_on(db).await;
    let guest = anonymous(&owner);
    let (user, signup) = registered(&guest, "reader_pg").await;
    guest.post(REGISTER, &signup, S::UNPROCESSABLE_ENTITY).await;
    let rotated = user.post(ROTATE, &json!({}), S::OK).await;
    signed(&user, &rotated.headers)
        .request(
            Method::DELETE,
            DELETE_ME,
            Some(ORIGIN),
            Some(&json!({"password":signup["password"]})),
            S::OK,
        )
        .await;
    guest
        .post(
            LOGIN,
            &json!({"username":"reader_pg","password":signup["password"]}),
            S::FORBIDDEN,
        )
        .await;
    recovery_flow(owner).await;
    sqlx::query(&format!("DROP DATABASE {name} WITH (FORCE)"))
        .execute(&mut admin)
        .await?;
    Ok(())
}
