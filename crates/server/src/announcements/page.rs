use super::*;
use rosetta_web::announcements::Panel;
use std::collections::HashMap;

pub(crate) fn routes(l: Lang) -> Router<App> {
    panel::<Announcement>(l)
}

pub(crate) fn panel<T: Managed + Panel>(l: Lang) -> Router<App> {
    Router::new().route(&l.path(T::PATH), get(index::<T>).post(submit::<T>))
}

async fn render<T: Managed + Panel>(
    s: &Service,
    l: Lang,
    error: Option<&str>,
) -> Result<Html<String>> {
    let rows = s.db.entries::<T>(Audience::Staff(None)).await?;
    Ok(Html(s.page(l).scheduled_content(&rows, &now()?, error)))
}

async fn index<T: Managed + Panel>(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    _actor: Staff,
) -> Result<Html<String>> {
    render::<T>(&s, l, None).await
}

async fn update_form<T: Managed>(
    s: &Service,
    actor: Staff,
    headers: &HeaderMap,
    mut form: HashMap<String, String>,
) -> Outcome<()> {
    let key = form.remove("id").as_deref().map(id::<T>).transpose()?;
    let action = form.remove("action");
    match (action.as_deref(), key) {
        (Some("delete"), Some(id)) => delete::<T>(s, actor, headers, id).await,
        (Some("toggle"), Some(id)) => {
            edit::<T>(s, actor, headers, Edit::Toggle(id)).await?;
            Ok(())
        }
        (Some("save"), _) => {
            let mut patch = Payload::new();
            patch.insert(
                "is_active".into(),
                Value::Bool(form.remove("is_active").is_some()),
            );
            if T::KEY == Announcement::KEY {
                patch.insert(
                    "is_dismissible".into(),
                    Value::Bool(form.remove("is_dismissible").is_some()),
                );
            }
            for (k, v) in form {
                let val = match k.as_str() {
                    "sort_order" | "overlay_opacity" => {
                        Value::from(v.parse::<i64>().map_err(|_| Issue::field(&k))?)
                    }
                    _ if v.trim().is_empty() => Value::Null,
                    _ => Value::String(v),
                };
                patch.insert(k, val);
            }
            edit::<T>(s, actor, headers, Edit::Save(key, patch)).await?;
            Ok(())
        }
        _ => Err(Issue::field("action")),
    }
}

async fn submit<T: Managed + Panel>(
    State(s): State<App>,
    Extension(l): Extension<Lang>,
    actor: Staff,
    headers: HeaderMap,
    Form(form): Form<HashMap<String, String>>,
) -> Outcome<Response> {
    match update_form::<T>(&s, actor, &headers, form).await {
        Ok(()) => Ok(redirect(l, T::PATH)),
        Err(Issue::Field(_) | Issue::Invalid(_)) => {
            let warning = l.text(
                "未保存，请检查字段、排序和生效时间。",
                "Not saved. Check the fields, order and time window.",
                "保存できません。入力内容、順序と期間を確認してください。",
                "未儲存，請檢查欄位、排序和生效時間。",
            );
            Ok((
                Status::UNPROCESSABLE_ENTITY,
                render::<T>(&s, l, Some(warning)).await?,
            )
                .into_response())
        }
        Err(e) => Err(e),
    }
}
