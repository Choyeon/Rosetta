use super::*;
use rosetta_web::pages::ABOUT_EDITOR;

#[derive(Deserialize)]
pub(super) struct Notice {
    saved: Option<bool>,
}

pub(super) async fn show(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    Query(notice): Query<Notice>,
) -> Result<Html<String>> {
    let Json(group) =
        seo::config::group(State(s.clone()), actor, headers, Path("basic".into())).await?;
    let text = group["data"]["about_page_html"]
        .as_str()
        .unwrap_or_default();
    Ok(Html(s.page(l).about_editor(
        text,
        notice.saved == Some(true),
        false,
    )))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Edit {
    about_page_html: String,
}

pub(super) async fn save(
    State(s): State<App>,
    actor: Staff,
    Extension(l): Extension<Lang>,
    headers: HeaderMap,
    Form(edit): Form<Edit>,
) -> Result<Response> {
    let text = &edit.about_page_html;
    match settings::patch_basic(s.clone(), actor, headers, json!({"about_page_html":text})).await {
        Ok(reply) if reply.status().is_success() => {
            Ok(Redirect::to(&l.path(&format!("{ABOUT_EDITOR}?saved=true"))).into_response())
        }
        Ok(reply) => Ok(reply),
        Err(Failure::Invalid) => Ok((
            Status::UNPROCESSABLE_ENTITY,
            Html(s.page(l).about_editor(text, false, true)),
        )
            .into_response()),
        Err(error) => Err(error),
    }
}
