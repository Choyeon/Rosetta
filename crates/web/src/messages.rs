//! Script-free inbox. All user content is plain text, including previews.
use super::*;
use rosetta_database::messages::{Conversation, Page as List, Peer, Thread};

pub const MESSAGES: &str = "/account/messages";

pub fn message_path(id: i64, page: u32) -> String {
    if page > 1 {
        format!("{MESSAGES}?to={id}&thread_page={page}")
    } else {
        format!("{MESSAGES}?to={id}")
    }
}

pub(super) fn title(l: Lang) -> &'static str {
    l.text("私信", "Messages", "メッセージ", "私訊")
}

fn label(l: Lang, peer: &Peer) -> &str {
    if peer.available {
        peer.nickname
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&peer.username)
    } else {
        l.text(
            "用户不可用",
            "User unavailable",
            "利用できないユーザー",
            "使用者無法接收私訊",
        )
    }
}

fn unread(l: Lang, n: i64) -> String {
    match l {
        Lang::Zh => format!("未读 {n} 条"),
        Lang::En => format!("{n} unread"),
        Lang::Ja => format!("未読 {n} 件"),
        Lang::Hant => format!("未讀 {n} 則"),
    }
}

fn fields(peer: i64, confirm: String, page: i64) -> impl IntoView {
    view! {
        <input type="hidden" name="peer" value=peer/>
        <input type="hidden" name="confirm" value=confirm/>
        <input type="hidden" name="page" value=page/>
    }
}

fn thread(l: Lang, t: &Thread, key: &str) -> String {
    let peer = &t.other_user;
    let name = label(l, peer);
    let page = t.messages.page as u32;
    let me = l.text("我", "Me", "自分", "我");
    let rows=t.messages.items.iter().map(|m|{
        let at=m.created_at.as_str();
        view!{
            <li class=if m.is_mine {"sent"}else{"received"}>
                <article>
                    <div class="meta">
                        <bdi>{if m.is_mine {me}else{name}}</bdi>
                        <time datetime=at>{at.get(..16).unwrap_or(at).replace('T'," ")}" UTC"</time>
                        {(m.is_mine && m.is_read).then(||l.text("已读","Read","既読","已讀"))}
                    </div>
                    <p dir="auto">{m.content.as_str()}</p>
                </article>
            </li>
        }
    }).collect_view();
    view!{
        <a class="back" href=l.path(MESSAGES)>"← "{title(l)}</a>
        <h2><bdi>{name}</bdi></h2>
        <nav class="pagination">
            {(t.messages.page<t.messages.total_pages && page<u32::MAX).then(||view!{
                <a href=l.path(&message_path(peer.id,page+1))>{l.text("更早的消息","Older messages","以前のメッセージ","更早的訊息")}</a>
            })}
            {(page>1).then(||view!{
                <a href=l.path(&message_path(peer.id,page-1))>{l.text("更新的消息","Newer messages","新しいメッセージ","較新的訊息")}</a>
            })}
        </nav>
        {(t.messages.total==0).then(||view!{<p class="muted">{l.text("还没有消息。","No messages yet.","メッセージはまだありません。","尚無訊息。")}</p>})}
        <ol class="messages-list">{rows}</ol>
        {peer.available.then(||view!{
            <form method="post" action=l.path(MESSAGES) class="message-compose">
                {fields(peer.id,key.to_owned(),1)}
                <label for="new-message">{l.text("写私信（最多 5000 字）","Message (up to 5,000 characters)","本文（5000文字まで）","寫私訊（最多 5000 字）")}</label>
                <textarea id="new-message" name="content" rows="4" required dir="auto"></textarea>
                <button type="submit" name="action" value="send">{l.text("发送","Send","送信","傳送")}</button>
            </form>
        })}
    }.to_html()
}

fn conversations(l: Lang, peers: &List<Conversation>, key: impl Fn(i64) -> String) -> String {
    let rows=peers.items.iter().map(|c|{
        let id=c.user.id;
        let at=c.last_message.created_at.as_str();
        view!{
            <li>
                <a href=l.path(&message_path(id,1))>
                    <bdi>{label(l,&c.user)}</bdi>
                    {(c.unread_count>0).then(||view!{<strong>" · "{unread(l,c.unread_count)}</strong>})}
                    <p dir="auto">{c.last_message.is_mine.then(||l.text("我 · ","Me · ","自分 · ","我 · "))}{c.last_message.content.as_str()}</p>
                    <time class="muted" datetime=at>{at.get(..16).unwrap_or(at).replace('T'," ")}" UTC"</time>
                </a>
                {(c.unread_count>0).then(||view!{
                    <form method="post" action=l.path(MESSAGES)>
                        {fields(id,key(id),peers.page)}
                        <button type="submit" class="secondary" name="action" value="read">
                            {l.text("标记已读","Mark read","既読にする","標為已讀")}
                        </button>
                    </form>
                })}
            </li>
        }
    }).collect_view();
    view!{
        {(peers.total==0).then(||view!{<p class="muted">{l.text("还没有会话。","No conversations yet.","会話はまだありません。","尚無對話。")}</p>})}
        <ul class="messages-list">{rows}</ul>
        <div inner_html=pagination(l,MESSAGES,peers.page as u32,peers.page<peers.total_pages && peers.page<i64::from(u32::MAX))></div>
    }.to_html()
}

impl Page<'_> {
    pub fn messages(
        self,
        peers: &List<Conversation>,
        selected: Option<(&Thread, &str)>,
        total: i64,
        key: impl Fn(i64) -> String,
    ) -> String {
        let l = self.lang;
        let (path, body) = match selected {
            Some((t, k)) => (
                message_path(t.other_user.id, t.messages.page as u32),
                thread(l, t, k),
            ),
            None => (
                list_path(MESSAGES, peers.page as u32),
                conversations(l, peers, key),
            ),
        };
        let content = view! {
            <section class="manager members inbox">
                <a class="back" href=l.path("/account")>{users::account(l)}</a>
                <h1>{title(l)}<small>{unread(l,total)}</small></h1>
                <div inner_html=body></div>
            </section>
        }
        .to_html();
        self.document(&path, title(l), Scope::Account, content)
    }

    pub fn message_error(self, error: &str) -> String {
        let l = self.lang;
        let body=view!{
            <section class="manager members inbox">
                <h1>{title(l)}</h1>
                <p role="alert">{error}</p>
                <a href=l.path(MESSAGES)>{l.text("返回会话列表","Back to messages","会話一覧へ","返回對話清單")}</a>
            </section>
        }.to_html();
        self.document(MESSAGES, title(l), Scope::Account, body)
    }
}
