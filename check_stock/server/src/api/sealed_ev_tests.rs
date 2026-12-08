use super::*;
use crate::api::tests::{login_ok, request, send, TestApp, PASSWORD};
use crate::sealed::tests::{wait_for, SealedFakes, BOX, BUNDLE, KIT, PACK};
use crate::sealed::SealedService;
use axum::http::Method;
use axum::Router;
use check_stock_core::api::inventory_sync::InventorySyncClient;
use check_stock_core::api::mtgjson::MtgjsonClient;
use serde_json::{json, Value};
use std::time::Duration;
use wiremock::matchers::{method, path};
use wiremock::{Mock, ResponseTemplate};

const PARAMS: &str = "field=trend&sealed_field=trend&cutoff=0.5&foil_needs_sales=true";

async fn user(app: &TestApp) -> (Router, String) {
    app.add_user("analyst", &["sealed_ev.use"]).await;
    let router = app.router();
    let cookie = login_ok(&router, "analyst", PASSWORD).await;
    (router, cookie)
}

fn app_with(fake: &SealedFakes, cooldown: Duration) -> TestApp {
    let tracker = fake.tracker.uri();
    let mtgjson = fake.mtgjson.uri();
    TestApp::new().with(|state, dir| {
        state.with_sealed(
            SealedService::new(
                &dir.join("cache"),
                Some(InventorySyncClient::new(&tracker)),
                MtgjsonClient::new(&mtgjson),
            )
            .with_cooldown(cooldown),
        )
    })
}

/// A logged-in user with `sealed_ev.use`, against the fake services.
async fn with_fakes(fake: &SealedFakes) -> (TestApp, Router, String) {
    let app = app_with(fake, Duration::ZERO);
    let (router, cookie) = user(&app).await;
    (app, router, cookie)
}

async fn get(router: &Router, uri: &str, cookie: &str) -> (StatusCode, Value) {
    let (status, _, body) = send(router, request(Method::GET, uri, None, Some(cookie))).await;
    (status, body)
}

async fn start_load(router: &Router, cookie: &str) -> (StatusCode, axum::http::HeaderMap, Value) {
    send(
        router,
        request(
            Method::POST,
            "/api/sealed-ev/load",
            Some(json!({ "refresh_mtgjson": false })),
            Some(cookie),
        ),
    )
    .await
}

/// Loads and waits until the sales history is in.
async fn loaded(app: &TestApp, router: &Router, cookie: &str) {
    let (status, _, body) = start_load(router, cookie).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    let sealed = app.state.sealed.clone();
    wait_for(|| sealed.loaded().is_some_and(|l| l.data.sales.is_some())).await;
}

async fn ranking(router: &Router, cookie: &str, extra: &str) -> Value {
    let (status, body) = get(
        router,
        &format!("/api/sealed-ev/ranking?{PARAMS}&{extra}"),
        cookie,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{extra}: {body}");
    body
}

fn ids(body: &Value) -> Vec<u64> {
    body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id_product"].as_u64().unwrap())
        .collect()
}

fn close(value: &Value, expected: f64) -> bool {
    value.as_f64().is_some_and(|v| (v - expected).abs() < 1e-9)
}

#[tokio::test]
async fn the_status_says_what_is_loaded() {
    let fake = SealedFakes::start().await;
    let (app, router, cookie) = with_fakes(&fake).await;
    let (status, body) = get(&router, "/api/sealed-ev/status", &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["configured"], true);
    assert_eq!(body["load"]["state"], "idle");
    assert_eq!(body["loaded"], Value::Null);

    loaded(&app, &router, &cookie).await;
    let (_, body) = get(&router, "/api/sealed-ev/status", &cookie).await;
    assert_eq!(body["load"]["state"], "finished");
    assert_eq!(body["sales"]["state"], "finished");
    let info = &body["loaded"];
    assert_eq!(info["products"], 4);
    assert_eq!(info["valued"], 3, "the kit's packs are missing");
    assert_eq!(info["catalog_version"], "v1");
    assert_eq!(info["catalog_stale"], false);
    assert_eq!(info["set_files"], 1);
    assert_eq!(info["missing_sets"], 1);
    assert_eq!(info["stale_sets"], 0);
    assert_eq!(info["sales_loaded"], true);
    assert!(info["version"].as_u64().unwrap() >= 2);
}

#[tokio::test]
async fn the_ranking_values_boxes_packs_bundles_and_kits() {
    let fake = SealedFakes::start().await;
    let (app, router, cookie) = with_fakes(&fake).await;
    let (status, body) = get(
        &router,
        &format!("/api/sealed-ev/ranking?{PARAMS}&sort=ratio&desc=true"),
        &cookie,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "not_loaded");

    loaded(&app, &router, &cookie).await;
    let body = ranking(&router, &cookie, "sort=ratio&desc=true").await;
    assert_eq!(body["total"], 4);
    assert_eq!(body["valued"], 3);
    // A pack: the common (0.10) is below the cutoff; 3:1 rare (6) or
    // mythic (20) = 9.50. Bundle: 9 packs + foil promo (4) + land (1) =
    // 90.50 / 40; pack 9.50 / 5; box 30 packs = 285 / 190.
    assert_eq!(ids(&body), vec![BUNDLE, PACK, BOX, KIT]);
    let rows = body["rows"].as_array().unwrap();
    let bundle = &rows[0];
    assert_eq!(bundle["kind"], "bundle");
    assert_eq!(bundle["state"], "ready");
    assert!(close(&bundle["ev"]["ev"], 90.5), "{bundle}");
    assert!(close(&bundle["ev"]["per_pack"], 90.5 / 9.0));
    assert_eq!(bundle["ev"]["packs"], 9);
    assert!(close(&bundle["ratio"], 90.5 / 40.0));
    assert!(close(&bundle["sealed_price"], 40.0));
    assert!(
        bundle["ev"]["liquid"].as_f64().is_some(),
        "liquid EV once the sales are in"
    );
    assert_eq!(
        bundle["cardmarket_url"],
        format!("https://www.cardmarket.com/en/Magic/Products?idProduct={BUNDLE}")
    );
    let pack = &rows[1];
    assert_eq!(pack["kind"], "booster_pack");
    assert!(close(&pack["ev"]["ev"], 9.5));
    assert!(close(&pack["ev"]["gross"], 9.6));
    let bx = &rows[2];
    assert_eq!(bx["kind"], "booster_box");
    assert!(close(&bx["ev"]["ev"], 285.0));
    let kit = &rows[3];
    assert_eq!(kit["kind"], "prerelease_kit");
    assert_eq!(kit["state"], "pack_data_missing");
    assert_eq!(kit["ev"], Value::Null);
    assert_eq!(kit["note"], "pack contents missing");
    assert_eq!(kit["note_detail"], "GON prerelease");

    // A higher cutoff drops the rare.
    let (_, body) = get(
        &router,
        "/api/sealed-ev/ranking?field=trend&sealed_field=trend&cutoff=10&foil_needs_sales=true&sort=ev&desc=false",
        &cookie,
    )
    .await;
    let pack = body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id_product"] == PACK)
        .unwrap()
        .clone();
    assert!(close(&pack["ev"]["ev"], 5.0), "{pack}");
}

#[tokio::test]
async fn kinds_filters_and_sorting() {
    let fake = SealedFakes::start().await;
    let (app, router, cookie) = with_fakes(&fake).await;
    loaded(&app, &router, &cookie).await;
    let body = ranking(&router, &cookie, "sort=name&desc=false&kind=bundle").await;
    assert_eq!(ids(&body), vec![BUNDLE]);
    assert_eq!(body["total"], 4, "totals before the filters");
    let body = ranking(&router, &cookie, "sort=name&desc=false&kind=prerelease_kit").await;
    assert_eq!(ids(&body), vec![KIT]);
    let body = ranking(&router, &cookie, "sort=name&desc=false&hide_unvalued=true").await;
    assert_eq!(ids(&body), vec![BUNDLE, BOX, PACK]);
    let body = ranking(&router, &cookie, "sort=sealed&desc=true&filter=TST").await;
    assert_eq!(ids(&body), vec![BOX, BUNDLE, KIT, PACK]);
    let body = ranking(&router, &cookie, "sort=name&desc=false&filter=booster").await;
    assert_eq!(ids(&body), vec![BOX, PACK]);
    let body = ranking(&router, &cookie, "sort=per_pack&desc=true").await;
    assert_eq!(ids(&body)[0], BUNDLE);
}

#[tokio::test]
async fn invalid_parameters_are_refused() {
    let fake = SealedFakes::start().await;
    let (app, router, cookie) = with_fakes(&fake).await;
    loaded(&app, &router, &cookie).await;
    for (query, code) in [
        ("field=trend&sealed_field=avg7&cutoff=0.5&foil_needs_sales=true&sort=ratio&desc=true", "invalid_params"),
        ("field=trend&sealed_field=trend&cutoff=101&foil_needs_sales=true&sort=ratio&desc=true", "invalid_params"),
        ("field=trend&sealed_field=trend&cutoff=NaN&foil_needs_sales=true&sort=ratio&desc=true", "invalid_params"),
        ("field=trend&sealed_field=trend&cutoff=0.5&foil_needs_sales=true&sort=ratio&desc=true&kind=deck", "invalid_request"),
        ("field=trend&sealed_field=trend&cutoff=0.5&foil_needs_sales=true&sort=price&desc=true", "invalid_request"),
        ("field=trend&sealed_field=trend&cutoff=0.5&foil_needs_sales=true&sort=ratio&desc=true&x=1", "invalid_request"),
        ("field=trend&sealed_field=trend&cutoff=0.5&foil_needs_sales=true", "invalid_request"),
    ] {
        let (status, body) = get(&router, &format!("/api/sealed-ev/ranking?{query}"), &cookie).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query}: {body}");
        assert_eq!(body["error"]["code"], code, "{query}");
    }
    let long = "x".repeat(MAX_FILTER_LEN + 1);
    let (status, _) = get(
        &router,
        &format!("/api/sealed-ev/ranking?{PARAMS}&sort=ratio&desc=true&filter={long}"),
        &cookie,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = get(
        &router,
        &format!("/api/sealed-ev/products/{BUNDLE}?{PARAMS}&sort=ratio"),
        &cookie,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_bundle_shows_packs_cards_promos_land_pack_and_spread() {
    let fake = SealedFakes::start().await;
    let (app, router, cookie) = with_fakes(&fake).await;
    let (status, body) = get(
        &router,
        &format!("/api/sealed-ev/products/{BUNDLE}?{PARAMS}"),
        &cookie,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "not_loaded");
    loaded(&app, &router, &cookie).await;

    let (status, body) = get(
        &router,
        &format!("/api/sealed-ev/products/{BUNDLE}?{PARAMS}"),
        &cookie,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["row"]["id_product"], BUNDLE);

    let packs = body["packs"].as_array().unwrap();
    assert_eq!(packs.len(), 1);
    assert_eq!(packs[0]["set_code"], "TST");
    assert_eq!(packs[0]["booster"], "play");
    assert_eq!(packs[0]["count"], 9);
    assert!(close(&packs[0]["ev"], 9.5));
    assert!(close(&packs[0]["cards"], 2.0));
    let sheets = packs[0]["sheets"].as_array().unwrap();
    assert_eq!(sheets.len(), 3);
    let rare = sheets.iter().find(|s| s["name"] == "rare").unwrap();
    assert!(close(&rare["picks"], 0.75));
    assert!(close(&rare["ev_per_pick"], 6.0));
    assert!(close(&rare["ev_per_pack"], 4.5));
    assert!(close(&rare["coverage"], 1.0));

    let top: Vec<(&str, bool)> = body["top"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (c["name"].as_str().unwrap(), c["fixed"].as_bool().unwrap()))
        .collect();
    // Mythic 2.25 × 20 = 45, rare 6.75 × 6 = 40.5, foil promo 4, common 0.
    assert_eq!(
        top,
        vec![
            ("Mythic Card", false),
            ("Rare Card", false),
            ("Promo", true),
            ("Common Card", false)
        ]
    );
    let mythic = &body["top"][0];
    assert_eq!(mythic["rank"], 1);
    assert!(close(&mythic["expected"], 2.25));
    assert!(close(&mythic["value"], 45.0));
    assert_eq!(mythic["counted"], true);
    assert_eq!(body["top"][3]["counted"], false);
    assert_eq!(body["top"][3]["note"], "below cutoff");

    let promo = &body["promos"][0];
    assert_eq!(promo["name"], "Promo");
    assert_eq!(promo["foil"], true);
    assert!(close(&promo["unit"], 4.0));
    assert!(close(&promo["line"], 4.0));
    assert_eq!(body["land_packs"][0]["name"], "Test Bundle Land Pack");
    assert!(close(&body["land_packs"][0]["ev"], 1.0));
    assert_eq!(body["land_packs"][0]["copies"], 1);
    assert_eq!(
        body["extras"],
        json!([{ "name": "Spindown life counter", "count": 1 }])
    );

    let spread = &body["spread"];
    assert_eq!(spread["samples"], 2000);
    // 9 packs of 6 or 20 plus 5: never below 59.
    assert!(spread["p10"].as_f64().unwrap() >= 59.0, "{spread}");
    assert!(spread["p10"].as_f64() <= spread["median"].as_f64());
    assert!(spread["median"].as_f64() <= spread["p90"].as_f64());
    assert!(
        (spread["mean"].as_f64().unwrap() - 90.5).abs() < 3.0,
        "{spread}"
    );
    assert!(close(&spread["chance_at_least_sealed"], 1.0));

    // The same seed every time: the page doesn't flicker.
    let (_, again) = get(
        &router,
        &format!("/api/sealed-ev/products/{BUNDLE}?{PARAMS}"),
        &cookie,
    )
    .await;
    assert_eq!(again["spread"], body["spread"]);
}

#[tokio::test]
async fn products_without_values_have_no_breakdown() {
    let fake = SealedFakes::start().await;
    let (app, router, cookie) = with_fakes(&fake).await;
    loaded(&app, &router, &cookie).await;
    let (status, body) = get(
        &router,
        &format!("/api/sealed-ev/products/{KIT}?{PARAMS}"),
        &cookie,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["row"]["state"], "pack_data_missing");
    assert_eq!(body["spread"], Value::Null);
    assert_eq!(body["top"], json!([]));

    let (status, body) = get(
        &router,
        &format!("/api/sealed-ev/products/12345?{PARAMS}"),
        &cookie,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "unknown_product");
    let (status, _) = get(
        &router,
        &format!("/api/sealed-ev/products/abc?{PARAMS}"),
        &cookie,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn loads_are_not_started_too_often() {
    let fake = SealedFakes::start().await;
    let app = app_with(&fake, Duration::from_secs(60));
    let (router, cookie) = user(&app).await;
    let (status, _, _) = start_load(&router, &cookie).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    // While it runs, asking again just answers with the status.
    let (status, _, body) = start_load(&router, &cookie).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert!(body["load"]["state"] == "running" || body["load"]["state"] == "finished");
    let sealed = app.state.sealed.clone();
    wait_for(|| !sealed.load_status().is_running()).await;
    let (status, headers, body) = start_load(&router, &cookie).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(body["error"]["code"], "too_soon");
    let wait: u64 = headers[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=60).contains(&wait));
    // Unknown fields are refused.
    let (status, _, _) = send(
        &router,
        request(
            Method::POST,
            "/api/sealed-ev/load",
            Some(json!({ "refresh_mtgjson": true, "url": "http://example.com" })),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn without_a_tracker_the_page_says_so() {
    let app = TestApp::new();
    let (router, cookie) = user(&app).await;
    let (_, body) = get(&router, "/api/sealed-ev/status", &cookie).await;
    assert_eq!(body["configured"], false);
    let (status, _, body) = start_load(&router, &cookie).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "not_configured");
}

#[tokio::test]
async fn failed_downloads_show_no_details() {
    let fake = SealedFakes::start().await;
    // The land pack fails to download.
    Mock::given(method("GET"))
        .and(path("/decks/TestBundleLandPack_TST.json"))
        .respond_with(ResponseTemplate::new(500).set_body_string("internal secret"))
        .with_priority(1)
        .mount(&fake.mtgjson)
        .await;
    let (app, router, cookie) = with_fakes(&fake).await;
    loaded(&app, &router, &cookie).await;
    let body = ranking(&router, &cookie, "sort=name&desc=false").await;
    let bundle = body["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id_product"] == BUNDLE)
        .unwrap()
        .clone();
    assert_eq!(bundle["state"], "ready");
    assert_eq!(bundle["note"], "land pack not valued");
    assert!(close(&bundle["ev"]["ev"], 89.5));
    assert_eq!(bundle["ev"]["unvalued_decks"], 1);
    let (_, status) = get(&router, "/api/sealed-ev/status", &cookie).await;
    for text in [body.to_string(), status.to_string()] {
        assert!(!text.contains("127.0.0.1"), "{text}");
        assert!(!text.contains("secret"), "{text}");
        assert!(!text.contains("404"), "{text}");
    }
}

#[tokio::test]
async fn settings_are_kept_per_user() {
    let app = TestApp::new();
    let (router, cookie) = user(&app).await;
    let (status, body) = get(&router, "/api/sealed-ev/settings", &cookie).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["settings"], body["defaults"]);
    assert_eq!(body["defaults"]["field"], "trend");
    assert_eq!(body["defaults"]["cutoff"], 0.5);
    assert_eq!(body["defaults"]["sort"], "ratio");
    assert_eq!(body["defaults"]["kind"], "all");

    let mut mine = body["defaults"].clone();
    mine["field"] = json!("avg7");
    mine["sealed_field"] = json!("low");
    mine["sort"] = json!("per_pack");
    mine["kind"] = json!("booster_box");
    mine["hide_unvalued"] = json!(true);
    for _ in 0..2 {
        // The second time nothing changes: no second audit entry.
        let (status, _, saved) = send(
            &router,
            request(
                Method::PUT,
                "/api/sealed-ev/settings",
                Some(mine.clone()),
                Some(&cookie),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
    }
    let (_, body) = get(&router, "/api/sealed-ev/settings", &cookie).await;
    assert_eq!(body["settings"], mine);

    let mut bad = mine.clone();
    bad["sealed_field"] = json!("avg1");
    let (status, _, body) = send(
        &router,
        request(
            Method::PUT,
            "/api/sealed-ev/settings",
            Some(bad),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"]["code"], "invalid_params");
    let mut unknown = mine.clone();
    unknown["extra"] = json!(1);
    let (status, _, _) = send(
        &router,
        request(
            Method::PUT,
            "/api/sealed-ev/settings",
            Some(unknown),
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let entries = app
        .state
        .db
        .read(|conn| crate::audit::list(conn, None, 50))
        .await
        .unwrap();
    let changes = entries
        .iter()
        .filter(|e| e.action == "settings.changed" && e.target.as_deref() == Some("sealed_ev"))
        .count();
    assert_eq!(changes, 1);
}

#[tokio::test]
async fn precon_users_cannot_use_it() {
    let app = TestApp::new();
    app.add_user("precon", &["precon_ev.use"]).await;
    let router = app.router();
    let cookie = login_ok(&router, "precon", PASSWORD).await;
    let (status, _) = get(&router, "/api/sealed-ev/status", &cookie).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}
