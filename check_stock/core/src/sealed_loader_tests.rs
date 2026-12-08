//! Loader tests against a fake MTGJSON and tracker.

use super::*;
use crate::api::inventory_sync::PriceField;
use crate::precon_ev::EvParams;
use crate::sealed_ev::{build_rows, SealedStatus};
use serde_json::{json, Value};
use std::path::Path;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const NOW: i64 = 1_796_000_000;
const DAY: i64 = 24 * 60 * 60;
const BOX: u64 = 900;
const GONE: u64 = 903;

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 8).unwrap()
}

fn set_list() -> Value {
    json!({ "meta": { "version": "v1" }, "data": [
        { "code": "TST", "name": "Test Set", "releaseDate": "2025-04-11", "sealedProduct": [
            { "uuid": "box", "name": "Test Play Booster Box", "category": "booster_box",
              "subtype": "play", "identifiers": { "mcmId": "900" },
              "contents": { "sealed": [{ "count": 30, "uuid": "pack" }] } },
            { "uuid": "pack", "name": "Test Play Booster Pack", "category": "booster_pack",
              "subtype": "play", "identifiers": { "mcmId": "901" },
              "contents": { "pack": [{ "code": "play", "set": "tst" }] } },
            { "uuid": "bundle", "name": "Test Bundle", "category": "bundle", "subtype": "default",
              "identifiers": { "mcmId": "902" },
              "contents": {
                "sealed": [{ "count": 9, "uuid": "pack" }],
                "card": [{ "uuid": "p1", "set": "tst", "name": "Promo", "number": "300",
                           "foil": true }],
                "deck": [{ "name": "Test Bundle Land Pack", "set": "tst" }] } },
            { "uuid": "gone", "name": "Gone Collector Pack", "category": "booster_pack",
              "subtype": "collector", "identifiers": { "mcmId": "903" },
              "contents": { "pack": [{ "code": "collector", "set": "gon" }] } }
        ] },
        { "code": "OLD", "name": "Old", "releaseDate": "2019-01-01", "sealedProduct": [
            { "uuid": "old", "name": "Old Box", "category": "booster_box", "subtype": "draft",
              "identifiers": { "mcmId": "800" },
              "contents": { "pack": [{ "code": "draft", "set": "old" }] } }
        ] }
    ]})
}

fn tst_file() -> Value {
    json!({ "data": { "code": "TST", "name": "Test Set", "releaseDate": "2025-04-11",
        "booster": { "play": {
            "boosters": [{ "contents": { "common": 1, "guest": 1 }, "weight": 1 }],
            "sheets": {
                "common": { "cards": { "c1": 1 }, "foil": false },
                "guest": { "cards": { "s1": 1, "s2": 1 }, "foil": false }
            },
            "sourceSetCodes": ["TST", "SRC"] } },
        "cards": [
            { "uuid": "c1", "name": "Common", "number": "1", "identifiers": { "mcmId": "101" } },
            { "uuid": "p1", "name": "Promo", "number": "300", "identifiers": { "mcmId": "105" } }
        ] } })
}

fn src_file() -> Value {
    json!({ "data": { "code": "SRC", "name": "Guests", "cards": [
        { "uuid": "s1", "name": "Guest", "number": "1", "identifiers": { "mcmId": "102" } },
        // Not mapped to Cardmarket yet: SRC is fetched again after a day.
        { "uuid": "s2", "name": "New Guest", "number": "2", "identifiers": {} }
    ] } })
}

fn deck_list() -> Value {
    json!({ "meta": { "version": "v2" }, "data": [
        { "code": "tst", "fileName": "TestBundleLandPack_TST", "name": "TEST BUNDLE LAND PACK" }
    ]})
}

fn deck_file() -> Value {
    json!({ "data": { "code": "TST", "name": "Test Bundle Land Pack", "mainBoard": [
        { "name": "Special Land", "count": 1, "isFoil": false, "setCode": "tst",
          "number": "1", "identifiers": { "mcmId": "106" } }
    ] } })
}

fn price_row(id: u64, trend: f64) -> Value {
    json!({ "id_product": id, "price_date": "2026-12-08", "avg": null, "low": null,
            "trend": trend, "avg1": null, "avg7": null, "avg30": null, "avg_foil": null,
            "low_foil": null, "trend_foil": trend * 2.0, "avg1_foil": null, "avg7_foil": null,
            "avg30_foil": null })
}

struct Servers {
    tracker: MockServer,
    mtgjson: MockServer,
}

async fn get(server: &MockServer, p: &str, body: Value) {
    Mock::given(method("GET"))
        .and(path(p))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(server)
        .await;
}

async fn servers() -> Servers {
    let s = Servers {
        tracker: MockServer::start().await,
        mtgjson: MockServer::start().await,
    };
    get(&s.mtgjson, "/SetList.json", set_list()).await;
    get(&s.mtgjson, "/TST.json", tst_file()).await;
    get(&s.mtgjson, "/SRC.json", src_file()).await;
    // GON.json: unknown to the fake (404).
    get(&s.mtgjson, "/DeckList.json", deck_list()).await;
    get(
        &s.mtgjson,
        "/decks/TestBundleLandPack_TST.json",
        deck_file(),
    )
    .await;
    let prices: Vec<Value> = [(900, 150.0), (901, 5.0), (902, 40.0), (903, 20.0)]
        .into_iter()
        .chain([(101, 0.1), (102, 6.0), (105, 2.0), (106, 1.0)])
        .map(|(id, t)| price_row(id, t))
        .collect();
    Mock::given(method("POST"))
        .and(path("/api/latest-prices"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "success": true, "data": prices })),
        )
        .mount(&s.tracker)
        .await;
    s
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

type LoadResult = (Result<SealedData, String>, Vec<SealedLoadEvent>);

async fn load(s: &Servers, dir: &Path, force: bool, now: i64, cancel: bool) -> LoadResult {
    let opts = SealedLoadOptions {
        tracker: InventorySyncClient::new(&s.tracker.uri()),
        mtgjson: MtgjsonClient::new(&s.mtgjson.uri()),
        force_refresh: force,
        now_unix: now,
        today: today(),
    };
    let dir = dir.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let sealed = SealedCache::with_dir(dir.join("sealed"));
        let decks = DeckCache::with_dir(dir.join("decks"));
        let events = Mutex::new(Vec::new());
        let flag = AtomicBool::new(cancel);
        let caches = SealedCaches {
            sealed: &sealed,
            decks: &decks,
        };
        let result = load_sealed(&opts, &caches, &|e| events.lock().unwrap().push(e), &flag);
        (result, events.into_inner().unwrap())
    })
    .await
    .unwrap()
}

fn params() -> EvParams {
    EvParams {
        field: PriceField::Trend,
        sealed_field: PriceField::Trend,
        cutoff: 0.5,
        foil_needs_sales: true,
    }
}

#[tokio::test]
async fn a_load_brings_contents_cards_land_packs_and_prices() {
    let s = servers().await;
    let tmp = tempfile::tempdir().unwrap();
    let (result, events) = load(&s, tmp.path(), false, NOW, false).await;
    let data = result.unwrap();

    let ids: Vec<u64> = data.products.iter().map(|p| p.id_product).collect();
    assert_eq!(ids.len(), 4, "the old set is out of the window: {ids:?}");
    assert_eq!(data.since, "2023-12-08");
    assert_eq!(data.catalog_version.as_deref(), Some("v1"));
    assert_eq!(data.set_files, 2, "TST and its source SRC");
    assert!(data.set_errors.contains_key("GON"));
    assert!(data.stale_sets.is_empty() && !data.catalog_stale);
    assert_eq!(data.cards.len(), 4, "c1, s1, s2 and the promo");
    assert_eq!(data.cards["s1"].set_code, "SRC");
    assert_eq!(data.cards["s2"].mcm_id, None);
    assert_eq!(
        data.decks.len(),
        1,
        "land pack found despite other spelling"
    );
    assert_eq!(data.deck_list_version.as_deref(), Some("v2"));
    assert_eq!(data.prices.len(), 8);
    assert!(events.contains(&SealedLoadEvent::SetFiles { done: 1, total: 1 }));

    let rows = build_rows(&data, params());
    let bx = rows.iter().find(|r| r.id_product == BOX).unwrap();
    // Per pack: common €0.10 (below cutoff) + guest ½ × €6 = €3.
    assert!((bx.ev.as_ref().unwrap().ev - 90.0).abs() < 1e-9);
    let gone = rows.iter().find(|r| r.id_product == GONE).unwrap();
    assert!(matches!(gone.status, SealedStatus::PackDataMissing(_)));
}

#[tokio::test]
async fn the_next_load_uses_the_cache_except_for_incomplete_sets() {
    let s = servers().await;
    let tmp = tempfile::tempdir().unwrap();
    load(&s, tmp.path(), false, NOW, false).await.0.unwrap();
    assert_eq!(
        SealedCache::with_dir(tmp.path().join("sealed")).load_incomplete(),
        BTreeSet::from(["SRC".to_string()])
    );

    // The same day: nothing from MTGJSON but the live deck list.
    load(&s, tmp.path(), false, NOW + 60, false)
        .await
        .0
        .unwrap();
    assert_eq!(hits(&s.mtgjson, "/SetList.json").await, 1);
    assert_eq!(hits(&s.mtgjson, "/TST.json").await, 1);
    assert_eq!(hits(&s.mtgjson, "/SRC.json").await, 1);
    assert_eq!(hits(&s.mtgjson, "/DeckList.json").await, 2);
    assert_eq!(
        hits(&s.mtgjson, "/decks/TestBundleLandPack_TST.json").await,
        1
    );
    assert_eq!(hits(&s.tracker, "/api/latest-prices").await, 2);

    // Two days later: SRC (unmapped cards) again, TST not.
    load(&s, tmp.path(), false, NOW + 2 * DAY, false)
        .await
        .0
        .unwrap();
    assert_eq!(hits(&s.mtgjson, "/TST.json").await, 1);
    assert_eq!(hits(&s.mtgjson, "/SRC.json").await, 2);
    assert_eq!(hits(&s.mtgjson, "/SetList.json").await, 1);

    // A forced refresh downloads everything again.
    load(&s, tmp.path(), true, NOW + 2 * DAY, false)
        .await
        .0
        .unwrap();
    assert_eq!(hits(&s.mtgjson, "/SetList.json").await, 2);
    assert_eq!(hits(&s.mtgjson, "/TST.json").await, 2);
}

#[tokio::test]
async fn a_failed_download_falls_back_to_the_cached_copy() {
    let s = servers().await;
    let tmp = tempfile::tempdir().unwrap();
    load(&s, tmp.path(), false, NOW, false).await.0.unwrap();

    let broken = Servers {
        tracker: s.tracker,
        mtgjson: MockServer::start().await,
    };
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&broken.mtgjson)
        .await;
    let data = load(&broken, tmp.path(), true, NOW, false).await.0.unwrap();
    assert!(data.catalog_stale);
    assert_eq!(data.stale_sets, ["SRC", "TST"]);
    assert_eq!(data.configs.len(), 1, "the cached booster data is used");
    // Without the live deck list no land pack resolves: bundles say so.
    assert!(data.decks.is_empty());
    let rows = build_rows(&data, params());
    let bundle = rows.iter().find(|r| r.id_product == 902).unwrap();
    assert_eq!(bundle.notes().0, "land pack not valued");
}

#[tokio::test]
async fn without_any_catalog_the_load_fails() {
    let s = Servers {
        tracker: MockServer::start().await,
        mtgjson: MockServer::start().await,
    };
    let tmp = tempfile::tempdir().unwrap();
    let err = load(&s, tmp.path(), false, NOW, false).await.0.unwrap_err();
    assert!(err.starts_with("MTGJSON SetList download failed"), "{err}");
}

#[tokio::test]
async fn a_cancelled_load_stops_before_the_prices() {
    let s = servers().await;
    let tmp = tempfile::tempdir().unwrap();
    let err = load(&s, tmp.path(), false, NOW, true).await.0.unwrap_err();
    assert_eq!(err, "Load cancelled");
    assert_eq!(hits(&s.tracker, "/api/latest-prices").await, 0);
    assert_eq!(hits(&s.mtgjson, "/TST.json").await, 0);
}

#[tokio::test]
async fn a_set_file_of_another_set_is_refused() {
    let s = Servers {
        tracker: MockServer::start().await,
        mtgjson: MockServer::start().await,
    };
    get(&s.mtgjson, "/SetList.json", set_list()).await;
    get(&s.mtgjson, "/TST.json", src_file()).await;
    get(&s.mtgjson, "/DeckList.json", deck_list()).await;
    Mock::given(method("POST"))
        .and(path("/api/latest-prices"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "success": true, "data": [] })),
        )
        .mount(&s.tracker)
        .await;
    let tmp = tempfile::tempdir().unwrap();
    let data = load(&s, tmp.path(), false, NOW, false).await.0.unwrap();
    assert!(
        data.set_errors["TST"].contains("names set"),
        "{:?}",
        data.set_errors
    );
    assert!(data.configs.is_empty());
    assert!(SealedCache::with_dir(tmp.path().join("sealed"))
        .load_set("TST")
        .is_none());
}
