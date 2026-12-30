//! The review step never carries a password into the confirmation form.
use super::*;

#[derive(Default)]
pub struct Review<'a> {
    pub site_name: &'a str,
    pub username: &'a str,
    pub checked: bool,
    pub errors: &'a [&'a str],
    pub has_draft: bool,
}

fn issue(l: Lang, code: &str) -> &'static str {
    match code {
        "USERNAME_INVALID" => l.text(
            "用户名需为 3–20 位英文字母、数字、下划线或短横线，至少含一个字母或数字。",
            "Use 3–20 letters, digits, underscores or hyphens, including a letter or digit.",
            "ユーザー名は英数字を含む半角英数字、_、- の 3～20 文字です。",
            "使用者名稱需為 3–20 位英文字母、數字、底線或短橫線，至少含一個字母或數字。",
        ),
        "PASSWORD_TOO_SHORT" | "PASSWORD_WEAK" => password_hint(l),
        "SITE_NAME_EMPTY" | "SITE_NAME_INVALID" => l.text(
            "站点名称需为 1–80 个字符。",
            "Enter a site name of 1–80 characters.",
            "サイト名を 1～80 文字で入力してください。",
            "網站名稱需為 1–80 個字元。",
        ),
        _ => l.text(
            "请检查站点地址。",
            "Check the site address.",
            "サイトのアドレスを確認してください。",
            "請檢查網站網址。",
        ),
    }
}

fn password_hint(l: Lang) -> &'static str {
    l.text(
        "12–256 个字符，包含大小写英文字母和数字。",
        "Use 12–256 characters with uppercase and lowercase letters and a digit.",
        "英大文字、小文字、数字を含む 12～256 文字で入力してください。",
        "12–256 個字元，包含大小寫英文字母和數字。",
    )
}

impl Page<'_> {
    pub fn setup_review(self, engine: &str, values: Review<'_>) -> String {
        let l = self.lang;
        let title = l.text(
            "创建你的博客",
            "Create your blog",
            "ブログを作成",
            "建立你的部落格",
        );
        let ready = values.checked && values.errors.is_empty();
        let check = l.text("检查配置", "Review settings", "設定を確認", "檢查設定");
        let next = if ready {
            l.text("完成安装", "Finish setup", "セットアップを完了", "完成安裝")
        } else {
            check
        };
        let intro = if ready {
            l.text(
                "预检通过。请重新输入密码，确认后将创建站点和管理员。",
                "Review passed. Re-enter your password to create the site and administrator.",
                "確認が完了しました。パスワードを再入力してサイトと管理者を作成します。",
                "預檢通過。請重新輸入密碼，確認後將建立網站和管理員。",
            )
        } else {
            l.text("先检查站点名称和管理员资料。预检不会创建账号或保存密码。","Check your site name and administrator details. This review creates no account and saves no password.","サイト名と管理者情報を確認します。この段階ではアカウントの作成やパスワードの保存は行いません。","先檢查網站名稱和管理員資料。預檢不會建立帳號或儲存密碼。")
        };
        let discard = l.text(
            "清除向导草稿",
            "Clear setup draft",
            "下書きを消去",
            "清除精靈草稿",
        );
        let content=view!{
            <section class="gate">
                <div class="welcome">
                    <h1>{title}</h1>
                    <p role="status">{intro}</p>
                    <div class="ready"><span></span>{engine}" · "{self.base}</div>
                    {self.base.starts_with("http://").then(||view!{<p>{l.text("公开使用前请启用 HTTPS。","Enable HTTPS before going public.","公開前に HTTPS を有効にしてください。","公開前請啟用 HTTPS。")}</p>})}
                    {values.has_draft.then(||view!{
                        <form method="post" action=l.path("/setup/reset")>
                            <button type="submit">{discard}</button>
                        </form>
                    })}
                </div>
                <form class="sheet" method="post" action=l.path(if ready{"/setup"}else{"/setup/preflight"})>
                    {values.errors.iter().map(|code|view!{<p role="alert" class="error">{issue(l,code)}</p>}).collect_view()}
                    <label>{l.text("站点名称","Site name","サイト名","網站名稱")}
                        <input name="site_name" required maxlength="80" placeholder="Rosetta" value=values.site_name/>
                    </label>
                    <label>{l.text("管理员用户名","Admin username","管理者名","管理員名稱")}
                        <input name="username" required autocomplete="username" minlength="3" maxlength="20" value=values.username/>
                    </label>
                    <label>{l.text("密码","Password","パスワード","密碼")}
                        <input type="password" name="password" required autocomplete="new-password" minlength="12" maxlength="256"/>
                        <small>{password_hint(l)}</small>
                    </label>
                    <button type="submit" class="primary">{next}<span aria-hidden="true">" →"</span></button>
                    {ready.then(||view!{<button type="submit" formaction=l.path("/setup/preflight")>{check}</button>})}
                </form>
            </section>
        }.to_html();
        self.document("/setup", title, Scope::Account, content)
    }
}
