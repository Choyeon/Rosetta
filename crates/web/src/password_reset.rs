use super::*;

pub fn reset_notice(l: Lang) -> &'static str {
    l.text("若该账号存在，重置验证码已发送至其绑定邮箱。如未收到，请联系站点管理员。","If the account exists, a code has been sent to its email address. If it doesn't arrive, contact the site administrator.","アカウントが存在する場合、登録済みメールアドレスに確認コードを送信しました。届かない場合は管理者にお問い合わせください。","若該帳號存在，重設驗證碼已傳送至綁定信箱。若未收到，請聯絡網站管理員。")
}

pub fn reset_done(l: Lang) -> &'static str {
    l.text(
        "密码重置成功，请重新登录。",
        "Password reset. Sign in again.",
        "パスワードを再設定しました。再度ログインしてください。",
        "密碼已重設，請重新登入。",
    )
}

impl Page<'_> {
    pub fn forgot_password(self, account: Option<&str>, error: Option<&str>, done: bool) -> String {
        let l = self.lang;
        let path = "/forgot-password";
        let title = l.text(
            "重置密码",
            "Reset password",
            "パスワードの再設定",
            "重設密碼",
        );
        let content=view!{
            <section class="gate">
                <div class="welcome">
                    <h1>{title}</h1>
                    {register::back(l)}
                </div>
                <div class="sheet">
                    <div inner_html=admin::alert(error)></div>
                    {done.then(||view!{<p role="status">{reset_done(l)}</p>})}
                    {(!done).then(||view!{
                        <form method="post" action=l.path(path)>
                            <label>{l.text("邮箱或用户名","Email or username","メールアドレスまたはユーザー名","信箱或使用者名稱")}
                                <input name="email_or_username" required autocomplete="username" maxlength="255" value=account.unwrap_or_default()/>
                            </label>
                            <button type="submit" class="primary">{if account.is_some(){
                                l.text("重新发送","Resend code","再送信","重新傳送")
                            }else{l.text("发送验证码","Send code","確認コードを送信","傳送驗證碼")}}</button>
                        </form>
                    })}
                    {account.map(|name|view!{
                        <p role="status">{reset_notice(l)}</p>
                        <form method="post" action=l.path("/forgot-password/confirm")>
                            <input type="hidden" name="token_or_email" value=name/>
                            <label>{l.text("六位验证码","Six-digit code","6 桁の確認コード","六位驗證碼")}
                                <input name="code" inputmode="numeric" pattern="[0-9]{6}" maxlength="6" autocomplete="one-time-code" required/>
                                <small>{l.text("验证码 15 分钟有效，重新发送后请用最新一封。","Codes expire in 15 minutes. Use the latest email after resending.","有効期限は15分です。再送後は最新のメールを使ってください。","驗證碼 15 分鐘內有效，重送後請用最新一封。")}</small>
                            </label>
                            {register::passwords(l,"new_password")}
                            <button type="submit" class="primary">{title}</button>
                        </form>
                    })}
                </div>
            </section>
        }.to_html();
        self.document(path, title, Scope::Account, content)
    }
}
