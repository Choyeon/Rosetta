//! One composer per discussion, including when replying. No challenge is
//! embedded in a shared article or multiplied across preview rows.
use super::*;

#[derive(Clone, Copy)]
pub struct Posting<'a> {
    pub site: bool,
    pub open: bool,
    pub nested: bool,
    pub guests: bool,
    pub max: usize,
    pub staff: bool,
    pub captcha: Option<&'a str>,
    pub submitted: Option<&'a str>,
}

pub(super) fn closed(l: Lang) -> &'static str {
    l.text(
        "评论已关闭，仍可阅读已有评论。",
        "Comments are closed. You can still read the discussion.",
        "コメントは終了しました。過去の投稿は引き続き読めます。",
        "評論已關閉，仍可閱讀已有評論。",
    )
}

pub(super) fn limit(l: Lang, max: usize) -> String {
    format!("2–{max} {}", l.text("字", "characters", "文字", "字"))
}

fn notice(l: Lang, status: &str) -> Option<&'static str> {
    match status {
        "approved" => Some(l.text(
            "评论已发表。",
            "Your comment was published.",
            "コメントを投稿しました。",
            "評論已發表。",
        )),
        "pending" => Some(l.text(
            "已提交，审核通过后可见。",
            "Submitted for review. Your comment will appear after approval.",
            "送信しました。承認後に公開されます。",
            "已提交，審核通過後可見。",
        )),
        "rejected" => Some(l.text(
            "评论未通过审核，未公开。",
            "Your comment was rejected and remains private.",
            "コメントは承認されず、非公開です。",
            "評論未通過審核，未公開。",
        )),
        _ => None,
    }
}

pub(super) fn composer<'a>(
    l: Lang,
    slug: &'a str,
    parent: Option<i64>,
    a: DiscussionActions<'a>,
) -> impl IntoView + 'a {
    let p = a.posting;
    let path = format!("/comments/{slug}");
    let show =
        p.site && p.open && p.guests && a.confirm.is_none() && (parent.is_none() || p.nested);
    let guest = l.text(
        "游客昵称（公开）",
        "Guest name (public)",
        "ゲスト名（公開）",
        "訪客暱稱（公開）",
    );
    let hint = l.text(
        "昵称和主页公开。邮箱、QQ 和 GitHub 仅保存，不公开展示。",
        "Your name and website are public. Email, QQ and GitHub are stored privately.",
        "名前とサイトは公開されます。メール、QQ、GitHub は非公開で保存されます。",
        "暱稱和主頁公開。信箱、QQ 和 GitHub 僅儲存，不公開顯示。",
    );
    let label = if parent.is_some() {
        l.text(
            "回复主评论",
            "Reply to the original comment",
            "元のコメントへの返信",
            "回覆主評論",
        )
    } else {
        l.text("写评论", "Write a comment", "コメントを書く", "寫評論")
    };
    let refresh = parent.map_or_else(|| path.clone(), |id| format!("{path}?thread={id}"));
    view! {
        {p.submitted.and_then(|v|notice(l,v)).map(|text|view!{<p role="status" class="sheet">{text}</p>})}
        {p.staff.then(||view!{
            <form class="discussion-setting" method="post" action=l.path(&format!("{path}/settings"))>
                <input type="hidden" name="confirm" value=a.report_confirm/>
                <button class="secondary" name="allow_comments" value=(!p.open).to_string() type="submit">
                    {if p.open{l.text("关闭本文评论","Close comments on this post","この記事のコメントを閉じる","關閉本文評論")}else{l.text("开放本文评论","Open comments on this post","この記事のコメントを開く","開放本文評論")}}
                </button>
            </form>
        })}
        {(!p.site||!p.open).then(||view!{<p class="muted">{closed(l)}</p>})}
        {show.then(||view!{
            <form class="guest-comment sheet" id="write" method="post" action=l.path(&path)>
                <input type="hidden" name="confirm" value=a.report_confirm/>
                {parent.map(|id|view!{<input type="hidden" name="parent_id" value=id/>})}
                <label>{guest}<input name="author_name" required autocomplete="nickname"/></label>
                <label>{label}<textarea name="content" required rows="4" aria-describedby="guest-hint"></textarea></label>
                <p class="muted" id="guest-hint">{limit(l,p.max)}" · "{hint}</p>
                <details>
                    <summary>{l.text("选填资料","Optional details","任意の情報","選填資料")}</summary>
                    <label>{l.text("邮箱","Email","メール","信箱")}<input type="email" name="author_email" maxlength="254" autocomplete="email"/></label>
                    <label>{l.text("主页（公开）","Website (public)","サイト（公開）","主頁（公開）")}<input type="url" name="author_website" maxlength="200" placeholder="https://"/></label>
                    <label>"QQ"<input name="qq" inputmode="numeric" pattern="[0-9]{5,11}"/></label>
                    <label>"GitHub"<input name="github" maxlength="39"/></label>
                </details>
                {p.captcha.map(|key|view!{
                    <div class="captcha-row">
                        <img src=format!("/api/captcha/{key}/image") alt=l.text("四位验证码","Four-character code","4文字の認証コード","四位驗證碼") width="120" height="40"/>
                        <a href=l.path(&refresh)>{l.text("换一张","New image","画像を更新","換一張")}</a>
                    </div>
                    <input type="hidden" name="captcha_key" value=key/>
                    <label>{l.text("输入图中字符（5 分钟内有效）","Enter the code within 5 minutes","5分以内に画像の文字を入力","輸入圖中字符（5 分鐘內有效）")}
                        <input required name="captcha_code" maxlength="4" autocomplete="off"/>
                    </label>
                })}
                <button class="primary" type="submit">{l.text("以游客身份提交","Submit as guest","ゲストとして送信","以訪客身分提交")}</button>
            </form>
        })}
    }
}

pub(super) fn reply_link(l: Lang, slug: &str, id: i64, a: DiscussionActions<'_>) -> impl IntoView {
    let p = a.posting;
    (p.site&&p.open&&p.guests&&p.nested&&a.confirm.is_none()).then(||view!{
        <a class="guest-reply" href=l.path(&format!("/comments/{slug}?thread={id}#write"))>{l.text("回复","Reply","返信する","回覆")}</a>
    })
}
