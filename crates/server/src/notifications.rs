//! Private inbox. Both API versions and the native form use the same scoped writes.
use super::*;
use axum::extract::{OriginalUri, rejection::FormRejection};
use rosetta_database::notifications::Action;
use rosetta_web::{NOTIFICATIONS, notifications_path};
use serde_json::Value;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/", get(list).delete(bulk))
        .route("/stats", get(stats))
        .route("/read-all", post(bulk))
        .route("/{notification_id}/read", post(single))
        .route("/{notification_id}", axum::routing::delete(single))
}

#[derive(Clone, Copy)]
struct Api {
    legacy: bool,
    lang: Lang,
}

impl Api {
    fn new(uri: OriginalUri, query: &[(String, String)], headers: &HeaderMap) -> Self {
        Self {
            legacy: uri.0.path().starts_with("/api/notifications"),
            lang: public::query_language(query, headers),
        }
    }

    fn error(self, error: Failure) -> Response {
        history::error(error, self.legacy, self.lang)
    }

    fn success(self, data: impl Serialize) -> Response {
        if self.legacy {
            Json(data).into_response()
        } else {
            ok(data).into_response()
        }
    }

    async fn write(
        self,
        s: &Service,
        headers: &HeaderMap,
        action: std::result::Result<Action, Value>,
    ) -> Response {
        let _guard = s.writes.lock().await;
        let reader = match s.current(headers).await {
            Ok(reader) => reader,
            Err(error) => return self.error(error),
        };
        let action = match action {
            Ok(action) => action,
            Err(e) => return legacy_read::invalid_parameters(self.legacy, self.lang, vec![e]),
        };
        match change(s, &reader, action).await {
            Ok(n) => self.success(json!({"success":true,"message":message(self.lang,action,n)})),
            Err(error) => self.error(error),
        }
    }
}

fn flag(query: &[(String, String)], key: &str, lang: Lang) -> std::result::Result<bool, Value> {
    let Some((_, raw)) = query.iter().rev().find(|(name, _)| name == key) else {
        return Ok(false);
    };
    match raw.to_ascii_lowercase().as_str() {
        "true" | "1" | "on" | "yes" | "y" | "t" => Ok(true),
        "false" | "0" | "off" | "no" | "n" | "f" => Ok(false),
        _ => Err(json!({
            "field":format!("query.{key}"),"type":"bool_parsing",
            "message":lang.text("请输入布尔值。","Input should be a valid boolean","真偽値を指定してください。","請輸入布林值。")
        })),
    }
}

async fn list(
    State(s): State<App>,
    uri: OriginalUri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let api = Api::new(uri, &query, &headers);
    let reader = match s.current(&headers).await {
        Ok(reader) => reader,
        Err(error) => return api.error(error),
    };
    let window = legacy_read::account_window(&query, api.lang);
    let filter = flag(&query, "unread_only", api.lang);
    let (page, size, unread_only) = match (window, filter) {
        (Ok((page, size)), Ok(unread_only)) => (page, size, unread_only),
        (window, filter) => {
            let mut errors = window.err().unwrap_or_default();
            errors.extend(filter.err());
            return legacy_read::invalid_parameters(api.legacy, api.lang, errors);
        }
    };
    match s.db.notifications(&reader, page, size, unread_only).await {
        Ok(inbox) => api.success(inbox),
        Err(error) => api.error(error.into()),
    }
}

async fn stats(
    State(s): State<App>,
    uri: OriginalUri,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let api = Api::new(uri, &query, &headers);
    let reader = match s.current(&headers).await {
        Ok(reader) => reader,
        Err(error) => return api.error(error),
    };
    match s.db.notification_stats(&reader).await {
        Ok(data) => api.success(data),
        Err(error) => api.error(error.into()),
    }
}

async fn single(
    State(s): State<App>,
    uri: OriginalUri,
    method: Method,
    path: by_id::IdPath,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let api = Api::new(uri, &query, &headers);
    let action = path
        .ok()
        .and_then(|Path(raw)| legacy_read::integer(&raw))
        .map(|id| if method == Method::POST { Action::Read(id) } else { Action::Delete(id) })
        .ok_or_else(|| json!({
            "field":"path.notification_id","type":"int_parsing",
            "message":api.lang.text("请输入整数。","Input should be a valid integer","整数を入力してください。","請輸入整數。")
        }));
    api.write(&s, &headers, action).await
}

async fn bulk(
    State(s): State<App>,
    uri: OriginalUri,
    method: Method,
    Query(query): Query<Vec<(String, String)>>,
    headers: HeaderMap,
) -> Response {
    let api = Api::new(uri, &query, &headers);
    let action = if method == Method::POST {
        Ok(Action::ReadAll)
    } else {
        flag(&query, "read_only", api.lang).map(|read_only| Action::Clear { read_only })
    };
    api.write(&s, &headers, action).await
}

async fn change(s: &Service, reader: &User, action: Action) -> Result<u64> {
    s.db.change_notifications(reader, action)
        .await?
        .ok_or(Failure::NotificationMissing)
}

fn message(l: Lang, action: Action, count: u64) -> String {
    match action {
        Action::Read(_) => l.text(
            "已标记为已读",
            "Marked as read",
            "既読にしました",
            "已標記為已讀",
        ),
        Action::ReadAll => l.text(
            "已全部标记为已读",
            "All marked as read",
            "すべて既読にしました",
            "已全部標記為已讀",
        ),
        Action::Delete(_) => l.text(
            "通知已删除",
            "Notification deleted",
            "通知を削除しました",
            "通知已刪除",
        ),
        Action::Clear { .. } if count == 0 => l.text(
            "没有可清空的通知",
            "No notifications to clear",
            "削除する通知はありません",
            "沒有可清除的通知",
        ),
        Action::Clear { .. } => {
            return match l {
                Lang::Zh => format!("已清空 {count} 条通知"),
                Lang::En => format!(
                    "Cleared {count} notification{}",
                    if count == 1 { "" } else { "s" }
                ),
                Lang::Ja => format!("通知を {count} 件削除しました"),
                Lang::Hant => format!("已清除 {count} 則通知"),
            };
        }
    }
    .to_owned()
}

fn confirmation(reader: &User, confirmed: bool) -> String {
    // A list form alone cannot clear anything by adding confirmed=true.
    let scope = if confirmed {
        "/account/notifications#clear-read"
    } else {
        NOTIFICATIONS
    };
    history::edition(reader.id, scope, reader.session_version)
}

pub(super) async fn page(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    Extension(reader): Extension<User>,
    Query(query): Query<Vec<(String, String)>>,
) -> Response {
    let (Ok(page), Ok(unread_only)) = (
        legacy_read::parameter(&query, "page", 1, u32::MAX.into(), lang),
        flag(&query, "unread_only", lang),
    ) else {
        return (
            Status::UNPROCESSABLE_ENTITY,
            Html(
                s.page(lang)
                    .notification_error(NOTIFICATIONS, Some(Failure::Invalid.message(lang))),
            ),
        )
            .into_response();
    };
    match s.db.notifications(&reader, page, 20, unread_only).await {
        Ok(list) if page > list.total_pages.max(1) => {
            redirect(lang, &notifications_path(1, unread_only))
        }
        Ok(list) => Html(s.page(lang).notifications(
            &list,
            unread_only,
            &confirmation(&reader, false),
        ))
        .into_response(),
        Err(error) => {
            let path = notifications_path(page as u32, unread_only);
            let failure = Failure::from(error);
            (
                failure.details().0,
                Html(s.page(lang).notification_error(&path, None)),
            )
                .into_response()
        }
    }
}

fn submit_error(s: &Service, lang: Lang, path: &str, error: Failure) -> Response {
    let status = error.details().0;
    let message = if matches!(error, Failure::Internal) {
        lang.text(
            "操作失败，请稍后重试",
            "Action failed, please try again later",
            "操作に失敗しました。しばらくしてから再度お試しください",
            "操作失敗，請稍後重試",
        )
    } else {
        error.message(lang)
    };
    (
        status,
        Html(s.page(lang).notification_error(path, Some(message))),
    )
        .into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Submission {
    action: String,
    id: Option<i64>,
    page: u32,
    unread_only: bool,
    confirm: String,
    #[serde(default)]
    confirmed: bool,
}

pub(super) async fn submit(
    State(s): State<App>,
    Extension(lang): Extension<Lang>,
    headers: HeaderMap,
    input: std::result::Result<Form<Submission>, FormRejection>,
) -> Response {
    let Ok(Form(form)) = input else {
        return submit_error(&s, lang, NOTIFICATIONS, Failure::Invalid);
    };
    let path = notifications_path(form.page, form.unread_only);
    let result: Result<Response> = async {
        if form.page == 0 {
            return Err(Failure::Invalid);
        }
        let action = match (form.action.as_str(), form.id, form.confirmed) {
            ("read", Some(id), false) => Some(Action::Read(id)),
            ("delete", Some(id), false) => Some(Action::Delete(id)),
            ("read-all", None, false) => Some(Action::ReadAll),
            ("clear-read", None, false) => None,
            ("clear-read", None, true) => Some(Action::Clear { read_only: true }),
            _ => return Err(Failure::Invalid),
        };
        let _guard = s.writes.lock().await;
        let reader = s.current(&headers).await?;
        if form.confirm != confirmation(&reader, form.confirmed) {
            return Err(Failure::UserChanged);
        }
        let Some(action) = action else {
            return Ok(Html(s.page(lang).confirm_clear_read(
                form.page,
                form.unread_only,
                &confirmation(&reader, true),
            ))
            .into_response());
        };
        change(&s, &reader, action).await?;
        if matches!(action, Action::Clear { .. }) {
            Ok(redirect(lang, &notifications_path(1, form.unread_only)))
        } else {
            Ok(redirect(lang, &path))
        }
    }
    .await;
    result.unwrap_or_else(|error| submit_error(&s, lang, &path, error))
}
