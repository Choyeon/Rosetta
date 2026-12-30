use super::*;

pub fn password_hint(l: Lang) -> &'static str {
    l.text(
        "使用 12 至 128 个字符，包含大小写英文字母和数字。",
        "Use 12–128 characters with uppercase and lowercase letters and a number.",
        "12～128 文字で英大文字・小文字・数字を含めてください。",
        "使用 12 至 128 個字元，包含大小寫英文字母和數字。",
    )
}

fn heading(l: Lang) -> &'static str {
    l.text("创建账户", "Create account", "アカウント作成", "建立帳號")
}

pub(super) fn links(l: Lang) -> impl IntoView {
    view! {
        <a href=l.path("/register")>{heading(l)}</a>
        <a href=l.path("/forgot-password")>{l.text("忘记密码？","Forgot password?","パスワードをお忘れですか？","忘記密碼？")}</a>
    }
}

pub(super) fn passwords(l: Lang, name: &'static str) -> impl IntoView {
    view! {
        <label>{l.text("新密码","New password","新しいパスワード","新密碼")}
            <input type="password" name=name autocomplete="new-password" minlength="12" maxlength="128" required/>
            <small>{password_hint(l)}</small>
        </label>
        <label>{l.text("确认密码","Confirm password","パスワードの確認","確認密碼")}
            <input type="password" name="confirm_password" autocomplete="new-password" minlength="12" maxlength="128" required/>
        </label>
    }
}

pub(super) fn back(l: Lang) -> impl IntoView {
    view! { <a href=l.path("/login")>{l.text("返回登录","Back to sign in","ログインに戻る","返回登入")}</a> }
}

impl Page<'_> {
    pub fn registration(self, open: bool, error: Option<&str>) -> String {
        let l = self.lang;
        let title = heading(l);
        let path = "/register";
        let content=view! {
            <section class="gate">
                <div class="welcome"><h1>{title}</h1>{back(l)}</div>
                <div class="sheet">
                    <div inner_html=admin::alert(error)></div>
                    {open.then(||view!{
                        <form method="post" action=l.path(path)>
                            <label>{l.text("昵称","Nickname","ニックネーム","暱稱")}
                                <input name="nickname" autocomplete="nickname" maxlength="50" required/>
                            </label>
                            <label>{l.text("邮箱","Email","メールアドレス","電子郵件")}
                                <input type="email" name="email" autocomplete="email" maxlength="254" required/>
                            </label>
                            <label>{l.text("用户名","Username","ユーザー名","使用者名稱")}
                                <input name="username" autocomplete="username" minlength="3" maxlength="64"/>
                                <small>{l.text("留空时从邮箱前缀生成。可用英文字母、数字、下划线和连字符。","Leave blank to use your email prefix. Letters, numbers, underscores and hyphens only.","空欄ならメールアドレスから作成します。英数字、下線、ハイフンのみ。","留空時從信箱前綴產生。可用英文字母、數字、底線和連字號。")}</small>
                            </label>
                            {passwords(l,"password")}
                            <label><input type="checkbox" name="consent" value="yes" required/>
                                {l.text("我同意服务条款和隐私政策","I agree to the terms and privacy policy","利用規約とプライバシーポリシーに同意します","我同意服務條款和隱私政策")}
                            </label>
                            <button class="primary" type="submit">{title}</button>
                        </form>
                    })}
                </div>
            </section>
        }.to_html();
        self.document(path, title, Scope::Account, content)
    }
}
