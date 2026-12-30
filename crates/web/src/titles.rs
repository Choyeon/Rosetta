//! Title forms work without script. The only variable SVG attribute is a
//! validated hexadecimal fill. The badge text always uses the theme foreground.
use super::*;
use admin::{alert, management_nav};
use rosetta_database::{Author, Title, TitleBadge, TitleFields, TitleText};

const PAGE: &str = "/admin/users/titles";

pub(super) fn label(l: Lang) -> &'static str {
    l.text("称号管理", "Manage titles", "称号管理", "稱號管理")
}

fn localized(l: Lang, values: &TitleText) -> &str {
    std::iter::once(l)
        .chain(Lang::ALL)
        .find_map(|lang| {
            values
                .get(LANGUAGES[lang as usize].0)
                .map(String::as_str)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default()
}

fn symbol(icon: &str) -> &str {
    match icon {
        "crown" => "👑",
        "star" => "★",
        "award" => "🏵",
        "badge-check" => "✓",
        "shield" => "🛡",
        "shield-check" => "🛡✓",
        "zap" | "bolt" => "⚡",
        "flame" => "🔥",
        "gem" => "💎",
        "sparkles" => "✨",
        "heart" => "♥",
        "rocket" => "🚀",
        "trophy" => "🏆",
        "medal" => "🏅",
        "code" => "{ }",
        "terminal" => "⌨",
        "globe" => "🌐",
        "palette" => "🎨",
        "pen-tool" => "✒",
        "camera" => "📷",
        "book-open" => "📖",
        "graduation-cap" => "🎓",
        "cpu" => "▣",
        "music" => "♫",
        "wrench" => "🔧",
        "users" => "👥",
        "user-check" => "👤✓",
        "diamond" => "♦",
        "feather" => "🪶",
        "coffee" => "☕",
        "target" => "🎯",
        text => text,
    }
}

pub(super) fn badge(l: Lang, t: &TitleBadge) -> impl IntoView {
    let f = &t.fields;
    let hint = f.description.as_ref().map(|d| localized(l, d));
    view! {
        <span class="title-badge" title=hint>
            <svg width="12" height="12" aria-hidden="true">
                <circle cx="6" cy="6" r="5" fill=f.color.as_str()/>
            </svg>
            {f.icon.as_deref().map(|icon|view!{<span aria-hidden="true">{symbol(icon)}</span>})}
            <bdi>{localized(l,&f.name)}</bdi>
        </span>
    }
}

fn editor<'a>(l: Lang, t: Option<&'a Title>, retry: Option<&'a TitleFields>) -> impl IntoView {
    let fields = retry.or_else(|| t.map(|v| &v.badge.fields));
    let action = t.map_or_else(
        || l.path(PAGE),
        |t| l.path(&format!("{PAGE}/{}", t.badge.id)),
    );
    let translations=LANGUAGES.iter().enumerate().map(|(i,(lang,code))|{
        let suffix=lang.to_ascii_lowercase();
        let name=fields.and_then(|f|f.name.get(*lang)).map(String::as_str).unwrap_or_default();
        let desc=fields.and_then(|f|f.description.as_ref()?.get(*lang)).map(String::as_str).unwrap_or_default();
        view!{
            <div class="title-pair">
                <label>{l.text("名称","Name","名前","名稱")}" · "{NAMES[i]}
                    <input lang=*code name=format!("name_{suffix}") maxlength="50" value=name/>
                </label>
                <label>{l.text("描述","Description","説明","描述")}" · "{NAMES[i]}
                    <input lang=*code name=format!("description_{suffix}") maxlength="500" value=desc/>
                </label>
            </div>
        }
    }).collect_view();
    view! {
        <form class="title-editor" action=action method="post">
            {t.map(|t|view!{<input type="hidden" name="version" value=t.version/>})}
            <p class="muted">{l.text("至少填写一种语言的名称。名称和图标最多 50 字，描述最多 500 字。仅限纯文本。","Provide a name in at least one language. Use plain text, up to 50 characters for names and icons and 500 for descriptions.","いずれかの言語で名前を入力してください。名前とアイコンは50文字、説明は500文字までのプレーンテキストです。","至少填寫一種語言的名稱。名稱和圖示最多 50 字，描述最多 500 字。僅限純文字。")}</p>
            {translations}
            <div class="title-pair">
                <label>{l.text("颜色","Color","色","顏色")}
                    <input name="color" maxlength="9" dir="ltr" placeholder="#3B82F6" pattern="#([A-Fa-f0-9]{3,4}|[A-Fa-f0-9]{6}|[A-Fa-f0-9]{8})"
                        value=fields.map_or("#3B82F6",|f|f.color.as_str())/>
                </label>
                <label>{l.text("图标或表情","Icon or emoji","アイコンまたは絵文字","圖示或表情")}
                    <input name="icon" maxlength="50" placeholder="star · crown · 🏆" value=fields.and_then(|f|f.icon.as_deref()).unwrap_or_default()/>
                </label>
            </div>
            <button class="primary">{if t.is_some(){l.text("保存修改","Save changes","変更を保存","儲存修改")}else{l.text("创建称号","Create title","称号を作成","建立稱號")}}</button>
        </form>
    }
}

impl Page<'_> {
    pub fn titles(
        self,
        titles: &[Title],
        error: Option<&str>,
        retry: Option<(i64, &TitleFields)>,
    ) -> String {
        let l = self.lang;
        let draft = |id| retry.and_then(|(target, data)| (target == id).then_some(data));
        let rows=titles.iter().map(|t|{
            let id=t.badge.id;
            let name=localized(l,&t.badge.fields.name);
            let desc=t.badge.fields.description.as_ref().map(|d|localized(l,d));
            let delete=l.text("删除称号","Delete title","称号を削除","刪除稱號");
            view!{
                <li id=format!("title-{id}")>
                    <div class="title-info">
                        {badge(l,&t.badge)}
                        <small>{l.text("持有人数","Holders","付与人数","持有人數")}" · "{t.users_count}</small>
                    </div>
                    {desc.map(|d|view!{<p class="muted">{d}</p>})}
                    <details open=draft(id).is_some()>
                        <summary>{l.text("编辑","Edit","編集","編輯")}" · "{name}</summary>
                        {editor(l,Some(t),draft(id))}
                    </details>
                    <details>
                        <summary>{delete}</summary>
                        <form method="post" action=l.path(&format!("{PAGE}/{id}/delete"))>
                            <input type="hidden" name="version" value=t.version/>
                            <label class="title-choice">
                                <input type="checkbox" name="confirm" value="delete" required/>
                                <span>{l.text("确认永久删除并从所有用户移除","Permanently delete and remove from all users","全ユーザーから解除し、完全に削除します","確認永久刪除並從所有使用者移除")}" · "{name}</span>
                            </label>
                            <button class="danger">{delete}</button>
                        </form>
                    </details>
                </li>
            }
        }).collect_view();
        let content=view!{
            <section class="manager members titles">
                {management_nav(l,"/users",None)}
                <h1>{label(l)}<small>{titles.len()}</small></h1>
                <p class="title-link"><a href=l.path("/admin/users")>{l.text("前往用户列表分配称号","Assign titles in the user directory","ユーザー一覧で称号を付与","前往使用者清單分配稱號")}" →"</a></p>
                <div inner_html=alert(error)></div>
                <details class="sheet create-user" open=titles.is_empty()||draft(0).is_some()>
                    <summary>{l.text("新建称号","New title","新しい称号","新增稱號")}</summary>
                    {editor(l,None,draft(0))}
                </details>
                <ul>{rows}</ul>
            </section>
        }.to_html();
        self.document(PAGE, label(l), Scope::Admin, content)
    }

    pub fn assign_title(self, a: &Author, titles: &[Title], error: Option<&str>) -> String {
        let l = self.lang;
        let path = format!("/admin/users/{}/title", a.id);
        let title = l.text("设置称号", "Set title", "称号を設定", "設定稱號");
        let selected = a.title.as_ref().map(|b| b.id);
        let options=titles.iter().map(|t|view!{
            <label class="title-choice">
                <input type="radio" name="choice" value=format!("{}:{}",t.badge.id,t.version) checked=selected==Some(t.badge.id)/>
                {badge(l,&t.badge)}
            </label>
        }).collect_view();
        let content=view!{
            <section class="manager members titles">
                <a class="back" href=l.path("/admin/users")>"← "{users::directory(l)}</a>
                <h1>{title}" · "{a.username.as_str()}</h1>
                <div inner_html=alert(error)></div>
                <form class="sheet" method="post" action=l.path(&path)>
                    <input type="hidden" name="version" value=a.title_version/>
                    <fieldset>
                        <legend>{l.text("作者主页称号","Author page title","著者ページの称号","作者主頁稱號")}</legend>
                        <label class="title-choice">
                            <input type="radio" name="choice" value="none" checked=selected.is_none()/>
                            <span>{l.text("不显示称号","No title","称号なし","不顯示稱號")}</span>
                        </label>
                        {options}
                    </fieldset>
                    <button class="primary">{l.text("保存称号","Save title","称号を保存","儲存稱號")}</button>
                    <a href=l.path(PAGE)>{label(l)}" →"</a>
                </form>
            </section>
        }.to_html();
        self.document(&path, title, Scope::Admin, content)
    }
}
