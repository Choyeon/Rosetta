//! Server-rendered guestbook and moderation forms.
use super::*;
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use rosetta_database::guestbook::Entry;

pub const PUBLIC: &str = "/guestbook";
pub const ADMIN: &str = "/admin/interaction/guestbook";
pub const SCRIPT: &str = "/guestbook/captcha.js";
pub const STATES: [&str; 6] = ["all", "pending", "approved", "rejected", "spam", "trashed"];

pub struct Board<'a> {
    pub rows: &'a [Entry],
    pub page: i64,
    pub pages: i64,
    pub state: Option<&'a str>,
    pub keyword: &'a str,
    pub name: Option<&'a str>,
    pub enabled: bool,
    pub captcha: bool,
    pub submitted: Option<&'a str>,
    pub error: Option<&'a str>,
}

pub fn url(l: Lang, state: Option<&str>, keyword: &str, page: i64) -> String {
    let mut path = if let Some(status) = state {
        let mut path = format!(
            "{}?status={}",
            l.path(ADMIN),
            utf8_percent_encode(status, NON_ALPHANUMERIC)
        );
        if !keyword.is_empty() {
            path.push_str(&format!(
                "&keyword={}",
                utf8_percent_encode(keyword, NON_ALPHANUMERIC)
            ));
        }
        path
    } else {
        l.path(PUBLIC)
    };
    if page > 1 {
        path.push(if state.is_some() { '&' } else { '?' });
        path.push_str(&format!("page={page}"));
    }
    path
}

fn label(l: Lang, key: &str) -> &'static str {
    match key {
        "all" => l.text("全部", "All", "すべて", "全部"),
        "pending" => l.text("待审核", "Pending", "承認待ち", "待審核"),
        "approved" => l.text("已通过", "Approved", "承認済み", "已通過"),
        "rejected" => l.text("已拒绝", "Rejected", "却下済み", "已拒絕"),
        "spam" => l.text("垃圾留言", "Spam", "スパム", "垃圾留言"),
        "trashed" => l.text("回收站", "Trash", "ゴミ箱", "資源回收筒"),
        "approve" => l.text("通过", "Approve", "承認", "通過"),
        "reject" => l.text("拒绝", "Reject", "却下", "拒絕"),
        "pin" => l.text("置顶", "Pin", "固定", "置頂"),
        "feature" => l.text("设为精华", "Feature", "おすすめにする", "設為精華"),
        "trash" => l.text(
            "移至回收站",
            "Move to trash",
            "ゴミ箱に移動",
            "移至資源回收筒",
        ),
        "restore" => l.text("恢复", "Restore", "復元", "還原"),
        "delete" => l.text("永久删除", "Delete permanently", "完全に削除", "永久刪除"),
        _ => "",
    }
}

fn controls(l: Lang, row: Option<&Entry>, trash: bool) -> impl IntoView {
    let actions: &[&str] = if trash {
        &["restore"]
    } else {
        &["approve", "reject", "spam", "pin", "feature", "trash"]
    };
    let buttons = actions
        .iter()
        .map(|&key| {
            let text = match key {
                "pin" if row.is_some_and(|r| r.is_pinned) => {
                    l.text("取消置顶", "Unpin", "固定解除", "取消置頂")
                }
                "feature" if row.is_some_and(|r| r.is_featured) => {
                    l.text("取消精华", "Unfeature", "おすすめを解除", "取消精華")
                }
                _ => label(l, key),
            };
            view! {<button name="action" value=key>{text}</button>}
        })
        .collect_view();
    view! {
        <div class="row-actions">
            {buttons}
            <details class="remove"><summary>{label(l,"delete")}</summary>
                <p>{l.text("删除后无法恢复。","This cannot be undone.","削除後は元に戻せません。","刪除後無法復原。")}</p>
                <button class="danger" name="action" value="delete">{l.text("确认永久删除","Confirm permanent deletion","完全に削除する","確認永久刪除")}</button>
            </details>
        </div>
    }
}

fn management(l: Lang, state: &str, keyword: &str) -> impl IntoView {
    let tabs=STATES.map(|s|view!{
        <a href=url(l,Some(s),keyword,1) aria-current=(state==s).then_some("page")>{label(l,s)}</a>
    }).collect_view();
    view! {
        <nav>{tabs}</nav>
        <form method="get" action=l.path(ADMIN)>
            <input type="hidden" name="status" value=state.to_owned()/>
            <label>{l.text("正文、昵称或邮箱","Message, name or email","本文、名前、メール","內文、暱稱或信箱")}
                <input type="search" name="keyword" value=keyword.to_owned() maxlength="254"/>
            </label>
            <button>{l.text("搜索","Search","検索","搜尋")}</button>
        </form>
        <details><summary>{l.text("批量处理所选留言","Manage selected messages","選択した投稿を一括処理","批次處理所選留言")}</summary>
            <form id="guestbook-batch" method="post">
                <input type="hidden" name="batch" value="1"/>
                {controls(l,None,state=="trashed")}
            </form>
        </details>
    }
}

fn editor(l: Lang, board: &Board<'_>) -> impl IntoView {
    let challenge = l.text(
        "图片验证码",
        "Image verification code",
        "画像認証コード",
        "圖片驗證碼",
    );
    let signed = board.name.map(|name| {
        view! {
            <p>{l.text("发言身份","Posting as","投稿者","發言身分")}" · "{name.to_owned()}</p>
        }
    });
    let captcha=board.captcha.then(||view!{
        <fieldset id="guestbook-captcha">
            <legend>{challenge}</legend>
            <img alt=challenge hidden/>
            <input type="hidden" name="captcha_key"/>
            <label>{challenge}<input name="captcha_code" required maxlength="10" autocomplete="off"/></label>
            <button type="button">{l.text("换一张","Refresh code","画像を更新","換一張")}</button>
            <p hidden role="alert">{l.text("验证码加载失败，请重试。","Could not load the code. Try again.","画像を更新してください。","驗證碼載入失敗，請重試。")}</p>
            <noscript>{l.text("请启用 JavaScript 加载验证码。","Enable JavaScript to load the code.","認証には JavaScript が必要です。","請啟用 JavaScript 載入驗證碼。")}</noscript>
        </fieldset>
        <script type="module" src=SCRIPT></script>
    });
    view! {
        <form method="post" action=l.path(PUBLIC) class="note-editor">
            {signed}
            {board.name.is_none().then(||view!{
                <label>{l.text("昵称","Name","名前","暱稱")}<input name="author_name" autocomplete="nickname" required minlength="2" maxlength="30"/></label>
                <label>{l.text("邮箱（选填，不公开）","Email (optional, private)","メール（任意、非公開）","信箱（選填，不公開）")}<input type="email" name="author_email" maxlength="254" autocomplete="email"/></label>
            })}
            <label>{l.text("个人网站（选填）","Website (optional)","ウェブサイト（任意）","個人網站（選填）")}<input type="url" name="author_website" maxlength="200" autocomplete="url"/></label>
            <label>{l.text("留言（2–3000 字）","Message (2–3,000 characters)","メッセージ（2～3000文字）","留言（2–3000 字）")}
                <textarea name="content" rows="4" minlength="2" maxlength="3000" required></textarea>
            </label>
            {captcha}
            <button name="action" value="publish">{l.text("发表留言","Post message","投稿する","發表留言")}</button>
        </form>
    }
}

fn message<'a>(l: Lang, row: &'a Entry, state: Option<&str>) -> impl IntoView + use<'a> {
    let admin = state.is_some();
    let website = row.author_website.as_deref().map(|url| {
        view! {
            <a href=url rel="ugc nofollow noreferrer">{l.text("网站","Website","サイト","網站")}</a>
        }
    });
    view! {
        <li>
            {admin.then(||view!{
                <label><input type="checkbox" form="guestbook-batch" name="id" value=row.id/>
                    {l.text("选择","Select","選択","選取")}" #"{row.id}
                </label>
            })}
            <strong>{row.author_name.as_str()}</strong>" "{website}
            <small>" · "<time datetime=row.created_at.as_str()>{row.created_at.get(..10).unwrap_or_default()}</time></small>
            {row.is_pinned.then(||view!{<strong>" · "{l.text("置顶","Pinned","固定中","置頂")}</strong>})}
            {row.is_featured.then(||view!{<strong>" · "{l.text("精华","Featured","おすすめ","精華")}</strong>})}
            {(admin || row.status!="approved").then(||view!{<small>" · "{label(l,&row.status)}</small>})}
            <p>{row.content.lines().map(|line|view!{{line}<br/>}).collect_view()}</p>
            {admin.then(||view!{
                <form method="post">
                    <input type="hidden" name="id" value=row.id/>
                    {controls(l,Some(row),state==Some("trashed"))}
                </form>
            })}
            {(!admin && row.status=="approved").then(||view!{
                <form method="post"><input type="hidden" name="id" value=row.id/>
                    <button name="action" value="like">{l.text("赞","Like","いいね","讚")}" · "{row.likes_count}</button>
                </form>
            })}
        </li>
    }
}

impl Page<'_> {
    pub fn guestbook(self, board: Board<'_>) -> String {
        let l = self.lang;
        let admin = board.state.is_some();
        let title = if admin {
            l.text(
                "留言管理",
                "Manage guestbook",
                "ゲストブック管理",
                "留言管理",
            )
        } else {
            l.text("留言板", "Guestbook", "ゲストブック", "留言板")
        };
        let html=view!{
            <section class="manager">
                <h1>{title}</h1>
                {board.error.map(|msg|view!{<p role="alert" class="error">{msg}</p>})}
                {board.state.map(|state|management(l,state,board.keyword))}
                {(!admin && board.enabled).then(||editor(l,&board))}
                {(!admin && !board.enabled).then(||view!{
                    <p>{l.text("留言板已关闭，仍可浏览留言。","The guestbook is closed. You can still read messages.","現在は閲覧のみです。","留言板已關閉，仍可瀏覽留言。")}</p>
                })}
                {board.submitted.map(|state|view!{<p role="status">{l.text("留言已提交","Message submitted","送信しました","留言已送出")}" · "{label(l,state)}</p>})}
                {board.rows.is_empty().then(||view!{<p>{l.text("暂无留言","No messages yet","投稿はありません","暫無留言")}</p>})}
                <ul>{board.rows.iter().map(|row|message(l,row,board.state)).collect_view()}</ul>
                {activities::pager(l,board.page,board.pages,|page|url(l,board.state,board.keyword,page))}
            </section>
        }.to_html();
        let path = url(Lang::Zh, board.state, board.keyword, board.page);
        self.document(
            &path,
            title,
            if admin { Scope::Admin } else { Scope::Public },
            html,
        )
    }
}
