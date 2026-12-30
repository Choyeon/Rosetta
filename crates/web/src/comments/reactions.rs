//! Only the selected comment renders reactions. The server reloads its
//! counts after every submission, including duplicate adds.
use super::*;
use rosetta_database::reactions::Totals;

const PICKS: [&str; 6] = ["👍", "❤️", "🎉", "😄", "😢", "😡"];

#[derive(Clone, Copy)]
pub struct DiscussionActions<'a> {
    pub posting: Posting<'a>,
    pub confirm: Option<&'a str>,
    pub liked: Option<i64>,
    pub report_confirm: &'a str,
    pub reported: Option<(i64, bool)>,
    pub panel: Option<&'a Totals>,
}

fn path(slug: &str, thread: Option<i64>) -> String {
    let mut url = format!("/comments/{slug}");
    if let Some(root) = thread {
        url.push_str(&format!("?thread={root}"));
    }
    url
}

fn expanded(base: &str, page: u32, id: i64) -> String {
    let separator = if base.contains('?') { '&' } else { '?' };
    list_path(&format!("{base}{separator}reactions={id}"), page)
}

pub fn reaction_path(slug: &str, page: u32, thread: Option<i64>, id: i64) -> String {
    format!("{}#reactions-{id}", expanded(&path(slug, thread), page, id))
}

pub(super) fn current(base: &str, page: u32, panel: Option<&Totals>) -> String {
    match panel {
        Some(p) => expanded(base, page, p.comment_id),
        None => list_path(base, page),
    }
}

pub(super) fn link(
    l: Lang,
    slug: &str,
    id: i64,
    page: u32,
    thread: Option<i64>,
    panel: Option<&Totals>,
) -> impl IntoView {
    let open = panel.is_some_and(|p| p.comment_id == id);
    let (label, url) = if open {
        (
            l.text("收起表情", "Hide reactions", "閉じる", "收合表情"),
            format!("{}#comment-{id}", list_path(&path(slug, thread), page)),
        )
    } else {
        (
            l.text("表情", "Reactions", "リアクション", "表情"),
            reaction_path(slug, page, thread, id),
        )
    };
    view! { <a class="reaction-link" href=l.path(&url) aria-expanded=open.to_string()>{label}</a> }
}

pub(super) fn picker<'a>(
    l: Lang,
    slug: &str,
    page: u32,
    thread: Option<i64>,
    panel: &'a Totals,
    confirm: Option<&'a str>,
) -> impl IntoView + 'a {
    let id = panel.comment_id;
    let title = l.text("表情反应", "Reactions", "リアクション", "表情反應");
    let sign_in = l.text(
        "登录后添加表情",
        "Sign in to react",
        "ログインしてリアクション",
        "登入後加入表情",
    );
    let add = l.text("添加", "Add", "追加", "加入");
    let remove = l.text("取消", "Remove", "取り消し", "取消");
    let choices = PICKS
        .iter()
        .map(|&emoji| {
            let hit = panel.reactions.iter().find(|r| r.emoji == emoji);
            (
                emoji,
                hit.map_or(0, |r| r.count),
                hit.is_some_and(|r| r.reacted),
            )
        })
        .chain(
            panel
                .reactions
                .iter()
                .filter(|r| !PICKS.contains(&r.emoji.as_str()))
                .map(|r| (r.emoji.as_str(), r.count, r.reacted)),
        );
    let url = l.path(&format!("/comments/{slug}/reactions"));
    view! {
        <section class="reaction-panel" id=format!("reactions-{id}") aria-label=title tabindex="-1">
            <div class="reaction-heading">
                <strong role="status">{title}" · "{panel.total}</strong>
                {confirm.is_none().then(||view!{<a href=l.path("/login")>{sign_in}</a>})}
            </div>
            <div class="reaction-choices">
                {choices.map(|(emoji,count,selected)|{
                    let label=if selected {remove}else{add};
                    let chip=view!{ <bdi>{emoji}</bdi><span>{count}</span> };
                    match confirm {
                        None=>view!{<span class="reaction-chip">{chip}</span>}.into_any(),
                        Some(stamp)=>view!{
                            <form method="post" action=url.as_str()>
                                <input type="hidden" name="id" value=id/>
                                <input type="hidden" name="page" value=page/>
                                {thread.map(|root|view!{<input type="hidden" name="thread" value=root/>})}
                                <input type="hidden" name="confirm" value=stamp/>
                                <input type="hidden" name="emoji" value=emoji/>
                                <button class="reaction-chip" type="submit" name="action"
                                    value=if selected {"remove"}else{"add"}
                                    aria-pressed=selected.to_string() aria-label=format!("{label} {emoji} · {count}")>
                                    {chip}
                                    {selected.then(||view!{<span aria-hidden="true">"✓"</span>})}
                                </button>
                            </form>
                        }.into_any(),
                    }
                }).collect_view()}
            </div>
        </section>
    }
}
