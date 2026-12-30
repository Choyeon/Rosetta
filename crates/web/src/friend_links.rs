use super::*;
use rosetta_database::{
    friend_links::{FriendLink, Review},
    search_placeholders::{LANGS, localized},
};
use search_placeholders::{Panel, translations};

impl Page<'_> {
    pub fn friends(
        self,
        links: &[FriendLink],
        enabled: bool,
        challenge: Option<String>,
        receipt: Option<u16>,
    ) -> String {
        let l = self.lang;
        let title = FriendLink::heading(l);
        let path = l.path("/friends");
        let notice = receipt.map(|status| match status {
            201 => l.text(
                "已提交，等待审核。",
                "Submitted for review.",
                "審査を申請しました。",
                "已提交，等待審核。",
            ),
            200 => l.text(
                "该网站已收录或在等待审核。",
                "Already listed or awaiting review.",
                "掲載済みまたは審査中です。",
                "該網站已收錄或在等待審核。",
            ),
            403 => l.text(
                "申请已关闭。",
                "Applications are closed.",
                "申請は停止中です。",
                "申請已關閉。",
            ),
            429 => l.text(
                "申请过于频繁，请稍后再试。",
                "Please wait before applying again.",
                "しばらくしてから再度お試しください。",
                "申請過於頻繁，請稍後再試。",
            ),
            _ => l.text(
                "请检查网站信息及验证码后重试。",
                "Check the site details and verification code.",
                "入力内容と認証コードをご確認ください。",
                "請檢查網站資訊與驗證碼後重試。",
            ),
        });
        let html = view! {
            <section class="index"><h1>{title}</h1>
                {notice.map(|text|view!{ <p role="status">{text}</p> })}
                {links.is_empty().then(||view!{ <p class="muted">{l.text("暂无友链。","No links yet.","リンクはまだありません。","暫無友鏈。")}</p> })}
                {links.iter().map(|link| view! {
                    <article class="sheet">
                        <h2><a href=link.url.as_str() target=link.target_blank.then_some("_blank") rel="noopener noreferrer ugc">{link.label(l)}</a></h2>
                        {link.description.as_ref().map(|text|view!{<p>{localized(text,LANGS[l as usize])}</p>})}
                    </article>
                }).collect_view()}
                {enabled.then(|| view! {
                    <form class="sheet" method="post" action=path.clone()>
                        <h2>{l.text("申请友链","Suggest a site","リンクを申請","申請友鏈")}</h2>
                        <label>{l.text("网站名称","Site name","サイト名","網站名稱")}<input name="name" required minlength="2" maxlength="100"/></label>
                        <label>{l.text("网站地址","Site URL","サイト URL","網站網址")}<input name="url" type="url" required maxlength="500" placeholder="https://"/></label>
                        <label>{l.text("简介","Description","紹介文","簡介")}<input name="description" maxlength="200"/></label>
                        <label>{l.text("图标地址","Logo URL","ロゴ URL","圖示網址")}<input name="logo" type="url" maxlength="500"/></label>
                        {challenge.map(|key|view! {
                            <img width="120" height="40" alt=l.text("验证码","Verification code","認証コード","驗證碼") src=format!("/api/captcha/{key}/image")/>
                            <a href=path.clone()>{l.text("换一张","New image","画像を更新","換一張")}</a>
                            <input name="captcha_key" type="hidden" value=key/>
                            <label>{l.text("输入图中字符","Enter the code","画像の文字を入力","輸入圖中文字")}<input name="captcha_code" required maxlength="4" autocomplete="off"/></label>
                        })}
                        <button class="primary">{l.text("提交申请","Submit for review","申請を送信","提交申請")}</button>
                    </form>
                })}
            </section>
        }.to_html();
        self.document("/friends", title, Scope::Public, html)
    }
}

impl Panel for FriendLink {
    const PATH: &'static str = "/admin/system/friendlinks";
    const ACTIVE: bool = false;
    const BLANK: bool = true;
    fn heading(l: Lang) -> &'static str {
        l.text("友情链接", "Friend links", "相互リンク", "友情連結")
    }
    fn label(&self, l: Lang) -> &str {
        localized(&self.name, LANGS[l as usize])
    }
    fn state(&self, l: Lang, _: bool) -> &'static str {
        match self.status {
            Review::Pending => l.text("待审核", "Pending", "審査待ち", "待審核"),
            Review::Approved => l.text("已通过", "Approved", "承認済み", "已通過"),
            Review::Rejected => l.text("已拒绝", "Rejected", "却下", "已拒絕"),
        }
    }
    fn inputs(&self, l: Lang) -> String {
        let empty = Default::default();
        view!{
            {translations("name",l.text("网站名称","Site name","サイト名","網站名稱"),&self.name)}
            <label>{l.text("网站地址","Site URL","サイト URL","網站位址")}<input type="url" name="url" required maxlength="500" value=self.url.as_str()/></label>
            {translations("description",l.text("简介","Description","説明","簡介"),self.description.as_ref().unwrap_or(&empty))}
            <label>{l.text("图标地址","Logo URL","ロゴ URL","圖示位址")}<input name="logo" maxlength="500" value=self.logo.as_deref().unwrap_or_default()/></label>
            <label>{l.text("审核状态","Review status","審査状況","審核狀態")}
                <select name="status">
                    <option value="pending" selected=self.status==Review::Pending>{l.text("待审核","Pending","審査待ち","待審核")}</option>
                    <option value="approved" selected=self.status==Review::Approved>{l.text("通过并公示","Approve and publish","承認して公開","通過並公示")}</option>
                    <option value="rejected" selected=self.status==Review::Rejected>{l.text("拒绝","Reject","却下","拒絕")}</option>
                </select>
            </label>
            {navigation::blank(l,self.target_blank)}
        }.to_html()
    }
}
