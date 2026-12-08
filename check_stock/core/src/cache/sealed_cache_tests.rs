use super::*;
use crate::api::mtgjson::{BoosterConfig, BoosterSheet, BoosterVariant, SetCard};
use std::collections::{BTreeMap, HashMap};

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 24 * 60 * 60;

pub(crate) fn set_data(code: &str) -> SetData {
    let sheet = BoosterSheet {
        foil: false,
        cards: vec![("u1".to_string(), 1.0)],
    };
    let config = BoosterConfig {
        name: None,
        variants: vec![BoosterVariant {
            weight: 1.0,
            contents: [("common".to_string(), 1)].into_iter().collect(),
        }],
        sheets: [("common".to_string(), sheet)].into_iter().collect(),
        source_set_codes: vec![code.to_string()],
    };
    let card = SetCard {
        name: "Card".into(),
        number: "1".into(),
        rarity: Some("common".into()),
        mcm_id: Some(101),
    };
    SetData {
        code: code.to_string(),
        name: format!("Set {code}"),
        release_date: Some("2025-01-01".into()),
        boosters: BTreeMap::from([("play".to_string(), config)]),
        cards: HashMap::from([("u1".to_string(), card)]),
    }
}

fn cached_set(code: &str, at: i64) -> CachedSet {
    CachedSet {
        schema: SEALED_CACHE_SCHEMA,
        fetched_at_unix: at,
        data: set_data(code),
    }
}

fn cached_catalog(at: i64) -> CachedCatalog {
    CachedCatalog {
        schema: SEALED_CACHE_SCHEMA,
        fetched_at_unix: at,
        catalog: SealedCatalog::default(),
    }
}

#[test]
fn the_catalog_is_rebuilt_weekly() {
    assert!(needs_catalog_rebuild(None, NOW));
    assert!(!needs_catalog_rebuild(
        Some(&cached_catalog(NOW - 6 * DAY)),
        NOW
    ));
    assert!(needs_catalog_rebuild(
        Some(&cached_catalog(NOW - 8 * DAY)),
        NOW
    ));
    assert!(
        needs_catalog_rebuild(Some(&cached_catalog(NOW + 2 * DAY)), NOW),
        "future"
    );
    let mut other = cached_catalog(NOW);
    other.schema = SEALED_CACHE_SCHEMA + 1;
    assert!(needs_catalog_rebuild(Some(&other), NOW));
}

#[test]
fn set_files_refresh_monthly_daily_while_incomplete_or_when_forced() {
    let two_days = cached_set("TDM", NOW - 2 * DAY);
    assert!(!needs_set_refresh(Some(&two_days), false, NOW, false));
    assert!(needs_set_refresh(Some(&two_days), true, NOW, false));
    assert!(needs_set_refresh(Some(&two_days), false, NOW, true));
    let hours = cached_set("TDM", NOW - DAY / 2);
    assert!(!needs_set_refresh(Some(&hours), true, NOW, false));
    let month = cached_set("TDM", NOW - 31 * DAY);
    assert!(needs_set_refresh(Some(&month), false, NOW, false));
    assert!(needs_set_refresh(None, false, NOW, false));
    let future = cached_set("TDM", NOW + 2 * DAY);
    assert!(needs_set_refresh(Some(&future), false, NOW, false));
}

#[test]
fn catalog_and_sets_round_trip() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = SealedCache::with_dir(tmp.path().to_path_buf());
    assert!(cache.load_catalog().is_none());
    cache.store_catalog(&cached_catalog(NOW));
    assert_eq!(cache.load_catalog(), Some(cached_catalog(NOW)));

    assert!(cache.store_set(&cached_set("TDM", NOW)));
    assert_eq!(cache.load_set("TDM"), Some(cached_set("TDM", NOW)));
    assert_eq!(cache.load_set("tdm"), Some(cached_set("TDM", NOW)));
    assert!(cache.load_set("XYZ").is_none());

    // Conflux goes to MTGJSON's file name, never a reserved one.
    assert!(cache.store_set(&cached_set("CON", NOW)));
    assert!(tmp.path().join("sets/CON_.json").exists());
    assert!(cache.load_set("CON").is_some());
}

#[test]
fn unsafe_codes_never_touch_the_filesystem() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = SealedCache::with_dir(tmp.path().join("cache"));
    let mut evil = cached_set("TDM", NOW);
    evil.data.code = "../../x".into();
    assert!(!cache.store_set(&evil));
    assert!(cache.load_set("../catalog").is_none());
    assert!(!tmp.path().join("x.json").exists());
}

#[test]
fn tampered_or_mismatched_files_are_ignored() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = SealedCache::with_dir(tmp.path().to_path_buf());
    // A file under one set's name holding another set.
    let other = serde_json::to_vec(&cached_set("XYZ", NOW)).unwrap();
    std::fs::write(tmp.path().join("sets/TDM.json"), other).unwrap();
    assert!(cache.load_set("TDM").is_none());
    // Out-of-bounds weights.
    let mut bad = cached_set("TDM", NOW);
    bad.data.boosters.get_mut("play").unwrap().variants[0].weight = -5.0;
    std::fs::write(
        tmp.path().join("sets/TDM.json"),
        serde_json::to_vec(&bad).unwrap(),
    )
    .unwrap();
    assert!(cache.load_set("TDM").is_none());
    assert!(!cache.store_set(&bad), "invalid data is not written");
    std::fs::write(tmp.path().join("catalog.json"), b"{not json").unwrap();
    assert!(cache.load_catalog().is_none());
}

#[test]
fn incomplete_sets_are_remembered_without_unsafe_codes() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = SealedCache::with_dir(tmp.path().to_path_buf());
    assert!(cache.load_incomplete().is_empty());
    let set: BTreeSet<String> = ["TDM".to_string(), "../x".to_string()].into();
    cache.store_incomplete(&set);
    assert_eq!(cache.load_incomplete(), BTreeSet::from(["TDM".to_string()]));
}
