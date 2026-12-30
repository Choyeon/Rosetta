use std::collections::BTreeMap;

// The production registry is private. Follow its include_str! paths so an
// unregistered SQL file cannot advance the expected version or seed a fixture.
pub fn registered(driver: &str) -> BTreeMap<i32, &'static str> {
    let mut scripts = BTreeMap::new();
    let source = include_str!("../../src/migrations.rs");
    for include in source.split("include_str!(").skip(1) {
        let Some(relative) = include.trim_start().strip_prefix("\"../migrations/") else {
            continue;
        };
        let (path, _) = relative.split_once('"').unwrap();
        let file = match path.split_once('/') {
            Some((backend, file)) if backend == driver => file,
            Some(_) => continue,
            None => path,
        };
        let version = file.split_once('_').unwrap().0.parse().unwrap();
        assert!(
            scripts.insert(version, path).is_none(),
            "duplicate {driver} migration {version}"
        );
    }
    scripts
}

pub fn latest_version() -> i32 {
    let sqlite = registered("sqlite");
    let postgres = registered("postgres");
    assert!(
        sqlite.keys().eq(postgres.keys()),
        "migration versions differ"
    );
    let latest = *sqlite.keys().next_back().unwrap();
    assert!(sqlite.contains_key(&44), "missing themes migration");
    let expected = (1..=latest).filter(|n| ![35, 38, 39, 43].contains(n));
    assert!(sqlite.keys().copied().eq(expected), "unexpected schema gap");
    latest
}
