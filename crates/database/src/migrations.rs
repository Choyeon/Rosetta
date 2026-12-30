//! Identify an installation before issuing DDL. A migration owns the version
//! change as well as its new tables, and all pending steps commit together.

use anyhow::{Context, Result, ensure};

use super::{Backend, Database};

// Include views and triggers in the inventory so they cannot masquerade as
// ordinary tables or make an unrelated database look empty.
const SQLITE_LAYOUT: &str = "
    SELECT s.name, CASE WHEN s.type = 'table' THEN
        (SELECT group_concat(name || ':' || lower(type), ',' ORDER BY cid)
         FROM pragma_table_xinfo(s.name))
        ELSE s.type END
    FROM sqlite_schema AS s
    WHERE s.name NOT GLOB 'sqlite_*' AND s.type <> 'index'";

const POSTGRES_LAYOUT: &str = "
    SELECT t.relname::text, CASE WHEN t.relkind = 'r' THEN
        (SELECT string_agg(a.attname || ':' || format_type(a.atttypid, a.atttypmod),
                           ',' ORDER BY a.attnum)
         FROM pg_catalog.pg_attribute AS a
         WHERE a.attrelid = t.oid AND a.attnum > 0 AND NOT a.attisdropped)
        ELSE t.relkind::text END
    FROM pg_catalog.pg_class AS t
    WHERE t.relnamespace = current_schema()::regnamespace
      AND t.relkind IN ('r', 'p', 'v', 'm', 'f')";

fn identify(backend: &Backend, layout: &[(String, String)]) -> Result<usize> {
    if layout.is_empty() {
        return Ok(0);
    }
    let has = |name: &str, definition: &str| {
        layout
            .iter()
            .any(|(table, columns)| table == name && columns == definition)
    };
    let (users, posts) = match backend {
        Backend::Sqlite(_) => (
            "id:integer,username:text,password_hash:text",
            "id:integer,author_id:integer,slug:text,title:text,body:text,excerpt:text,word_count:integer,published_at:text",
        ),
        Backend::Postgres(_) => (
            "id:bigint,username:text,password_hash:text",
            "id:bigint,author_id:bigint,slug:text,title:text,body:text,excerpt:text,word_count:bigint,published_at:timestamp with time zone",
        ),
    };
    let messages = layout.iter().any(|(name, _)| name == "private_messages");
    let notifications = messages || layout.iter().any(|(name, _)| name == "notifications");
    let reports = notifications || layout.iter().any(|(name, _)| name == "comment_reports");
    let guests = reports
        && layout
            .iter()
            .any(|(name, cols)| name == "posts" && cols.contains(",allow_comments:boolean"));
    let gate = if guests {
        ",allow_comments:boolean"
    } else {
        ""
    };
    let marker = if guests {
        ",reported_at:text,guest_network:text,author_website:text,author_email:text,qq:text,github:text,avatar_source:text"
    } else if reports {
        ",reported_at:text"
    } else {
        ""
    };
    let reactions = reports || layout.len() == 27;
    let recycled = reactions || layout.len() == 26;
    let trash = concat!(
        "id:bigint,comment_id:bigint,deleted_by_id:bigint,deleted_at:text,expires_at:text,",
        "post_id:bigint,trash_id:bigint,slug:text,user_id:bigint,author_name:text,content:text,",
        "status:text,created_at:text,version:bigint,is_pinned:boolean,updated_at:text"
    );
    let counted = recycled
        && has(
            "comment_trash",
            &format!("{trash},parent_id:bigint,likes_count:bigint{marker}"),
        );
    let replies =
        counted || (recycled && has("comment_trash", &format!("{trash},parent_id:bigint")));
    ensure!(
        !recycled || replies || has("comment_trash", trash),
        "unexpected comment trash layout"
    );
    let comments = recycled || layout.len() == 25;
    let moderated = if comments {
        let id = match backend {
            Backend::Sqlite(_) => "integer",
            Backend::Postgres(_) => "bigint",
        };
        if messages {
            ensure!(
                has(
                    "private_messages",
                    &format!(
                        "id:{id},sender_id:bigint,recipient_id:bigint,content:text,created_at:text,is_read:boolean"
                    )
                ),
                "unexpected private messages layout"
            );
        }
        if notifications {
            ensure!(
                guests
                    && has(
                        "notifications",
                        &format!(
                            "id:{id},recipient_id:bigint,comment_id:bigint,archived_comment_id:bigint,verb:text,is_read:boolean"
                        )
                    ),
                "unexpected notifications layout"
            );
        }
        if reports {
            ensure!(
                has(
                    "comment_reports",
                    &format!(
                        "id:{id},comment_id:bigint,archived_comment_id:bigint,reporter_user_id:bigint,reporter_ip:text,reason:text,detail:text,status:text,created_at:text,handled_at:text,handled_by_id:bigint"
                    )
                ),
                "unexpected comment reports layout"
            );
        }
        if reactions {
            ensure!(
                counted
                    && has(
                        "comment_reactions",
                        &format!(
                            "id:{id},comment_id:bigint,archived_comment_id:bigint,user_id:bigint,emoji:text,created_at:text"
                        )
                    ),
                "unexpected comment reactions layout"
            );
        }
        let base = format!(
            "id:{id},user_id:bigint,post_id:bigint,trash_id:bigint,author_name:text,content:text,status:text,created_at:text"
        );
        let parent = if counted {
            ",parent_id:bigint,likes_count:bigint"
        } else if replies {
            ",parent_id:bigint"
        } else {
            ""
        };
        let upgraded = has(
            "comments",
            &format!("{base},version:bigint,is_pinned:boolean,updated_at:text{parent}{marker}"),
        );
        ensure!(
            upgraded || has("comments", &base),
            "unexpected comments layout"
        );
        upgraded
    } else {
        false
    };
    let folders = comments || layout.len() == 24;
    let favorites = folders || layout.len() == 23;
    if favorites {
        let id = match backend {
            Backend::Sqlite(_) => "integer",
            Backend::Postgres(_) => "bigint",
        };
        let extra = if folders {
            ensure!(
                has(
                    "favorite_folders",
                    &format!(
                        "id:{id},user_id:bigint,name:text,description:text,is_public:boolean,sort_order:integer,created_at:text"
                    )
                ),
                "unexpected favorite folders layout"
            );
            ",folder_id:bigint"
        } else {
            ""
        };
        ensure!(
            has(
                "favorites",
                &format!(
                    "id:{id},user_id:bigint,post_id:bigint,trash_id:bigint,created_at:text,note:text{extra}"
                )
            ),
            "unexpected favorites layout"
        );
    }
    let likes = favorites || layout.len() == 22;
    if likes {
        ensure!(
            has(
                "post_likes",
                "user_id:bigint,post_id:bigint,trash_id:bigint"
            ),
            "unexpected likes layout"
        );
    }
    let history = likes || layout.len() == 21;
    if history {
        let id = match backend {
            Backend::Sqlite(_) => "integer",
            Backend::Postgres(_) => "bigint",
        };
        ensure!(
            has(
                "reading_history",
                &format!("id:{id},user_id:bigint,post_id:bigint,trash_id:bigint,viewed_at:text")
            ),
            "unexpected reading history layout"
        );
    }
    let covers = history || layout.len() == 20;
    if covers {
        ensure!(
            has(
                "user_covers",
                "user_id:bigint,pending:boolean,url:text,jpeg:bytea"
            ),
            "unexpected cover layout"
        );
    }
    let avatars = covers || layout.len() == 19;
    if avatars {
        ensure!(
            has(
                "user_avatars",
                "user_id:bigint,pending:boolean,url:text,jpeg:bytea"
            ),
            "unexpected avatar layout"
        );
    }
    let titles = avatars || layout.len() == 18;
    let preferences = titles || layout.len() == 16;
    let batch = preferences || layout.len() == 15;
    let access = format!("{users},role:text,is_active:boolean,is_banned:boolean,version:bigint");
    let profile_fields = format!(
        "{access},session_version:bigint,nickname:text,email:text,bio:text,website:text,github:text,qq:text,avatar:text,cover_image:text,avatar_source:text"
    );
    if titles {
        ensure!(
            has("title_clock", "id:integer,last_id:bigint")
                && has(
                    "user_titles",
                    "id:bigint,version:bigint,name:text,color:text,icon:text,description:text,created_at:text"
                ),
            "unexpected title layout"
        );
    }
    if preferences {
        let extra = if titles {
            ",title_id:bigint,title_version:bigint"
        } else {
            ""
        };
        ensure!(
            has("users", &format!("{profile_fields},created_at:text{extra}"))
                && has(
                    "user_preferences",
                    concat!(
                        "user_id:bigint,version:bigint,public_profile:boolean,show_email:boolean,",
                        "show_posts:boolean,show_comments:boolean,show_stats:boolean,",
                        "show_social_links:boolean,theme:text,notify_by_email:boolean"
                    )
                ),
            "unexpected preferences layout"
        );
    }
    let profiles = preferences || (batch && has("users", &profile_fields));
    let accounts = profiles || (batch && has("users", &access));
    let lifecycle = batch || layout.len() == 13;
    let posts = if batch {
        format!("{posts},generation:bigint,withdrawn:boolean,is_pinned:boolean")
    } else if lifecycle {
        format!("{posts},generation:bigint,withdrawn:boolean")
    } else {
        posts.to_owned()
    };
    let series_id = match backend {
        Backend::Sqlite(_) => "series_id:bigint,series_order:integer",
        Backend::Postgres(_) => "series_id:bigint,series_order:bigint",
    };
    let views = covers
        && (has("posts", &format!("{posts},views:bigint{gate}"))
            || has("posts", &format!("{posts},views:bigint{gate},{series_id}")));
    let posts = if views {
        format!("{posts},views:bigint{gate}")
    } else {
        posts
    };
    let series_layout = match backend {
        Backend::Sqlite(_) => {
            "id:integer,title:text,title_en:text,title_ja:text,title_zh_hant:text,description:text,description_en:text,description_ja:text,description_zh_hant:text,slug:text,cover_image:text,is_active:boolean,sort_order:integer,created_at:text,updated_at:text"
        }
        Backend::Postgres(_) => {
            "id:bigint,title:text,title_en:text,title_ja:text,title_zh_hant:text,description:text,description_en:text,description_ja:text,description_zh_hant:text,slug:text,cover_image:text,is_active:boolean,sort_order:bigint,created_at:text,updated_at:text"
        }
    };
    let series = if layout.iter().any(|(name, _)| name == "post_series") {
        ensure!(
            messages && guests && has("post_series", series_layout),
            "unexpected post series layout"
        );
        ensure!(
            has("posts", &format!("{posts},{series_id}")),
            "posts missing series columns"
        );
        true
    } else {
        false
    };
    let posts = if series {
        format!("{posts},{series_id}")
    } else {
        posts
    };
    ensure!(
        has("site", "id:integer,name:text")
            && (accounts || has("users", users))
            && has("posts", &posts),
        "refusing legacy or unrecognized database"
    );
    if layout.len() == 4 && has("rosetta_rust_schema", "version:integer") {
        return Ok(1);
    }
    ensure!(
        matches!(
            layout.len(),
            6 | 7
                | 10
                | 13
                | 15
                | 16
                | 18
                | 19
                | 20
                | 21
                | 22
                | 23
                | 24
                | 25
                | 26
                | 27
                | 28
                | 29
                | 30
                | 31
                | 32
                | 33
                | 35
                | 36
                | 41
                | 45
                | 47
                | 49
                | 51
                | 53
        ) && has("rosetta_rust_schema", "id:integer,version:integer")
            && has(
                "terms",
                "kind:text,slug:text,name:text,name_en:text,name_ja:text,name_zh_hant:text"
            )
            && has("post_terms", "post_slug:text,kind:text,term_slug:text"),
        "unexpected Rosetta database layout"
    );
    if layout.len() == 6 {
        return Ok(2);
    }
    let revisions = match backend {
        Backend::Sqlite(_) => {
            "id:integer,post_slug:text,revision_number:integer,title:text,body:text,word_count:integer,saved_at:text"
        }
        Backend::Postgres(_) => {
            "id:bigint,post_slug:text,revision_number:bigint,title:text,body:text,word_count:bigint,saved_at:timestamp with time zone"
        }
    };
    ensure!(
        has("post_revisions", revisions),
        "unexpected revisions layout"
    );
    if layout.len() == 7 {
        return Ok(3);
    }
    let drafts = "slug:text,author_id:bigint,post_slug:text,base_version:text,version:bigint,title:text,body:text,saved_at:text";
    let scheduled_layout = if series {
        format!("{drafts},scheduled_at:text,{series_id}")
    } else {
        format!("{drafts},scheduled_at:text")
    };
    let scheduled = lifecycle && has("post_drafts", &scheduled_layout);
    ensure!(!series || scheduled, "unexpected draft series layout");
    ensure!(
        has("draft_clock", "id:integer,version:bigint")
            && (scheduled || has("post_drafts", drafts))
            && has("draft_terms", "post_slug:text,kind:text,term_slug:text"),
        "unexpected drafts layout"
    );
    if !lifecycle {
        return Ok(4);
    }
    let keys = "id:bigint,slug:text,revision:bigint,pending_pin:boolean";
    let creation = folders && has("post_keys", &format!("{keys},created_at:text"));
    if batch {
        ensure!(
            scheduled
                && (creation || has("post_keys", keys))
                && has("term_keys", "id:bigint,kind:text,slug:text"),
            "unexpected batch layout"
        );
    }
    let trash = concat!(
        "id:bigint,slug:text,deleted_at:text,expires_at:text,published:boolean,author_id:bigint,",
        "title:text,body:text,excerpt:text,word_count:bigint,published_at:text,",
        "draft_author_id:bigint,draft_title:text,draft_body:text,draft_saved_at:text,base_version:text"
    );
    let trash = if creation {
        format!("{trash},is_pinned:boolean,views:bigint,created_at:text{gate}")
    } else if views {
        format!("{trash},is_pinned:boolean,views:bigint")
    } else if batch {
        format!("{trash},is_pinned:boolean")
    } else {
        trash.to_owned()
    };
    let trash = if series {
        format!(
            "{trash},{series_id},{}",
            series_id.replace("series_", "draft_series_")
        )
    } else {
        trash
    };
    ensure!(
        has("post_trash", &trash)
            && has(
                "trash_terms",
                "trash_id:bigint,draft:boolean,kind:text,term_slug:text"
            )
            && has(
                "trash_revisions",
                "trash_id:bigint,id:bigint,revision_number:bigint,title:text,body:text,word_count:bigint,saved_at:text"
            ),
        "unexpected trash layout"
    );
    ensure!(!history || views, "history requires view counts");
    ensure!(!comments || creation, "comments require article keys");
    ensure!(!recycled || moderated, "comment trash requires moderation");
    let seo = layout.iter().any(|(name, _)| name == "seo_settings");
    let media = layout.iter().any(|(name, _)| name == "media");
    let gallery = layout
        .iter()
        .any(|(name, _)| name == "albums" || name == "photos");
    let entries = layout.iter().any(|(name, _)| name == "content_entries");
    ensure!(!entries || gallery, "content entries require schema 33");
    let interaction = layout.iter().any(|(name, _)| name == "activities");
    ensure!(!interaction || entries, "interactions require schema 34");
    let content_model = layout.iter().any(|(name, _)| name == "standalone_pages");
    ensure!(
        !content_model || interaction,
        "content model requires schema 36"
    );
    let webhooks = layout.iter().any(|(name, _)| name == "webhook_endpoints");
    ensure!(!webhooks || content_model, "webhooks require schema 37");
    let guestbook = layout.iter().any(|(name, _)| name == "guestbook_entries");
    ensure!(!guestbook || webhooks, "guestbook requires schema 40");
    let plugins = layout.iter().any(|(name, _)| name == "plugins");
    ensure!(!plugins || guestbook, "plugins require schema 41");
    let themes = layout.iter().any(|(name, _)| name == "themes");
    ensure!(!themes || plugins, "themes require schema 42");
    let extra_tables = usize::from(webhooks) * 2
        + usize::from(themes) * 2
        + usize::from(plugins) * 2
        + usize::from(guestbook) * 2
        + usize::from(gallery) * 2
        + usize::from(entries)
        + usize::from(interaction) * 5
        + usize::from(content_model) * 4;
    if series || seo {
        ensure!(
            series
                && layout.len() == 31 + usize::from(seo) + usize::from(media) + extra_tables
                && (!seo || has("seo_settings", "name:text,value:text")),
            "unexpected SEO settings layout"
        );
    }
    let media_layout = match backend {
        Backend::Sqlite(_) => {
            "id:integer,category:text,storage_name:text,filename:text,file_type:text,mime_type:text,file_size:integer,title:text,alt_text:text,description:text,width:integer,height:integer,sizes:text,content:blob,uploaded_by_id:bigint,created_at:text,updated_at:text"
        }
        Backend::Postgres(_) => {
            "id:bigint,category:text,storage_name:text,filename:text,file_type:text,mime_type:text,file_size:bigint,title:text,alt_text:text,description:text,width:bigint,height:bigint,sizes:text,content:bytea,uploaded_by_id:bigint,created_at:text,updated_at:text"
        }
    };
    if media {
        ensure!(
            seo && layout.len() == 33 + extra_tables && has("media", media_layout),
            "unexpected media layout"
        );
    }
    if gallery {
        let id = match backend {
            Backend::Sqlite(_) => "integer",
            Backend::Postgres(_) => "bigint",
        };
        ensure!(
            media
                && has(
                    "albums",
                    &format!(
                        "id:{id},author_id:bigint,title:text,description:text,cover:text,sort_order:bigint,is_published:boolean,created_at:text,updated_at:text"
                    )
                )
                && has(
                    "photos",
                    &format!(
                        "id:{id},album_id:bigint,title:text,description:text,url:text,sort_order:bigint,created_at:text"
                    )
                ),
            "unexpected gallery layout"
        );
        if entries {
            ensure!(
                has(
                    "content_entries",
                    &format!(
                        "id:{id},channel:text,fields:text,is_active:boolean,sort_order:bigint,start_time:text,end_time:text,created_at:text,updated_at:text,revision:bigint"
                    )
                ),
                "unexpected content entries layout"
            );
            if interaction {
                ensure!(
                    has(
                        "activities",
                        &format!(
                            "id:{id},author_id:bigint,content:text,kind:text,is_published:boolean,likes_count:bigint,created_at:text,updated_at:text"
                        )
                    ) && has(
                        "polls",
                        &format!(
                            "id:{id},title:text,description:text,post_id:bigint,is_active:boolean,allow_multiple:boolean,show_results:boolean,created_at:text"
                        )
                    ) && has(
                        "poll_choices",
                        &format!("id:{id},poll_id:bigint,label:text,position:bigint")
                    ) && has(
                        "poll_ballots",
                        &format!("id:{id},poll_id:bigint,user_id:bigint")
                    ) && has("poll_votes", "ballot_id:bigint,choice_id:bigint"),
                    "unexpected interaction layout"
                );
                if content_model {
                    ensure!(
                        has(
                            "standalone_pages",
                            &format!(
                                "id:{id},slug:text,title:text,content:text,status:text,created_at:text,updated_at:text,revision:bigint"
                            )
                        ) && has(
                            "page_trash",
                            &format!(
                                "id:{id},page_id:bigint,slug:text,title:text,content:text,status:text,deleted_by_id:bigint,deleted_at:text,expires_at:bigint"
                            )
                        ) && has(
                            "content_types",
                            &format!(
                                "id:{id},key:text,name:text,icon:text,description:text,fields:text,revision:bigint"
                            )
                        ) && has("post_content_types", "post_id:bigint,type_id:bigint"),
                        "unexpected content model layout"
                    );
                    if webhooks {
                        ensure!(
                            has(
                                "webhook_endpoints",
                                &format!(
                                    "id:{id},name:text,url:text,provider:text,events:text,active:boolean,secret_digest:text,created_by_id:bigint,created_at:text,updated_at:text"
                                )
                            ) && has(
                                "webhook_deliveries",
                                &format!(
                                    "id:{id},endpoint_id:bigint,event_type:text,payload:text,status_code:bigint,error:text,response_body:text,delivered_at:text,created_at:text"
                                )
                            ),
                            "unexpected webhook layout"
                        );
                        if guestbook {
                            ensure!(
                                has(
                                    "guestbook_entries",
                                    &format!(
                                        "id:{id},user_id:bigint,author_name:text,author_email:text,author_website:text,avatar_source:text,network:text,content:text,status:text,is_pinned:boolean,is_featured:boolean,likes_count:bigint,created_at:text,deleted_at:text"
                                    )
                                ) && has(
                                    "guestbook_audit",
                                    &format!(
                                        "id:{id},actor_id:bigint,entry_id:bigint,action:text,created_at:text"
                                    )
                                ),
                                "unexpected guestbook layout"
                            );
                            if plugins {
                                ensure!(
                                    has(
                                        "plugins",
                                        &format!(
                                            "id:{id},slug:text,manifest:text,source:text,status:text,settings:text,installed_at:text,updated_at:text,activated_at:text"
                                        )
                                    ) && has(
                                        "plugin_audit",
                                        &format!(
                                            "id:{id},actor_id:bigint,slug:text,action:text,created_at:text"
                                        )
                                    ),
                                    "unexpected plugins layout"
                                );
                                if themes {
                                    ensure!(
                                        has(
                                            "themes",
                                            &format!(
                                                "id:{id},slug:text,manifest:text,source:text,mods:text,active_slot:bigint,installed_at:text,updated_at:text,activated_at:text"
                                            )
                                        ) && has(
                                            "theme_audit",
                                            &format!(
                                                "id:{id},actor_id:bigint,slug:text,action:text,created_at:text"
                                            )
                                        ),
                                        "unexpected themes layout"
                                    );
                                    return Ok(44);
                                }
                                return Ok(42);
                            }
                            return Ok(41);
                        }
                        return Ok(40);
                    }
                    return Ok(37);
                }
                return Ok(36);
            }
            return Ok(34);
        }
        return Ok(33);
    }
    Ok(if media {
        32
    } else if seo {
        31
    } else if series {
        30
    } else if messages {
        29
    } else if notifications {
        28
    } else if guests {
        27
    } else if reports {
        26
    } else if reactions {
        25
    } else if counted {
        24
    } else if replies {
        23
    } else if recycled {
        22
    } else if moderated {
        21
    } else if comments {
        20
    } else if creation {
        19
    } else if folders {
        18
    } else if favorites {
        17
    } else if likes {
        16
    } else if history {
        15
    } else if views {
        14
    } else if covers {
        13
    } else if avatars {
        12
    } else if titles {
        11
    } else if preferences {
        10
    } else if profiles {
        9
    } else if accounts {
        8
    } else if batch {
        7
    } else if scheduled {
        6
    } else {
        5
    })
}

impl Database {
    pub(super) async fn initialize(&self, require_install: bool) -> Result<()> {
        // Serialize the initial inventory too. Two concurrent first boots must
        // not both decide that the database is empty.
        let (begin, inventory, initial, revisions) = match &self.0 {
            Backend::Sqlite(_) => (
                "BEGIN IMMEDIATE",
                SQLITE_LAYOUT,
                include_str!("../migrations/sqlite/0001_initial.sql"),
                include_str!("../migrations/sqlite/0003_revisions.sql"),
            ),
            Backend::Postgres(_) => (
                "BEGIN",
                POSTGRES_LAYOUT,
                include_str!("../migrations/postgres/0001_initial.sql"),
                include_str!("../migrations/postgres/0003_revisions.sql"),
            ),
        };
        let migrations = [
            initial,
            include_str!("../migrations/0002_taxonomies.sql"),
            revisions,
            include_str!("../migrations/0004_drafts.sql"),
            include_str!("../migrations/0005_post_lifecycle.sql"),
            include_str!("../migrations/0006_scheduled_posts.sql"),
            include_str!("../migrations/0007_batch.sql"),
            include_str!("../migrations/0008_users.sql"),
            include_str!("../migrations/0009_profiles.sql"),
            include_str!("../migrations/0010_preferences.sql"),
            include_str!("../migrations/0011_titles.sql"),
            include_str!("../migrations/0012_avatars.sql"),
            include_str!("../migrations/0013_covers.sql"),
            include_str!("../migrations/0014_post_views.sql"),
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0015_reading_history.sql"),
                Backend::Postgres(_) => {
                    include_str!("../migrations/postgres/0015_reading_history.sql")
                }
            },
            include_str!("../migrations/0016_post_likes.sql"),
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0017_favorites.sql"),
                Backend::Postgres(_) => include_str!("../migrations/postgres/0017_favorites.sql"),
            },
            match self.0 {
                Backend::Sqlite(_) => {
                    include_str!("../migrations/sqlite/0018_favorite_folders.sql")
                }
                Backend::Postgres(_) => {
                    include_str!("../migrations/postgres/0018_favorite_folders.sql")
                }
            },
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0019_post_creation.sql"),
                Backend::Postgres(_) => {
                    include_str!("../migrations/postgres/0019_post_creation.sql")
                }
            },
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0020_comments.sql"),
                Backend::Postgres(_) => include_str!("../migrations/postgres/0020_comments.sql"),
            },
            include_str!("../migrations/0021_comment_moderation.sql"),
            include_str!("../migrations/0022_comment_trash.sql"),
            include_str!("../migrations/0023_comment_replies.sql"),
            include_str!("../migrations/0024_comment_likes.sql"),
            match self.0 {
                Backend::Sqlite(_) => {
                    include_str!("../migrations/sqlite/0025_comment_reactions.sql")
                }
                Backend::Postgres(_) => {
                    include_str!("../migrations/postgres/0025_comment_reactions.sql")
                }
            },
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0026_comment_reports.sql"),
                Backend::Postgres(_) => {
                    include_str!("../migrations/postgres/0026_comment_reports.sql")
                }
            },
            include_str!("../migrations/0027_guest_comments.sql"),
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0028_notifications.sql"),
                Backend::Postgres(_) => {
                    include_str!("../migrations/postgres/0028_notifications.sql")
                }
            },
            match self.0 {
                Backend::Sqlite(_) => {
                    include_str!("../migrations/sqlite/0029_private_messages.sql")
                }
                Backend::Postgres(_) => {
                    include_str!("../migrations/postgres/0029_private_messages.sql")
                }
            },
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0030_post_series.sql"),
                Backend::Postgres(_) => include_str!("../migrations/postgres/0030_post_series.sql"),
            },
            include_str!("../migrations/0031_seo_settings.sql"),
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0032_media.sql"),
                Backend::Postgres(_) => include_str!("../migrations/postgres/0032_media.sql"),
            },
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0033_gallery.sql"),
                Backend::Postgres(_) => include_str!("../migrations/postgres/0033_gallery.sql"),
            },
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0034_content_entries.sql"),
                Backend::Postgres(_) => {
                    include_str!("../migrations/postgres/0034_content_entries.sql")
                }
            },
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0036_interaction.sql"),
                Backend::Postgres(_) => include_str!("../migrations/postgres/0036_interaction.sql"),
            },
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0037_content_model.sql"),
                Backend::Postgres(_) => {
                    include_str!("../migrations/postgres/0037_content_model.sql")
                }
            },
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0040_webhooks.sql"),
                Backend::Postgres(_) => include_str!("../migrations/postgres/0040_webhooks.sql"),
            },
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0041_guestbook.sql"),
                Backend::Postgres(_) => include_str!("../migrations/postgres/0041_guestbook.sql"),
            },
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0042_plugins.sql"),
                Backend::Postgres(_) => include_str!("../migrations/postgres/0042_plugins.sql"),
            },
            match self.0 {
                Backend::Sqlite(_) => include_str!("../migrations/sqlite/0044_themes.sql"),
                Backend::Postgres(_) => include_str!("../migrations/postgres/0044_themes.sql"),
            },
        ];
        with_pool!(self, |pool| {
            let mut tx = pool.begin_with(begin).await?;
            let result: Result<()> = async {
                if matches!(self.0, Backend::Postgres(_)) {
                    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('rosetta'), hashtext(current_schema()))")
                        .execute(&mut *tx).await?;
                }
                let mut expected = None;
                loop {
                    let layout = sqlx::query_as(inventory).fetch_all(&mut *tx).await?;
                    let version = identify(&self.0, &layout)?;
                    if require_install && expected.is_none() {
                        // Check inside the migration transaction, before any upgrade.
                        ensure!(version > 0, "production requires an existing Rosetta installation");
                        let installed: bool = sqlx::query_scalar(
                            "SELECT EXISTS(SELECT 1 FROM site WHERE id = 1)"
                        ).fetch_one(&mut *tx).await?;
                        ensure!(installed, "finish local setup before production startup");
                    }
                    ensure!(expected.is_none_or(|v| v == version), "migration produced unexpected schema");
                    if version > 0 {
                        // v1 only had a version column. v2 also checks the singleton key.
                        let marker = if version == 1 {
                            "SELECT 1, version FROM rosetta_rust_schema LIMIT 2"
                        } else {
                            "SELECT id, version FROM rosetta_rust_schema LIMIT 2"
                        };
                        let rows: Vec<(i32, i32)> = sqlx::query_as(marker).fetch_all(&mut *tx).await?;
                        ensure!(rows == [(1, version as i32)], "invalid or unsupported Rosetta schema version");
                    }
                    if version >= 4 {
                        let valid: bool = sqlx::query_scalar(
                            "SELECT EXISTS (SELECT 1 FROM draft_clock WHERE id = 1
                             AND version >= COALESCE((SELECT MAX(version) FROM post_drafts), 0))",
                        ).fetch_one(&mut *tx).await?;
                        ensure!(valid, "missing or invalid draft clock");
                    }
                    if version >= 5 {
                        let valid: bool = sqlx::query_scalar(
                            "SELECT EXISTS (SELECT 1 FROM draft_clock WHERE id = 1
                             AND version >= COALESCE((SELECT MAX(generation) FROM posts), 0)
                             AND version >= COALESCE((SELECT MAX(id) FROM post_trash), 0))",
                        ).fetch_one(&mut *tx).await?;
                        ensure!(valid, "invalid post lifecycle clock");
                    }
                    if version >= 7 {
                        let valid: bool = sqlx::query_scalar(
                            "SELECT EXISTS (SELECT 1 FROM draft_clock WHERE id = 1
                              AND version >= COALESCE((SELECT MAX(revision) FROM post_keys),0)
                              AND version >= COALESCE((SELECT MAX(id) FROM term_keys),0))",
                        ).fetch_one(&mut *tx).await?;
                        ensure!(valid, "invalid batch clock");
                    }
                    if version >= 8 {
                        let valid: bool = sqlx::query_scalar(
                            "SELECT NOT EXISTS(SELECT 1 FROM site) OR EXISTS(
                            SELECT 1 FROM users WHERE id=1 AND role='super_admin' AND is_active AND NOT is_banned)",
                        ).fetch_one(&mut *tx).await?;
                        ensure!(valid, "missing or invalid site administrator");
                    }
                    if version >= 9 {
                        // A layout with the right columns but no email uniqueness is unsafe to write.
                        let check = match self.0 {
                            Backend::Sqlite(_) => r#"SELECT EXISTS (
                                SELECT 1 FROM pragma_index_list('users')
                                WHERE name='users_email_unique' AND "unique" AND NOT partial
                                AND (SELECT group_concat(name) FROM pragma_index_info('users_email_unique'))='email'
                                AND (SELECT COUNT(*) FROM pragma_index_info('users_email_unique'))=1)"#,
                            Backend::Postgres(_) => "SELECT EXISTS (
                                SELECT 1 FROM pg_index i JOIN pg_attribute a ON a.attrelid=i.indrelid
                                WHERE i.indrelid='users'::regclass AND i.indexrelid=to_regclass('users_email_unique')
                                AND i.indisunique AND i.indisvalid AND i.indpred IS NULL AND i.indnkeyatts=1
                                AND i.indkey[0]=a.attnum AND a.attname='email')",
                        };
                        let unique: bool = sqlx::query_scalar(check).fetch_one(&mut *tx).await?;
                        ensure!(unique, "missing or invalid email uniqueness index");
                    }
                    if version >= 11 {
                        let valid: bool = sqlx::query_scalar(
                            "SELECT EXISTS (SELECT 1 FROM title_clock WHERE id=1
                             AND last_id >= COALESCE((SELECT MAX(id) FROM user_titles),0))"
                        ).fetch_one(&mut *tx).await?;
                        ensure!(valid, "missing or invalid title clock");
                    }
                    for (since, table) in [(12, "user_avatars"), (13, "user_covers")] {
                        if version < since { continue; }
                        let index = match self.0 {
                            Backend::Sqlite(_) => format!(r#"SELECT EXISTS (
                                SELECT 1 FROM pragma_index_list('{table}')
                                WHERE name='{table}_url' AND "unique"=1 AND partial=0
                                AND (SELECT count(*) FROM pragma_index_info('{table}_url'))=1
                                AND (SELECT name FROM pragma_index_info('{table}_url'))='url')"#),
                            Backend::Postgres(_) => format!("SELECT EXISTS (
                                SELECT 1 FROM pg_index i JOIN pg_attribute a ON a.attrelid=i.indrelid
                                WHERE i.indrelid='{table}'::regclass AND i.indexrelid=to_regclass('{table}_url')
                                AND i.indisunique AND i.indisvalid AND i.indpred IS NULL
                                AND i.indnatts=1 AND i.indkey[0]=a.attnum AND a.attname='url')"),
                        };
                        let valid: bool = sqlx::query_scalar(&index).fetch_one(&mut *tx).await?;
                        ensure!(valid, "missing or invalid {table} uniqueness index");
                    }
                    for (since, table, prefix) in [
                        (15, "reading_history", "history"),
                        (16, "post_likes", "likes"),
                        (17, "favorites", "favorites"),
                    ] {
                        if version < since { continue; }
                        for (kind, column) in [("live", "post_id"), ("recycled", "trash_id")] {
                            let index = format!("{prefix}_{kind}");
                            let check = match self.0 {
                                Backend::Sqlite(_) => format!(r#"SELECT EXISTS (
                                    SELECT 1 FROM pragma_index_list('{table}')
                                    WHERE name='{index}' AND "unique"=1 AND partial=0
                                    AND (SELECT group_concat(name, ',' ORDER BY seqno) FROM pragma_index_info('{index}'))='{column},user_id'
                                    AND (SELECT COUNT(*) FROM pragma_index_info('{index}'))=2)"#),
                                Backend::Postgres(_) => format!("SELECT EXISTS (
                                    SELECT 1 FROM pg_index i
                                    JOIN pg_attribute p ON p.attrelid=i.indrelid AND p.attnum=i.indkey[0]
                                    JOIN pg_attribute u ON u.attrelid=i.indrelid AND u.attnum=i.indkey[1]
                                    WHERE i.indrelid='{table}'::regclass AND i.indexrelid=to_regclass('{index}')
                                    AND i.indisunique AND i.indisvalid AND i.indpred IS NULL AND i.indnkeyatts=2
                                    AND p.attname='{column}' AND u.attname='user_id')"),
                            };
                            let valid: bool = sqlx::query_scalar(&check).fetch_one(&mut *tx).await?;
                            ensure!(valid, "missing or invalid {index} uniqueness index");
                        }
                    }
                    if version >= 18 {
                        let check = match self.0 {
                            Backend::Sqlite(_) => r#"SELECT EXISTS(
                                SELECT 1 FROM pragma_foreign_key_list('favorites')
                                WHERE "from"='folder_id' AND "table"='favorite_folders'
                                  AND "to"='id' AND on_delete='SET NULL')
                                AND (SELECT group_concat(name, ',' ORDER BY seqno)
                                     FROM pragma_index_info('favorites_folder'))='folder_id,user_id,created_at,id'"#,
                            Backend::Postgres(_) => "SELECT EXISTS(
                                SELECT 1 FROM pg_constraint c
                                JOIN pg_attribute a ON a.attrelid=c.conrelid AND a.attnum=c.conkey[1]
                                JOIN pg_attribute b ON b.attrelid=c.confrelid AND b.attnum=c.confkey[1]
                                WHERE c.conrelid='favorites'::regclass AND c.contype='f'
                                  AND c.confrelid='favorite_folders'::regclass AND c.confdeltype='n'
                                  AND c.convalidated AND a.attname='folder_id' AND b.attname='id')
                                AND EXISTS(SELECT 1 FROM pg_index i WHERE i.indrelid='favorites'::regclass
                                    AND i.indexrelid=to_regclass('favorites_folder') AND i.indisvalid
                                    AND i.indpred IS NULL AND (SELECT string_agg(a.attname, ',' ORDER BY k.pos)
                                      FROM unnest(i.indkey) WITH ORDINALITY k(num,pos)
                                      JOIN pg_attribute a ON a.attrelid=i.indrelid AND a.attnum=k.num)
                                      ='folder_id,user_id,created_at,id')",
                        };
                        let valid: bool = sqlx::query_scalar(check).fetch_one(&mut *tx).await?;
                        ensure!(valid, "missing or invalid favorite folder relationship or index");
                    }
                    if version >= 22 {
                        let valid: bool = sqlx::query_scalar(
                            "SELECT EXISTS (SELECT 1 FROM draft_clock WHERE id=1
                             AND version >= COALESCE((SELECT MAX(id) FROM comment_trash),0))
                             AND NOT EXISTS (SELECT 1 FROM post_trash JOIN comment_trash USING(id))",
                        ).fetch_one(&mut *tx).await?;
                        ensure!(valid, "invalid shared trash clock");
                    }
                    if version >= 23 {
                        let broken: bool = sqlx::query_scalar(
                            "SELECT EXISTS (SELECT 1 FROM comments c LEFT JOIN comments r ON r.id=c.parent_id
                             WHERE c.parent_id IS NOT NULL AND (r.id IS NULL OR r.parent_id IS NOT NULL
                               OR c.post_id IS DISTINCT FROM r.post_id OR c.trash_id IS DISTINCT FROM r.trash_id))",
                        ).fetch_one(&mut *tx).await?;
                        ensure!(!broken, "invalid comment parent");
                    }
                    if version >= 24 {
                        for table in ["comments", "comment_trash"] {
                            let check = match self.0 {
                                Backend::Sqlite(_) => format!(r#"SELECT EXISTS(
                                    SELECT 1 FROM pragma_table_xinfo('{table}')
                                    WHERE name='likes_count' AND "notnull" AND dflt_value='0' AND hidden=0)
                                    AND NOT EXISTS(SELECT 1 FROM {table}
                                        WHERE typeof(likes_count)<>'integer' OR likes_count<0)"#),
                                Backend::Postgres(_) => format!("SELECT EXISTS(
                                    SELECT 1 FROM information_schema.columns
                                    WHERE table_schema=current_schema() AND table_name='{table}'
                                      AND column_name='likes_count' AND is_nullable='NO' AND column_default='0')
                                    AND NOT EXISTS(SELECT 1 FROM {table} WHERE likes_count<0)"),
                            };
                            let valid: bool = sqlx::query_scalar(&check).fetch_one(&mut *tx).await?;
                            ensure!(valid, "invalid {table} like counter");
                        }
                    }
                    if version >= 25 {
                        let broken: bool = sqlx::query_scalar(
                            "SELECT EXISTS(SELECT 1 FROM comment_reactions r
                             LEFT JOIN comments c ON c.id=r.comment_id
                             LEFT JOIN comment_trash t ON t.comment_id=r.archived_comment_id
                             LEFT JOIN users u ON u.id=r.user_id
                             WHERE (r.comment_id IS NULL)=(r.archived_comment_id IS NULL)
                               OR (c.id IS NULL AND t.id IS NULL) OR u.id IS NULL OR r.created_at IS NULL
                               OR r.emoji IS NULL OR length(r.emoji) NOT BETWEEN 1 AND 20
                               OR r.emoji LIKE '%<%' OR r.emoji LIKE '%>%')"
                        ).fetch_one(&mut *tx).await?;
                        ensure!(!broken, "invalid comment reaction");
                    }
                    if version >= 29 {
                        let broken:bool=sqlx::query_scalar(
                            "SELECT EXISTS(SELECT 1 FROM private_messages m
                             LEFT JOIN users a ON a.id=m.sender_id LEFT JOIN users b ON b.id=m.recipient_id
                             WHERE a.id IS NULL OR b.id IS NULL OR m.sender_id=m.recipient_id
                                OR m.content IS NULL OR length(m.content) NOT BETWEEN 1 AND 5000
                                OR m.created_at IS NULL OR m.is_read IS NULL OR m.is_read NOT IN (TRUE,FALSE))"
                        ).fetch_one(&mut *tx).await?;
                        ensure!(!broken, "invalid private message");
                    }
                    if version >= 28 {
                        let broken: bool = sqlx::query_scalar(
                            "SELECT EXISTS(SELECT 1 FROM notifications n
                             LEFT JOIN comments c ON c.id=n.comment_id
                             LEFT JOIN comment_trash t ON t.comment_id=n.archived_comment_id
                             LEFT JOIN users u ON u.id=n.recipient_id
                             WHERE (n.comment_id IS NULL)=(n.archived_comment_id IS NULL)
                               OR (c.id IS NULL AND t.id IS NULL) OR u.id IS NULL
                               OR n.recipient_id=COALESCE(c.user_id,t.user_id)
                               OR n.verb IS NULL OR n.verb NOT IN ('post_comment_received','comment_reply_received')
                               OR n.is_read IS NULL OR n.is_read NOT IN (TRUE,FALSE))"
                        ).fetch_one(&mut *tx).await?;
                        ensure!(!broken,"invalid notification");
                    }
                    if version >= 27 {
                        for table in ["comments","comment_trash"] {
                            let bad:bool=sqlx::query_scalar(&format!(
                                "SELECT EXISTS(SELECT 1 FROM {table} WHERE
                                (guest_network IS NOT NULL AND (user_id IS NOT NULL OR avatar_source IS NULL OR
                                  avatar_source NOT IN ('auto','custom','github','qq','gravatar'))) OR
                                (guest_network IS NULL AND (author_website IS NOT NULL OR author_email IS NOT NULL
                                  OR github IS NOT NULL OR qq IS NOT NULL OR avatar_source IS NOT NULL)))"
                            )).fetch_one(&mut *tx).await?;
                            ensure!(!bad,"inconsistent guest attribution");
                        }
                    }
                    if version >= 26 {
                        let invalid: bool = sqlx::query_scalar(
                            "SELECT EXISTS(SELECT 1 FROM comment_reports r
                               LEFT JOIN comments c ON c.id=r.comment_id
                               LEFT JOIN comment_trash t ON t.comment_id=r.archived_comment_id
                               LEFT JOIN users u ON u.id=r.reporter_user_id
                               LEFT JOIN users h ON h.id=r.handled_by_id
                               WHERE (r.comment_id IS NULL)=(r.archived_comment_id IS NULL)
                                  OR (c.id IS NULL AND t.id IS NULL)
                                  OR (r.reporter_user_id IS NOT NULL AND u.id IS NULL)
                                  OR (r.handled_by_id IS NOT NULL AND h.id IS NULL)
                                  OR r.status IS NULL OR r.status NOT IN ('open','handled','dismissed')
                                  OR (r.status='open')<>(r.handled_at IS NULL)
                                  OR (r.status='open' AND r.handled_by_id IS NOT NULL)
                                  OR r.reason IS NULL OR r.reason NOT IN ('spam','abuse','offtopic','other')
                                  OR r.created_at IS NULL OR r.reporter_ip IS NULL OR length(r.detail)>500)
                            OR EXISTS(SELECT 1 FROM comments c WHERE (c.reported_at IS NOT NULL) <>
                               EXISTS(SELECT 1 FROM comment_reports WHERE comment_id=c.id AND status='open'))
                            OR EXISTS(SELECT 1 FROM comment_trash t WHERE (t.reported_at IS NOT NULL) <>
                               EXISTS(SELECT 1 FROM comment_reports WHERE archived_comment_id=t.comment_id AND status='open'))"
                        ).fetch_one(&mut *tx).await?;
                        ensure!(!invalid, "invalid comment report or open flag");
                    }
                    for (since, table, field, parent, action, code) in [
                        (44, "theme_audit", "actor_id", "users", "SET NULL", "n"),
                        (42, "plugin_audit", "actor_id", "users", "SET NULL", "n"),
                        (41, "guestbook_entries", "user_id", "users", "SET NULL", "n"),
                        (41, "guestbook_audit", "actor_id", "users", "SET NULL", "n"),
                        (40, "webhook_endpoints", "created_by_id", "users", "SET NULL", "n"),
                        (40, "webhook_deliveries", "endpoint_id", "webhook_endpoints", "CASCADE", "c"),
                        (37, "page_trash", "deleted_by_id", "users", "SET NULL", "n"),
                        (37, "post_content_types", "post_id", "posts", "CASCADE", "c"),
                        (37, "post_content_types", "type_id", "content_types", "RESTRICT", "r"),
                        (36, "activities", "author_id", "users", "CASCADE", "c"),
                        (36, "polls", "post_id", "posts", "CASCADE", "c"),
                        (36, "poll_choices", "poll_id", "polls", "CASCADE", "c"),
                        (36, "poll_ballots", "poll_id", "polls", "CASCADE", "c"),
                        (36, "poll_ballots", "user_id", "users", "SET NULL", "n"),
                        (36, "poll_votes", "ballot_id", "poll_ballots", "CASCADE", "c"),
                        (36, "poll_votes", "choice_id", "poll_choices", "CASCADE", "c"),
                        (33, "albums", "author_id", "users", "SET NULL", "n"),
                        (33, "photos", "album_id", "albums", "CASCADE", "c"),
                        (32, "media", "uploaded_by_id", "users", "SET NULL", "n"),
                        (30, "post_drafts", "series_id", "post_series", "SET NULL", "n"),
                        (30, "post_trash", "series_id", "post_series", "SET NULL", "n"),
                        (30, "post_trash", "draft_series_id", "post_series", "SET NULL", "n"),
                        (30, "posts", "series_id", "post_series", "SET NULL", "n"),
                        (29, "private_messages", "sender_id", "users", "CASCADE", "c"),
                        (29, "private_messages", "recipient_id", "users", "CASCADE", "c"),
                        (28, "notifications", "comment_id", "comments", "CASCADE", "c"),
                        (28, "notifications", "archived_comment_id", "comment_trash", "CASCADE", "c"),
                        (28, "notifications", "recipient_id", "users", "CASCADE", "c"),
                        (26, "comment_reports", "comment_id", "comments", "CASCADE", "c"),
                        (26, "comment_reports", "archived_comment_id", "comment_trash", "CASCADE", "c"),
                        (26, "comment_reports", "reporter_user_id", "users", "SET NULL", "n"),
                        (26, "comment_reports", "handled_by_id", "users", "SET NULL", "n"),
                        (25, "comment_reactions", "comment_id", "comments", "CASCADE", "c"),
                        (25, "comment_reactions", "archived_comment_id", "comment_trash", "CASCADE", "c"),
                        (25, "comment_reactions", "user_id", "users", "CASCADE", "c"),
                        (23, "comments", "parent_id", "comments", "SET NULL", "n"),
                        (20, "comments", "post_id", "posts", "CASCADE", "c"),
                        (20, "comments", "trash_id", "post_trash", "CASCADE", "c"),
                        (20, "comments", "user_id", "users", "SET NULL", "n"),
                        (22, "comment_trash", "post_id", "posts", "SET NULL", "n"),
                        (22, "comment_trash", "trash_id", "post_trash", "SET NULL", "n"),
                        (22, "comment_trash", "user_id", "users", "SET NULL", "n"),
                        (22, "comment_trash", "deleted_by_id", "users", "SET NULL", "n"),
                    ] {
                        if version < since { continue; }
                        let target = if field == "archived_comment_id" { "comment_id" } else { "id" };
                        let check = match self.0 {
                            Backend::Sqlite(_) => format!(r#"SELECT EXISTS(
                                SELECT 1 FROM pragma_foreign_key_list('{table}')
                                WHERE "from"='{field}' AND "table"='{parent}'
                                  AND "to"='{target}' AND on_delete='{action}')"#),
                            Backend::Postgres(_) => format!("SELECT EXISTS(
                                SELECT 1 FROM pg_constraint c
                                JOIN pg_attribute a ON a.attrelid=c.conrelid AND a.attnum=c.conkey[1]
                                JOIN pg_attribute b ON b.attrelid=c.confrelid AND b.attnum=c.confkey[1]
                                WHERE c.conrelid='{table}'::regclass AND c.contype='f'
                                  AND c.confrelid='{parent}'::regclass AND c.confdeltype='{code}'
                                  AND c.convalidated AND cardinality(c.conkey)=1 AND a.attname='{field}' AND b.attname='{target}')"),
                        };
                        let valid: bool = sqlx::query_scalar(&check).fetch_one(&mut *tx).await?;
                        ensure!(valid, "missing or invalid {table}.{field} relationship");
                    }
                    for (since, table, index, columns) in [
                        (44, "themes", "theme_slug", "slug"),
                        (44, "themes", "theme_active", "active_slot"),
                        (44, "theme_audit", "theme_history", "slug,id"),
                        (42, "plugin_audit", "plugin_history", "slug,id"),
                        (41, "guestbook_entries", "guestbook_order", "deleted_at,is_pinned,is_featured,created_at,id"),
                        (41, "guestbook_entries", "guestbook_network", "network,created_at"),
                        (41, "guestbook_entries", "guestbook_member", "user_id"),
                        (41, "guestbook_audit", "guestbook_history", "entry_id,id"),
                        (40, "webhook_endpoints", "webhooks_latest", "created_at,id"),
                        (40, "webhook_deliveries", "webhook_history", "endpoint_id,created_at,id"),
                        (40, "webhook_deliveries", "webhook_last_attempt", "endpoint_id,delivered_at"),
                        (37, "standalone_pages", "standalone_slug", "slug"),
                        (37, "standalone_pages", "standalone_latest", "created_at,id"),
                        (37, "page_trash", "page_expiry", "expires_at"),
                        (37, "content_types", "content_type_key", "key"),
                        (37, "post_content_types", "post_content_owner", "post_id"),
                        (37, "post_content_types", "post_content_type", "type_id"),
                        (36, "activities", "activities_timeline", "is_published,created_at,id"),
                        (36, "activities", "activities_author", "author_id"),
                        (36, "polls", "polls_latest", "created_at,id"),
                        (36, "polls", "polls_post", "post_id,created_at,id"),
                        (36, "poll_ballots", "poll_once", "poll_id,user_id"),
                        (36, "poll_ballots", "ballots_user", "user_id"),
                        (36, "poll_votes", "votes_choice", "choice_id"),
                        (34, "content_entries", "content_entries_order", "channel,sort_order,created_at,id"),
                        (33, "albums", "albums_order", "is_published,sort_order,created_at,id"),
                        (33, "albums", "albums_cover", "cover"),
                        (33, "photos", "photos_url", "url"),
                        (33, "photos", "photos_order", "album_id,sort_order,id"),
                        (32, "media", "media_created", "created_at,id"),
                        (32, "media", "media_type", "file_type,created_at,id"),
                        (30, "post_drafts", "drafts_series", "series_id,post_slug"),
                        (30, "posts", "posts_series", "series_id,series_order,published_at,id"),
                        (29, "private_messages", "messages_sent", "sender_id,recipient_id,id"),
                        (29, "private_messages", "messages_received", "recipient_id,sender_id,id"),
                        (29, "private_messages", "messages_unread", "recipient_id,is_read,sender_id"),
                        (28, "notifications", "notifications_live", "comment_id,recipient_id"),
                        (28, "notifications", "notifications_archived", "archived_comment_id,recipient_id"),
                        (28, "notifications", "notifications_inbox", "recipient_id,is_read,id"),
                        (27, "comments", "comments_guest", "post_id,guest_network,created_at"),
                        (27, "comment_trash", "comment_trash_guest", "post_id,guest_network,created_at"),
                        (26, "comments", "comments_reported", "reported_at"),
                        (26, "comment_reports", "reports_queue", "status,created_at,id"),
                        (26, "comment_reports", "reports_live", "comment_id,status,reporter_user_id,reporter_ip,created_at"),
                        (26, "comment_reports", "reports_archived", "archived_comment_id"),
                        (25, "comment_reactions", "reactions_live", "comment_id,user_id,emoji"),
                        (25, "comment_reactions", "reactions_archived", "archived_comment_id,user_id,emoji"),
                        (25, "comment_reactions", "reactions_owner", "user_id"),
                        (23, "comments", "comments_replies", "parent_id,post_id,created_at,id"),
                        (23, "comments", "comments_roots", "post_id,parent_id,is_pinned,created_at,id"),
                        (22, "comment_trash", "comment_trash_post", "post_id"),
                        (22, "comment_trash", "comment_trash_parent", "trash_id"),
                        (22, "comment_trash", "comment_trash_expiry", "expires_at"),
                        (19, "posts", "posts_owner", "author_id,slug"),
                        (19, "post_drafts", "drafts_owner", "author_id,post_slug,slug"),
                        (20, "comments", "comments_owner", "user_id,created_at,id"),
                        (20, "comments", "comments_post", "post_id,status,created_at,id"),
                        (20, "comments", "comments_recent", "post_id,user_id,created_at"),
                        (20, "comments", "comments_trash", "trash_id"),
                        (21, "comments", "comments_queue", "status,created_at,id"),
                        (21, "comments", "comments_latest", "created_at,id"),
                        (21, "comments", "comments_thread", "post_id,status,is_pinned,created_at,id"),
                    ] {
                        if version < since { continue; }
                        let unique = matches!(index, "theme_slug" | "theme_active" | "standalone_slug" | "content_type_key" | "post_content_owner" | "poll_once" | "reactions_live" | "reactions_archived" | "notifications_live" | "notifications_archived");
                        let keys = columns.split(',').count();
                        let check = match self.0 {
                            Backend::Sqlite(_) => format!("SELECT EXISTS(
                                SELECT 1 FROM pragma_index_list('{table}')
                                WHERE name='{index}' AND NOT partial AND (NOT {unique} OR \"unique\") AND
                                  NOT EXISTS(SELECT 1 FROM pragma_index_info('{index}') WHERE name IS NULL) AND
                                  (SELECT group_concat(name, ',' ORDER BY seqno)
                                   FROM pragma_index_info('{index}'))='{columns}')"),
                            Backend::Postgres(_) => format!("SELECT EXISTS(
                                SELECT 1 FROM pg_index i WHERE i.indrelid='{table}'::regclass
                                  AND i.indexrelid=to_regclass('{index}') AND i.indisvalid
                                  AND i.indpred IS NULL AND i.indexprs IS NULL
                                  AND (NOT {unique} OR (i.indisunique AND i.indimmediate AND i.indnkeyatts={keys}))
                                  AND (SELECT string_agg(a.attname, ',' ORDER BY k.pos)
                                       FROM unnest(i.indkey) WITH ORDINALITY k(num,pos)
                                       JOIN pg_attribute a ON a.attrelid=i.indrelid AND a.attnum=k.num)
                                      ='{columns}')"),
                        };
                        let valid: bool = sqlx::query_scalar(&check).fetch_one(&mut *tx).await?;
                        ensure!(valid, "missing or invalid {index} index");
                    }
                    // Reserved numbers have no script and no valid schema marker.
                    let reserved = [35, 38, 39, 43];
                    let mut next = version + 1;
                    while reserved.contains(&next) { next += 1; }
                    let skipped = reserved.iter().filter(|&&n| n < next).count();
                    let Some(script) = migrations.get(next - 1 - skipped) else {
                        return Ok(());
                    };
                    expected = Some(next);
                    sqlx::raw_sql(script).execute(&mut *tx).await
                        .with_context(|| format!("failed to apply Rosetta migration {next}"))?;
                }
            }.await;
            if let Err(error) = result {
                tx.rollback().await?;
                return Err(error);
            }
            tx.commit().await?;
            Ok(())
        })
    }
}
