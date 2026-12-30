use super::*;

pub(super) enum Command {
    Scan,
    Local(String),
    Install(Box<Manifest>, &'static str),
    Market(String),
    Remove(String),
    Activate(String),
    Upgrade(String),
    Mods(String, Value, bool),
}
impl Command {
    fn action(&self) -> &'static str {
        match self {
            Self::Scan => "scan",
            Self::Market(_) => "market",
            Self::Install(_, source) => source,
            Self::Local(_) => "local",
            Self::Activate(_) => "activate",
            Self::Upgrade(_) => "upgrade",
            Self::Mods(_, _, true) => "replace",
            Self::Mods(_, _, false) => "patch",
            Self::Remove(_) => "delete",
        }
    }
}
enum Reply {
    Record(String),
    Done(Value),
}

fn sync(rows: &mut Vec<Theme>, m: &Manifest, source: &str, refresh: bool) -> Outcome<()> {
    let encoded = m.encoded();
    if let Some(row) = rows.iter_mut().find(|r| r.slug == m.slug) {
        if !refresh && row.active_slot.is_some() {
            return Err(conflict("PACKAGE_ALREADY_ACTIVE"));
        }
        if catalog::version(&manifest(row)?.version) > catalog::version(&m.version) {
            return Err(conflict("THEME_INCOMPATIBLE"));
        }
        row.manifest = encoded;
        row.source = source.into();
        row.mods = m.mods(&row.mods, None)?.to_string();
    } else {
        if rows.len() >= LIMIT {
            return Err(conflict("THEME_LIMIT"));
        }
        rows.push(Theme {
            id: 0,
            slug: m.slug.clone(),
            source: source.into(),
            manifest: encoded,
            mods: "{}".into(),
            active_slot: None,
            installed_at: String::new(),
            updated_at: String::new(),
            activated_at: None,
        });
    }
    Ok(())
}

fn reconcile(rows: &mut Vec<Theme>, local: &[Manifest]) -> Outcome<Value> {
    let mut removed = Vec::new();
    rows.retain(|r| {
        if r.source == "local" && r.active_slot.is_none() && !local.iter().any(|m| m.slug == r.slug)
        {
            removed.push(r.slug.clone());
            false
        } else {
            true
        }
    });
    let mut added = 0;
    let mut refreshed = 0;
    for m in local {
        match rows.iter().find(|r| r.slug == m.slug) {
            None => added += 1,
            Some(r) if r.source == "upload" || r.manifest == m.encoded() => continue,
            Some(_) => refreshed += 1,
        }
        sync(rows, m, "local", true)?;
    }
    Ok(
        json!({"success":true,"message":format!("扫描完成，新增 {added}，更新 {refreshed}，清理僵尸 {}",removed.len()),
        "data":{"added":added,"refreshed":refreshed,"removed":removed}}),
    )
}

fn dependencies(rows: &[Theme]) -> Outcome<()> {
    let graph = rows
        .iter()
        .map(|r| Ok((r.slug.as_str(), manifest(r)?.parent_theme)))
        .collect::<Outcome<std::collections::HashMap<_, _>>>()?;
    for &key in graph.keys() {
        let mut next = Some(key);
        let mut depth = 0;
        while let Some(slug) = next {
            depth += 1;
            if depth > rows.len() {
                return Err(conflict("THEME_DEPENDENCY"));
            }
            next = graph
                .get(slug)
                .ok_or(conflict("THEME_DEPENDENCY"))?
                .as_deref();
        }
    }
    Ok(())
}

fn apply(rows: &mut Vec<Theme>, cmd: Command, now: &str) -> Outcome<Reply> {
    let reply = match cmd {
        Command::Scan => Reply::Done(reconcile(rows, &catalog::local())?),
        Command::Local(slug) => {
            let local = catalog::local();
            if !local.iter().any(|m| m.slug == slug) {
                return Err(MISSING);
            }
            reconcile(rows, &local)?;
            Reply::Record(slug)
        }
        Command::Market(slug) => {
            let m = catalog::market()
                .into_iter()
                .find(|m| m.slug == slug)
                .ok_or(Issue::Domain(Status::NOT_FOUND, "MARKET_ITEM_NOT_FOUND"))?;
            let bundle = package::fixture(&m);
            let package = package::parse(&bundle)?;
            sync(rows, &package, "market", false)?;
            Reply::Record(slug)
        }
        Command::Install(m, source) => {
            if source == "upload" && catalog::local().iter().any(|x| x.slug == m.slug) {
                return Err(conflict("THEME_SLUG_CONFLICT"));
            }
            sync(rows, &m, source, false)?;
            Reply::Record(m.slug)
        }
        Command::Remove(slug) => {
            if find(rows, &slug)?.active_slot.is_some() {
                return Err(conflict("THEME_ALREADY_ACTIVE"));
            }
            rows.retain(|r| r.slug != slug);
            Reply::Done(json!({"success":true,"message":"已删除"}))
        }
        Command::Activate(slug) => {
            if find(rows, &slug)?.active_slot.is_none() {
                for r in rows.iter_mut() {
                    r.active_slot = (r.slug == slug).then_some(1);
                    if r.active_slot.is_some() {
                        r.activated_at = Some(now.into());
                    }
                }
            }
            Reply::Record(slug)
        }
        Command::Upgrade(slug) => {
            let row = find(rows, &slug)?;
            let local = catalog::local().into_iter().find(|m| m.slug == slug);
            let (m, source) = match local {
                Some(m) => (m, "local"),
                None if row.source == "local" => return Err(MISSING),
                None if row.source == "upload" => (manifest(row)?, "upload"),
                None => (manifest(row)?, "market"),
            };
            sync(rows, &m, source, true)?;
            Reply::Record(slug)
        }
        Command::Mods(slug, value, replace) => {
            let row = rows.iter_mut().find(|r| r.slug == slug).ok_or(MISSING)?;
            let m = manifest(row)?;
            let merged = m.mods(if replace { "{}" } else { &row.mods }, Some(&value))?;
            row.mods = merged.to_string();
            Reply::Done(json!({"success":true,"data":merged}))
        }
    };
    dependencies(rows)?;
    Ok(reply)
}

pub(super) async fn save(
    s: &Service,
    actor: Staff,
    h: &HeaderMap,
    cmd: Command,
) -> Outcome<Json<Value>> {
    let _guard = s.active_staff_lock(actor, h).await?;
    let now = announcements::now()?;
    let action = cmd.action();
    let (reply, rows) =
        s.db.edit_themes(actor.id, action, &now, |rows| apply(rows, cmd, &now))
            .await??;
    match reply {
        Reply::Done(body) => Ok(Json(body)),
        Reply::Record(slug) => {
            let mut body = ok(project(find(&rows, &slug)?, false)?);
            if action == "upgrade" {
                body.0["message"] = json!("已从离线清单重新同步元数据");
            }
            Ok(body)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scan_preserves_active_and_removes_only_orphaned_local_rows() {
        let mut rows = vec![];
        apply(&mut rows, Command::Scan, "t").unwrap();
        apply(&mut rows, Command::Activate("linen-day".into()), "t").unwrap();
        apply(&mut rows, Command::Market("mist-blue".into()), "t").unwrap();
        let stats = reconcile(&mut rows, &[]).unwrap();
        assert_eq!(stats["data"]["removed"], json!(["cedar-ink"]));
        assert_eq!(rows.len(), 2);
        assert!(find(&rows, "linen-day").unwrap().active_slot.is_some());
    }
    #[test]
    fn reject_incompatible_or_untrusted_manifest_and_dependency_cycle() {
        let mut sample = catalog::market()[1].clone();
        for (key, value) in [
            ("requires_rosetta", ">=99.0.0"),
            ("parent_theme", "../bad"),
            ("template", "index.vue"),
            ("stylesheet", "../style.css"),
            ("name", "<script>"),
            ("version", "latest"),
        ] {
            let mut data = json!(sample);
            data[key] = json!(value);
            assert!(Manifest::parse(data.to_string().as_bytes()).is_err());
        }
        let mut parent = catalog::local()[0].clone();
        sample.parent_theme = Some(parent.slug.clone());
        let mut rows = Vec::new();
        sync(&mut rows, &sample, "upload", false).unwrap();
        assert!(dependencies(&rows).is_err());
        sync(&mut rows, &parent, "local", false).unwrap();
        dependencies(&rows).unwrap();
        parent.parent_theme = Some(sample.slug);
        sync(&mut rows, &parent, "local", true).unwrap();
        assert!(dependencies(&rows).is_err());
    }
}
