//! Tests of the sealed service, and a fake tracker + MTGJSON for the API
//! tests (`pub(crate)` fixtures).

use super::*;
use check_stock_core::api::mtgjson::SealedKind;
use serde_json::{json, Value};
use std::time::Duration;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

/// Cardmarket ids of the fake products.
pub(crate) const BOX: u64 = 900;
pub(crate) const PACK: u64 = 901;
pub(crate) const BUNDLE: u64 = 902;
pub(crate) const KIT: u64 = 903;

/// Released a month ago, so always inside the three-year window.
fn release_date() -> String {
    (Utc::now().date_naive() - chrono::Days::new(30)).to_string()
}

fn set_list() -> Value {
    json!({ "meta": { "version": "v1" }, "data": [
        { "code": "TST", "name": "Test Set", "releaseDate": release_date(), "sealedProduct": [
            { "uuid": "box", "name": "Test Play Booster Box", "category": "booster_box",
              "subtype": "play", "identifiers": { "mcmId": BOX.to_string() },
              "contents": { "sealed": [{ "count": 30, "uuid": "pack" }] } },
            { "uuid": "pack", "name": "Test Play Booster Pack", "category": "booster_pack",
              "subtype": "play", "identifiers": { "mcmId": PACK.to_string() },
              "contents": { "pack": [{ "code": "play", "set": "tst" }] } },
            { "uuid": "bundle", "name": "Test Bundle", "category": "bundle", "subtype": "default",
              "identifiers": { "mcmId": BUNDLE.to_string() },
              "contents": {
                "sealed": [{ "count": 9, "uuid": "pack" }],
                "card": [{ "uuid": "p1", "set": "tst", "name": "Promo", "number": "300",
                           "foil": true }],
                "deck": [{ "name": "Test Bundle Land Pack", "set": "tst" }],
                "other": [{ "name": "Spindown life counter" }] } },
            // Its packs come from a set MTGJSON does not have (404).
            { "uuid": "kit", "name": "Test Prerelease Pack", "category": "limited_aid_tool",
              "subtype": "prerelease_kit", "identifiers": { "mcmId": KIT.to_string() },
              "contents": { "pack": [{ "code": "prerelease", "set": "gon" }] } }
        ] }
    ]})
}

/// One play booster: a common (0.10) and a rare (6.00, foil 12.00) or a
/// mythic (20.00) at 3:1.
fn tst_file() -> Value {
    json!({ "data": { "code": "TST", "name": "Test Set", "releaseDate": release_date(),
        "booster": { "play": {
            "boosters": [
                { "contents": { "common": 1, "rare": 1 }, "weight": 3 },
                { "contents": { "common": 1, "mythic": 1 }, "weight": 1 }
            ],
            "sheets": {
                "common": { "cards": { "c1": 1 }, "foil": false },
                "rare": { "cards": { "r1": 1 }, "foil": false },
                "mythic": { "cards": { "m1": 1 }, "foil": false }
            },
            "sourceSetCodes": ["TST"] } },
        "cards": [
            { "uuid": "c1", "name": "Common Card", "number": "1", "rarity": "common",
              "identifiers": { "mcmId": "101" } },
            { "uuid": "r1", "name": "Rare Card", "number": "2", "rarity": "rare",
              "identifiers": { "mcmId": "102" } },
            { "uuid": "m1", "name": "Mythic Card", "number": "3", "rarity": "mythic",
              "identifiers": { "mcmId": "103" } },
            { "uuid": "p1", "name": "Promo", "number": "300", "rarity": "rare",
              "identifiers": { "mcmId": "105" } }
        ] } })
}

fn deck_list() -> Value {
    json!({ "meta": { "version": "v2" }, "data": [
        { "code": "TST", "fileName": "TestBundleLandPack_TST", "name": "Test Bundle Land Pack" }
    ]})
}

fn deck_file() -> Value {
    json!({ "data": { "code": "TST", "name": "Test Bundle Land Pack", "mainBoard": [
        { "name": "Special Land", "count": 1, "isFoil": false, "setCode": "tst",
          "number": "1", "identifiers": { "mcmId": "106" } }
    ] } })
}

/// Trend prices: box 190, pack 5, bundle 40, kit 25; cards as in
/// [`tst_file`], promo 2.00 (foil 4.00), land 1.00. Foils cost double.
pub(crate) fn trend(id: u64) -> f64 {
    match id {
        BOX => 190.0,
        PACK => 5.0,
        BUNDLE => 40.0,
        KIT => 25.0,
        101 => 0.1,
        102 => 6.0,
        103 => 20.0,
        105 => 2.0,
        106 => 1.0,
        _ => 0.0,
    }
}

fn price_row(id: u64) -> Value {
    json!({ "id_product": id, "price_date": "2026-12-08", "avg": null, "low": trend(id) * 0.9,
            "trend": trend(id), "avg1": null, "avg7": null, "avg30": null, "avg_foil": null,
            "low_foil": null, "trend_foil": trend(id) * 2.0, "avg1_foil": null,
            "avg7_foil": null, "avg30_foil": null })
}

/// Answers `/api/price-snapshots` for whatever ids and dates are asked: a
/// 1-day average that changes every day (a sale a day, foil too).
struct Snapshots;

impl Respond for Snapshots {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
        let ids: Vec<u64> = serde_json::from_value(body["ids"].clone()).unwrap_or_default();
        let dates: Vec<String> = serde_json::from_value(body["dates"].clone()).unwrap_or_default();
        let mut rows = Vec::new();
        for (i, date) in dates.iter().enumerate() {
            for id in &ids {
                rows.push(
                    json!({ "id_product": id, "requested_date": date, "price_date": date,
                    "avg": null, "low": null, "trend": trend(*id), "avg1": 10.0 + i as f64,
                    "avg7": null, "avg30": null, "avg_foil": null, "low_foil": null,
                    "trend_foil": trend(*id) * 2.0, "avg1_foil": 20.0 + i as f64,
                    "avg7_foil": null, "avg30_foil": null }),
                );
            }
        }
        ResponseTemplate::new(200).set_body_json(json!({ "success": true, "data": rows }))
    }
}

/// A fake inventory_sync and MTGJSON with one test set: a play booster box,
/// its pack, a bundle and a prerelease kit whose packs are missing.
pub(crate) struct SealedFakes {
    pub tracker: MockServer,
    pub mtgjson: MockServer,
}

impl SealedFakes {
    pub async fn start() -> Self {
        let fake = Self::empty().await;
        fake.mount_tracker().await;
        fake.mount_mtgjson().await;
        fake
    }

    async fn empty() -> Self {
        Self {
            tracker: MockServer::start().await,
            mtgjson: MockServer::start().await,
        }
    }

    pub async fn mount_tracker(&self) {
        let prices: Vec<Value> = [BOX, PACK, BUNDLE, KIT, 101, 102, 103, 105, 106]
            .into_iter()
            .map(price_row)
            .collect();
        Mock::given(method("POST"))
            .and(path("/api/latest-prices"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({ "success": true, "data": prices })),
            )
            .mount(&self.tracker)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/price-snapshots"))
            .respond_with(Snapshots)
            .mount(&self.tracker)
            .await;
    }

    async fn mount_mtgjson_without_set_list(&self) {
        get(&self.mtgjson, "/TST.json", tst_file()).await;
        get(&self.mtgjson, "/DeckList.json", deck_list()).await;
        get(
            &self.mtgjson,
            "/decks/TestBundleLandPack_TST.json",
            deck_file(),
        )
        .await;
    }

    pub async fn mount_mtgjson(&self) {
        get(&self.mtgjson, "/SetList.json", set_list()).await;
        self.mount_mtgjson_without_set_list().await;
    }

    /// A sealed service using these fakes, caches in `cache_root`, no
    /// cooldown.
    pub fn service(&self, cache_root: &Path) -> SealedService {
        SealedService::new(
            cache_root,
            Some(InventorySyncClient::new(&self.tracker.uri())),
            MtgjsonClient::new(&self.mtgjson.uri()),
        )
        .with_cooldown(Duration::ZERO)
    }
}

async fn get(server: &MockServer, p: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

/// Waits (up to 10 s) until `done` holds.
pub(crate) async fn wait_for(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "timed out");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn finished(status: JobStatus) -> bool {
    matches!(status, JobStatus::Finished { .. })
}

async fn hits(server: &MockServer, p: &str) -> usize {
    server
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|r| r.url.path() == p)
        .count()
}

#[tokio::test]
async fn without_a_tracker_nothing_loads() {
    let dir = tempfile::tempdir().unwrap();
    let service = Arc::new(SealedService::new(
        dir.path(),
        None,
        MtgjsonClient::new("http://127.0.0.1:9"),
    ));
    assert!(!service.is_configured());
    assert_eq!(service.start_load(false), Err(StartError::NotConfigured));
    assert!(service.loaded().is_none());
}

#[tokio::test]
async fn a_load_brings_the_products_then_the_sales_history() {
    let fake = SealedFakes::start().await;
    let dir = tempfile::tempdir().unwrap();
    let service = Arc::new(fake.service(dir.path()));
    service.start_load(false).unwrap();
    wait_for(|| finished(service.sales_status())).await;
    assert!(finished(service.load_status()));

    let loaded = service.loaded().unwrap();
    // Version 1 = products and prices, 2 = with the sales history.
    assert_eq!(loaded.version, 2);
    let data = &loaded.data;
    let kinds: Vec<(u64, SealedKind)> = data
        .products
        .iter()
        .map(|p| (p.id_product, p.kind))
        .collect();
    assert_eq!(kinds.len(), 4);
    assert!(kinds.contains(&(KIT, SealedKind::PrereleaseKit)));
    assert_eq!(data.set_files, 1);
    assert!(data.set_errors.contains_key("GON"));
    assert_eq!(data.decks.len(), 1, "the bundle's land pack");
    let sales = data.sales.as_ref().expect("sales history");
    assert!(sales.get(&102).is_some_and(|s| s.nonfoil_days > 0));
    assert!(data.sales_error.is_none());
    // Set files and the land pack are cached; sales in their own folder.
    assert!(SealedCache::in_root(dir.path()).load_set("TST").is_some());
    assert!(DeckCache::in_root(dir.path())
        .get("TestBundleLandPack_TST")
        .is_some());
    assert!(dir.path().join(SalesCache::SEALED_DIR_NAME).is_dir());
}

#[tokio::test]
async fn a_second_load_uses_the_cached_set_files_unless_refreshed() {
    let fake = SealedFakes::start().await;
    let dir = tempfile::tempdir().unwrap();
    let service = Arc::new(fake.service(dir.path()));
    service.start_load(false).unwrap();
    wait_for(|| finished(service.sales_status())).await;
    assert_eq!(hits(&fake.mtgjson, "/TST.json").await, 1);
    assert_eq!(hits(&fake.mtgjson, "/SetList.json").await, 1);

    service.start_load(false).unwrap();
    wait_for(|| {
        finished(service.sales_status()) && service.loaded().is_some_and(|l| l.version == 4)
    })
    .await;
    assert_eq!(hits(&fake.mtgjson, "/TST.json").await, 1, "from the cache");
    assert_eq!(
        hits(&fake.mtgjson, "/SetList.json").await,
        1,
        "from the cache"
    );

    service.start_load(true).unwrap();
    wait_for(|| {
        finished(service.sales_status()) && service.loaded().is_some_and(|l| l.version == 6)
    })
    .await;
    assert_eq!(hits(&fake.mtgjson, "/TST.json").await, 2, "refreshed");
    assert_eq!(hits(&fake.mtgjson, "/SetList.json").await, 2, "refreshed");
}

#[tokio::test]
async fn one_load_at_a_time_and_not_too_often() {
    let fake = SealedFakes::start().await;
    let dir = tempfile::tempdir().unwrap();
    let service = Arc::new(
        fake.service(dir.path())
            .with_cooldown(Duration::from_secs(60)),
    );
    service.start_load(false).unwrap();
    assert_eq!(service.start_load(false), Err(StartError::Running));
    wait_for(|| finished(service.load_status())).await;
    match service.start_load(true) {
        Err(StartError::TooSoon { wait }) => assert!(wait <= Duration::from_secs(60)),
        other => panic!("expected TooSoon, got {other:?}"),
    }
}

#[tokio::test]
async fn sales_of_an_older_load_are_not_attached() {
    let dir = tempfile::tempdir().unwrap();
    let service = SealedService::new(dir.path(), None, MtgjsonClient::new("http://127.0.0.1:9"));
    let v1 = service.store(SealedData::default());
    let v2 = service.store(SealedData::default());
    assert_eq!((v1, v2), (1, 2));
    service.attach_sales(v1, Ok(SalesMap::new()));
    let current = service.loaded().unwrap();
    assert_eq!(current.version, 2);
    assert!(current.data.sales.is_none());
    service.attach_sales(v2, Err("Sales history fetch failed.".to_string()));
    let current = service.loaded().unwrap();
    assert_eq!(current.version, 3);
    assert_eq!(
        current.data.sales_error.as_deref(),
        Some("Sales history fetch failed.")
    );
}

#[tokio::test]
async fn failures_are_reported_without_addresses() {
    let fake = SealedFakes::empty().await;
    fake.mount_tracker().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&fake.mtgjson)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let service = Arc::new(fake.service(dir.path()));
    service.start_load(false).unwrap();
    wait_for(|| matches!(service.load_status(), JobStatus::Failed { .. })).await;
    let JobStatus::Failed { error, .. } = service.load_status() else {
        unreachable!()
    };
    assert_eq!(error, "MTGJSON SetList download failed.");
    assert!(!error.contains("127.0.0.1"));
    assert!(service.loaded().is_none());
}

#[tokio::test]
async fn a_failed_sales_history_keeps_the_ranking() {
    let fake = SealedFakes::empty().await;
    fake.mount_mtgjson().await;
    let prices: Vec<Value> = [BOX, PACK, 102].into_iter().map(price_row).collect();
    Mock::given(method("POST"))
        .and(path("/api/latest-prices"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "success": true, "data": prices })),
        )
        .mount(&fake.tracker)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/price-snapshots"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&fake.tracker)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let service = Arc::new(fake.service(dir.path()));
    service.start_load(false).unwrap();
    wait_for(|| matches!(service.sales_status(), JobStatus::Failed { .. })).await;
    let loaded = service.loaded().unwrap();
    assert_eq!(loaded.data.products.len(), 4);
    assert!(loaded.data.sales.is_none());
    let error = loaded.data.sales_error.as_deref().unwrap();
    assert!(!error.contains("127.0.0.1"), "{error}");
}

#[tokio::test]
async fn a_load_stopped_by_shutdown_stores_nothing() {
    let fake = SealedFakes::empty().await;
    fake.mount_tracker().await;
    // A slow MTGJSON keeps the load busy while the server shuts down.
    Mock::given(method("GET"))
        .and(path("/SetList.json"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(set_list())
                .set_delay(Duration::from_millis(500)),
        )
        .mount(&fake.mtgjson)
        .await;
    fake.mount_mtgjson_without_set_list().await;
    let dir = tempfile::tempdir().unwrap();
    let service = Arc::new(fake.service(dir.path()));
    service.start_load(false).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    service.shutdown();
    wait_for(|| matches!(service.load_status(), JobStatus::Cancelled { .. })).await;
    assert!(service.loaded().is_none());
    assert_eq!(hits(&fake.mtgjson, "/TST.json").await, 0);
}

#[tokio::test]
async fn simulations_are_limited() {
    let dir = tempfile::tempdir().unwrap();
    let service = SealedService::new(dir.path(), None, MtgjsonClient::new("http://127.0.0.1:9"));
    let permits = service.simulations();
    let a = permits.clone().try_acquire_owned().unwrap();
    let _b = permits.clone().try_acquire_owned().unwrap();
    assert!(permits.clone().try_acquire_owned().is_err());
    drop(a);
    assert!(permits.try_acquire_owned().is_ok());
}
