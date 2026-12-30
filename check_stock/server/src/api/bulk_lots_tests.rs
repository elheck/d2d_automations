use crate::api::tests::{login_ok, request, send, TestApp, PASSWORD};
use crate::bins::tests::{keep_file, HEADER};
use crate::bulk::BulkService;
use axum::http::{header, Method, StatusCode};
use axum::Router;
use check_stock_core::category::DEFAULT_CATEGORY;
use check_stock_core::inventory_db::sync_inventory_on_conn;
use check_stock_core::io::parse_csv;
use serde_json::{json, Value};

const ALL: [&str; 3] = ["bulk_lot.build", "bulk_lot.finish", "bulk_lot.manage"];

/// Six commons (two copies each, €0.10, bins A-0-0-1…6) and a rare, in
/// stock since 2025 (old enough for the default 90 days).
fn export() -> String {
    let mut csv = format!("{HEADER}\n");
    for i in 1..=6 {
        csv.push_str(&format!(
            "{i},2,Common {i},Test Set,TST,{i},NM,English,,,Regular,0.10,,A-0-0-{i}-L3-R,,,,,Common,\n"
        ));
    }
    csv.push_str(
        "7,1,Rare Card,Test Set,TST,7,NM,English,,,Regular,0.10,,A-0-0-7-L3-R,,,,,Rare,\n",
    );
    csv
}

async fn stocked() -> TestApp {
    let app = TestApp::new();
    app.state
        .db
        .write(|conn| {
            let cards = parse_csv(export().as_bytes(), 100).unwrap();
            sync_inventory_on_conn(conn, &cards, DEFAULT_CATEGORY, "2025-01-01")?;
            Ok(keep_file(conn, &export()))
        })
        .await
        .unwrap();
    app
}

async fn user(app: &TestApp, name: &str, keys: &[&str]) -> (Router, String) {
    app.add_user(name, keys).await;
    let router = app.router();
    let cookie = login_ok(&router, name, PASSWORD).await;
    (router, cookie)
}

async fn call(
    router: &Router,
    cookie: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let (status, _, body) = send(router, request(method, path, body, Some(cookie))).await;
    (status, body)
}

fn spec(size: u32) -> Value {
    json!({
        "size": size, "rarities": ["common"], "card_type": "any", "exclude_basic_lands": true,
        "foil": "non_foil", "excluded_conditions": [], "excluded_languages": [],
        "max_price": 0.25, "min_age_days": 90, "max_copies_per_name": 1, "hits": 0,
        "hit_min_price": 0.5, "order": "nearby", "seed": 1
    })
}

async fn draft(router: &Router, cookie: &str, size: u32) -> Value {
    let (status, body) = call(
        router,
        cookie,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": spec(size) })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn piles(draft: &Value) -> Vec<Value> {
    draft["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["pile"].clone())
        .collect()
}

async fn pick_all(router: &Router, cookie: &str, draft: &Value) {
    let (status, body) = call(
        router,
        cookie,
        Method::PUT,
        "/api/bulk-lots/draft/picked",
        Some(json!({ "piles": piles(draft), "picked": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

async fn finish(router: &Router, cookie: &str) -> (StatusCode, Value) {
    call(
        router,
        cookie,
        Method::POST,
        "/api/bulk-lots/finish",
        Some(json!({ "name": "4 Commons", "price": 2.0 })),
    )
    .await
}

/// `spec(size)` with unlisted copies (`(lot, copies)`) and a lot filter.
fn mixed_spec(size: u32, unlisted: &[(&str, u32)], lots: &[&str]) -> Value {
    let mut spec = spec(size);
    spec["unlisted"] = unlisted
        .iter()
        .map(|(lot, copies)| json!({ "lot": lot, "copies": copies }))
        .collect();
    spec["purchase_lots"] = json!(lots);
    spec
}

/// Gives `L13` a cost, so it is a purchase lot the data knows without stock.
async fn know_l13(app: &TestApp) {
    app.state
        .db
        .write(|conn| {
            check_stock_core::inventory_db::set_lot_cost_conn(conn, "L13", 20.0, "2025-01-01")
        })
        .await
        .unwrap();
}

fn backups(app: &TestApp) -> usize {
    std::fs::read_dir(app.dir.path())
        .unwrap()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("inventory.db.bulklot-"))
        .count()
}

#[tokio::test]
async fn options_and_preview_follow_the_rules() {
    let app = stocked().await;
    let (router, cookie) = user(&app, "builder", &["bulk_lot.build"]).await;
    let (status, options) = call(
        &router,
        &cookie,
        Method::GET,
        "/api/bulk-lots/options",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{options}");
    assert_eq!(options["default_spec"]["size"], 100);
    assert_eq!(options["presets"][0]["label"], "100 commons");
    assert_eq!(options["languages"][0]["language"], "English");
    assert_eq!(options["conditions"][0], "NM");

    let (status, preview) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(json!({ "spec": spec(4) })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["summary"]["copies"], 4);
    assert_eq!(preview["size"], 4);
    assert_eq!(
        preview["lines"].as_array().unwrap().len(),
        4,
        "one per name"
    );
    assert_eq!(
        preview["lines"][0]["location"], "A-0-0-1-L3-R",
        "closest together, shelf order"
    );
    assert_eq!(preview["types_needed"], 0);
    assert_eq!(preview["default_name"], "4 Commons");
    // Too big a lot names the rule that limits it.
    let (_, big) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(json!({ "spec": spec(50) })),
    )
    .await;
    assert_eq!(big["summary"]["copies"], 6);
    assert!(big["funnel"]["bottleneck"].is_string());
    // Regression: the name said 50, the cards asked for.
    assert_eq!(big["default_name"], "6 Commons");

    for bad in [
        json!({ "spec": spec(0) }),
        json!({ "spec": { "size": 4 } }),
        json!({ "spec": spec(4), "extra": 1 }),
    ] {
        let (status, _) = call(
            &router,
            &cookie,
            Method::POST,
            "/api/bulk-lots/preview",
            Some(bad),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

#[tokio::test]
async fn a_full_lot_with_hits_names_no_tightest_rule() {
    let app = stocked().await;
    let (router, cookie) = user(&app, "builder", &["bulk_lot.build"]).await;
    // Six commons at €0.10 and the rare at €0.10: with a cap of €0.05 only
    // the hits are left, and they fill the lot.
    let mut hits = spec(3);
    hits["max_price"] = json!(0.05);
    hits["hits"] = json!(3);
    hits["hit_min_price"] = json!(0.1);
    for (size, bottleneck) in [(3, Value::Null), (5, json!("≤ €0.05 per card"))] {
        hits["size"] = json!(size);
        let (status, preview) = call(
            &router,
            &cookie,
            Method::POST,
            "/api/bulk-lots/preview",
            Some(json!({ "spec": hits })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        assert_eq!(preview["summary"]["copies"], 3);
        assert_eq!(preview["funnel"]["bottleneck"], bottleneck, "size {size}");
    }
}

#[tokio::test]
async fn a_draft_is_picked_replaced_and_finished_with_backup_csv_and_audit() {
    let app = stocked().await;
    let (router, cookie) = user(&app, "seller", &ALL).await;
    let made = draft(&router, &cookie, 4).await;
    assert_eq!(made["lines"].as_array().unwrap().len(), 4);

    // Not picked yet: nothing to record.
    let (status, body) = finish(&router, &cookie).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "nothing_picked");

    // A card that cannot be found is replaced by the next one.
    let gone = piles(&made)[1].clone();
    let (status, replaced) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/draft/replace",
        Some(json!({ "pile": gone })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replaced}");
    assert_eq!(replaced["added"], 1);
    let after = &replaced["draft"];
    assert!(!piles(after).contains(&gone));
    assert_eq!(after["summary"]["copies"], 4);

    let (_, current) = call(&router, &cookie, Method::GET, "/api/bulk-lots/draft", None).await;
    pick_all(&router, &cookie, &current).await;
    let (_, info) = call(&router, &cookie, Method::GET, "/api/data-info", None).await;
    let before = info["inventory_version"].as_i64().unwrap();
    let (status, done) = finish(&router, &cookie).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["copies"], 4);
    assert_eq!(done["data_version"], before + 1);
    assert_eq!(backups(&app), 1);
    let (_, draft_after) = call(&router, &cookie, Method::GET, "/api/bulk-lots/draft", None).await;
    assert_eq!(draft_after, Value::Null, "the draft is used up");

    let id = done["id"].as_i64().unwrap();
    let (status, headers, csv) = send(
        &router,
        request(
            Method::GET,
            &format!("/api/bulk-lots/{id}/csv"),
            None,
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(headers[header::CONTENT_DISPOSITION]
        .to_str()
        .unwrap()
        .ends_with(".csv\""));
    let lines: Vec<&str> = csv.as_str().unwrap().lines().collect();
    assert_eq!(lines.len(), 5);
    assert!(lines[1..].iter().all(|l| l.contains(",-1,")), "{lines:?}");

    let (_, history) = call(&router, &cookie, Method::GET, "/api/bulk-lots", None).await;
    assert_eq!(history[0]["status"], "awaiting_import");
    assert_eq!(history[0]["price"], 2.0);
    assert_eq!(history[0]["pending_copies"], 4);
    assert_eq!(history[0]["csv_available"], true);
    let actions = app.audit_actions().await;
    assert_eq!(actions[0].0, "bulk_lot.finished");
    assert_eq!(actions[0].2["cards"].as_array().unwrap().len(), 4);

    // The copies are reserved: a new lot cannot take them again.
    let (_, preview) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(json!({ "spec": spec(4) })),
    )
    .await;
    assert_eq!(preview["summary"]["copies"], 4);
    assert_eq!(preview["funnel"]["reserved"], 4);
}

async fn replace_pile(router: &Router, cookie: &str, pile: &Value) -> Value {
    let (status, body) = call(
        router,
        cookie,
        Method::POST,
        "/api/bulk-lots/draft/replace",
        Some(json!({ "pile": pile })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// A draft of 3 copies, up to 2 per name: a full pile and half of another.
async fn draft_with_half_a_pile(router: &Router, cookie: &str) -> Value {
    let mut spec = spec(3);
    spec["max_copies_per_name"] = json!(2);
    let (status, made) = call(
        router,
        cookie,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": spec })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(copies(&made), [2, 1]);
    made
}

fn copies(draft: &Value) -> Vec<i64> {
    let lines = draft["lines"].as_array().unwrap();
    lines
        .iter()
        .map(|l| l["copies"].as_i64().unwrap())
        .collect()
}

#[tokio::test]
async fn replacing_never_lists_a_pile_twice() {
    // Regression: the replacement took the free copy of a pile already in
    // the lot as a second line of it, which the page could not take away.
    let app = stocked().await;
    let (router, cookie) = user(&app, "seller", &ALL).await;
    let made = draft_with_half_a_pile(&router, &cookie).await;
    let half = piles(&made)[1].clone();
    pick_all(&router, &cookie, &made).await;

    // Other cards come first, and the ticks stay.
    let mut current = replace_pile(&router, &cookie, &piles(&made)[0]).await["draft"].clone();
    assert_eq!(copies(&current), [1, 2]);
    assert_eq!(piles(&current)[0], half);
    assert_eq!(current["lines"][0]["picked"], true);

    // Until only that pile is left: its line grows and asks to be picked.
    for _ in 0..4 {
        let other = piles(&current).into_iter().find(|p| *p != half).unwrap();
        current = replace_pile(&router, &cookie, &other).await["draft"].clone();
    }
    assert_eq!(piles(&current), [half]);
    assert_eq!(copies(&current), [2]);
    assert_eq!(current["lines"][0]["picked"], false);
}

#[tokio::test]
async fn a_saved_draft_with_a_pile_twice_is_repaired() {
    let app = stocked().await;
    let (router, cookie) = user(&app, "seller", &ALL).await;
    let made = draft_with_half_a_pile(&router, &cookie).await;
    let half = piles(&made)[1].clone();
    // As an earlier version saved it.
    app.state
        .db
        .write(|conn| {
            conn.execute(
                "UPDATE srv_bulk_lot_drafts SET picks = json_insert(picks, '$[#]', json_extract(picks, '$[1]'))",
                [],
            )
        })
        .await
        .unwrap();
    let (_, view) = call(&router, &cookie, Method::GET, "/api/bulk-lots/draft", None).await;
    assert_eq!(piles(&view), piles(&made));
    assert_eq!(copies(&view), [2, 2]);
    let (status, body) = call(
        &router,
        &cookie,
        Method::PUT,
        "/api/bulk-lots/draft/picked",
        Some(json!({ "piles": [half], "picked": true })),
    )
    .await;
    assert_eq!((status, &body["picked"]), (StatusCode::OK, &json!(1)));
    let (status, done) = finish(&router, &cookie).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(done["copies"], 2);
}

#[tokio::test]
async fn a_tick_during_a_replacement_is_kept() {
    // Regression: the replacement wrote back the draft it had read before
    // the tick.
    let app = stocked().await;
    let (router, cookie) = user(&app, "seller", &ALL).await;
    for _ in 0..20 {
        let made = draft(&router, &cookie, 4).await;
        let all = piles(&made);
        let tick = call(
            &router,
            &cookie,
            Method::PUT,
            "/api/bulk-lots/draft/picked",
            Some(json!({ "piles": [all[0]], "picked": true })),
        );
        let (_, (status, body)) = tokio::join!(replace_pile(&router, &cookie, &all[1]), tick);
        assert_eq!(status, StatusCode::OK, "{body}");
        let (_, view) = call(&router, &cookie, Method::GET, "/api/bulk-lots/draft", None).await;
        assert!(!piles(&view).contains(&all[1]));
        assert_eq!(view["lines"][0]["pile"], all[0]);
        assert_eq!(view["lines"][0]["picked"], true, "the tick was lost");
    }
}

#[tokio::test]
async fn copies_taken_by_another_lot_meanwhile_are_refused_and_replaced() {
    let app = stocked().await;
    let (router, anna) = user(&app, "anna", &ALL).await;
    let (_, ben) = user(&app, "ben", &ALL).await;
    // Both choose the same commons (one copy each of 6 piles with 2 copies:
    // ask for 6 with up to 2 per name so both take all copies of 3 piles).
    let both = |size| {
        let mut s = spec(size);
        s["max_copies_per_name"] = json!(2);
        s
    };
    let (_, a) = call(
        &router,
        &anna,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": both(6) })),
    )
    .await;
    let (_, b) = call(
        &router,
        &ben,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": both(6) })),
    )
    .await;
    assert_eq!(piles(&a), piles(&b), "the same cards");
    pick_all(&router, &anna, &a).await;
    pick_all(&router, &ben, &b).await;
    let (status, _) = finish(&router, &anna).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = finish(&router, &ben).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "taken");
    assert_eq!(body["error"]["message"], "3 picked cards are no longer free (another lot or a discard took the copies); replace them");

    let (_, view) = call(&router, &ben, Method::GET, "/api/bulk-lots/draft", None).await;
    let taken: Vec<Value> = view["lines"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["free"].as_i64() < l["copies"].as_i64())
        .map(|l| l["pile"].clone())
        .collect();
    assert_eq!(taken.len(), 3);
    let mut last = Value::Null;
    for pile in taken {
        let (_, replaced) = call(
            &router,
            &ben,
            Method::POST,
            "/api/bulk-lots/draft/replace",
            Some(json!({ "pile": pile })),
        )
        .await;
        last = replaced["draft"].clone();
    }
    pick_all(&router, &ben, &last).await;
    let (status, body) = finish(&router, &ben).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test]
async fn prices_are_corrected_with_a_check_and_hidden_from_builders() {
    let app = stocked().await;
    let (router, seller) = user(&app, "seller", &ALL).await;
    let made = draft(&router, &seller, 2).await;
    pick_all(&router, &seller, &made).await;
    let (_, done) = finish(&router, &seller).await;
    let id = done["id"].as_i64().unwrap();

    let path = format!("/api/bulk-lots/{id}/price");
    let (status, _) = call(
        &router,
        &seller,
        Method::PUT,
        &path,
        Some(json!({ "price": 3.0, "expected": 2.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = call(
        &router,
        &seller,
        Method::PUT,
        &path,
        Some(json!({ "price": 9.0, "expected": 2.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body["error"]["message"].as_str().unwrap().contains("3.00"));
    let (status, _) = call(
        &router,
        &seller,
        Method::PUT,
        &path,
        Some(json!({ "price": 100001.0, "expected": 3.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let price_change = app
        .audit_actions()
        .await
        .into_iter()
        .find(|a| a.0 == "bulk_lot.price_changed")
        .unwrap();
    assert_eq!(
        (
            price_change.2["before"].as_f64(),
            price_change.2["after"].as_f64()
        ),
        (Some(2.0), Some(3.0))
    );

    let (_, builder) = user(&app, "builder", &["bulk_lot.build"]).await;
    let (_, history) = call(&router, &builder, Method::GET, "/api/bulk-lots", None).await;
    assert_eq!(history[0]["price"], Value::Null);
    assert_eq!(history[0]["listed_value"], Value::Null);
    let (status, _) = call(
        &router,
        &builder,
        Method::PUT,
        &path,
        Some(json!({ "price": 1.0, "expected": 3.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, cards) = call(
        &router,
        &builder,
        Method::GET,
        &format!("/api/bulk-lots/{id}/cards"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cards["cards"].as_array().unwrap().len(), 2);
    assert_eq!(cards["unlisted"], json!([]));
}

#[tokio::test]
async fn undoing_after_an_import_took_copies_out_needs_their_number() {
    let app = stocked().await;
    let (router, seller) = user(&app, "seller", &ALL).await;
    let made = draft(&router, &seller, 2).await;
    pick_all(&router, &seller, &made).await;
    let (_, done) = finish(&router, &seller).await;
    let id = done["id"].as_i64().unwrap();

    // An import without the two lot copies (Common 1 and Common 2 at 1 left).
    app.state
        .db
        .write(|conn| {
            let csv = export()
                .replace("1,2,Common 1,", "1,1,Common 1,")
                .replace("2,2,Common 2,", "2,1,Common 2,");
            let cards = parse_csv(csv.as_bytes(), 100).unwrap();
            sync_inventory_on_conn(conn, &cards, DEFAULT_CATEGORY, "2026-11-01")
        })
        .await
        .unwrap();
    let (_, history) = call(&router, &seller, Method::GET, "/api/bulk-lots", None).await;
    assert_eq!(history[0]["pending_copies"], 0);
    assert_eq!(history[0]["status"], "done");

    let path = format!("/api/bulk-lots/{id}/undo");
    let (status, body) = call(&router, &seller, Method::POST, &path, Some(json!({}))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "confirmation_needed");
    let (status, body) = call(
        &router,
        &seller,
        Method::POST,
        &path,
        Some(json!({ "confirm_removed": "1" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "confirmation_wrong");
    let (status, body) = call(
        &router,
        &seller,
        Method::POST,
        &path,
        Some(json!({ "confirm_removed": "2" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, history) = call(&router, &seller, Method::GET, "/api/bulk-lots", None).await;
    assert_eq!(history, json!([]));
    assert_eq!(app.audit_actions().await[0].0, "bulk_lot.undone");
    let (status, _) = call(
        &router,
        &seller,
        Method::GET,
        &format!("/api/bulk-lots/{id}/csv"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "its CSV went with it");
}

#[tokio::test]
async fn a_lot_awaiting_its_import_is_undone_or_marked_removed_directly() {
    let app = stocked().await;
    let (router, seller) = user(&app, "seller", &ALL).await;
    for _ in 0..2 {
        let made = draft(&router, &seller, 2).await;
        pick_all(&router, &seller, &made).await;
        finish(&router, &seller).await;
    }
    let (_, history) = call(&router, &seller, Method::GET, "/api/bulk-lots", None).await;
    let (newest, older) = (
        history[0]["id"].as_i64().unwrap(),
        history[1]["id"].as_i64().unwrap(),
    );
    let (status, _) = call(
        &router,
        &seller,
        Method::POST,
        &format!("/api/bulk-lots/{newest}/undo"),
        Some(json!({})),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "nothing taken out yet: no number needed"
    );

    let removed = format!("/api/bulk-lots/{older}/removed");
    let (status, _) = call(&router, &seller, Method::POST, &removed, None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = call(&router, &seller, Method::POST, &removed, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "nothing_pending");
    assert_eq!(backups(&app), 4, "two finishes, the undo and the removal");
    let actions: Vec<String> = app.audit_actions().await.into_iter().map(|a| a.0).collect();
    assert!(actions.contains(&"bulk_lot.marked_removed".to_string()));
}

#[tokio::test]
async fn reserved_copies_cannot_be_discarded() {
    let app = stocked().await;
    let (router, seller) = user(
        &app,
        "seller",
        &[ALL[0], ALL[1], ALL[2], "search.use", "inventory.discard"],
    )
    .await;
    let mut s = spec(2);
    s["max_copies_per_name"] = json!(2);
    let (_, made) = call(
        &router,
        &seller,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": s })),
    )
    .await;
    pick_all(&router, &seller, &made).await;
    let pile = piles(&made)[0].clone();
    assert_eq!(made["lines"][0]["copies"], 2);
    let (status, _) = finish(&router, &seller).await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = call(
        &router,
        &seller,
        Method::POST,
        "/api/inventory/discard",
        Some(json!({ "items": [{ "pile": pile, "quantity": 1 }] })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["error"]["message"],
        "Only 0 copies of \"Common 1\" are left"
    );
}

#[tokio::test]
async fn card_types_are_looked_up_on_scryfall_for_the_stock() {
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let scryfall = MockServer::start().await;
    let card = |cn: &str, type_line: &str| {
        json!({ "id": format!("tst-{cn}"), "name": "Card", "set": "tst", "set_name": "Test Set",
                "collector_number": cn, "rarity": "common", "type_line": type_line })
    };
    Mock::given(method("POST"))
        .and(path("/cards/collection"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [
                card("1", "Creature — Elf"), card("2", "Instant"), card("3", "Creature — Goblin"),
                card("4", "Land"), card("5", "Sorcery"), card("6", "Creature — Human"),
            ]
        })))
        .expect(1)
        .mount(&scryfall)
        .await;
    let app = stocked().await.with(|state, dir| {
        state.with_bulk(BulkService::new(&dir.join("cache")).with_scryfall(&scryfall.uri()))
    });
    let (router, cookie) = user(&app, "builder", &["bulk_lot.build"]).await;
    let mut creatures = spec(10);
    creatures["card_type"] = json!("creature");
    let body = json!({ "spec": creatures });
    let (_, before) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(body.clone()),
    )
    .await;
    assert_eq!(before["types_needed"], 6);
    assert_eq!(before["summary"]["copies"], 0);
    let (status, _) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/types/load",
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    for _ in 0..200 {
        let (_, status) = call(
            &router,
            &cookie,
            Method::GET,
            "/api/bulk-lots/types/status",
            None,
        )
        .await;
        if status["state"] == "finished" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let (_, after) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(body),
    )
    .await;
    assert_eq!(after["types_needed"], 0);
    assert_eq!(after["summary"]["copies"], 3, "the three creatures");
}

/// Without a backup nothing is recorded. The data folder is made read-only:
/// the database files stay writable, but no backup file can be created.
#[cfg(unix)]
#[tokio::test]
async fn without_a_backup_no_lot_is_recorded() {
    use std::os::unix::fs::PermissionsExt;
    let app = stocked().await;
    let (router, seller) = user(&app, "seller", &ALL).await;
    let made = draft(&router, &seller, 2).await;
    pick_all(&router, &seller, &made).await;
    let dir = app.dir.path().to_path_buf();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    // Running as root ignores the permissions: nothing to check then.
    let probe = std::fs::write(dir.join("probe"), "x").is_ok();
    let (status, body) = finish(&router, &seller).await;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    if probe {
        return;
    }
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(body["error"]["code"], "backup_failed");
    let (_, history) = call(&router, &seller, Method::GET, "/api/bulk-lots", None).await;
    assert_eq!(history, json!([]), "nothing recorded");
    let (_, still) = call(&router, &seller, Method::GET, "/api/bulk-lots/draft", None).await;
    assert!(still.is_object(), "the draft is kept to try again");
}

/// Parity (Phase 5): the Powertools CSV equals core's for the fixture's
/// cards in the lot.
#[tokio::test]
async fn the_powertools_csv_equals_cores_csv_for_the_fixture() {
    use check_stock_core::bulk_lot::powertools_csv;
    let app = TestApp::new();
    app.state
        .db
        .write(|conn| {
            let cards = crate::bins::tests::parity_cards();
            sync_inventory_on_conn(conn, &cards, DEFAULT_CATEGORY, "2025-01-01")?;
            Ok(keep_file(conn, &crate::bins::tests::parity_csv()))
        })
        .await
        .unwrap();
    let (router, cookie) = user(&app, "seller", &ALL).await;
    let mut lot = spec(10);
    lot["rarities"] = json!(["common", "uncommon"]);
    lot["foil"] = json!("any");
    lot["exclude_basic_lands"] = json!(false);
    lot["max_price"] = json!(5.0);
    lot["max_copies_per_name"] = json!(4);
    let (status, made) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": lot })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    pick_all(&router, &cookie, &made).await;
    let (status, done) = finish(&router, &cookie).await;
    assert_eq!(status, StatusCode::OK, "{done}");
    let id = done["id"].as_i64().unwrap();
    let (status, _, csv) = send(
        &router,
        request(
            Method::GET,
            &format!("/api/bulk-lots/{id}/csv"),
            None,
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let lines: Vec<(check_stock_core::models::Card, i64)> = made["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| {
            (
                crate::bins::tests::parity_card(l["pile"].as_str().unwrap()),
                l["copies"].as_i64().unwrap(),
            )
        })
        .collect();
    assert!(lines.len() >= 5, "{made}");
    assert_eq!(csv.as_str().unwrap(), powertools_csv(&lines));
}

#[tokio::test]
async fn unlisted_copies_fill_the_lot_and_only_stock_copies_are_picked() {
    let app = stocked().await;
    know_l13(&app).await;
    let (router, cookie) = user(&app, "seller", &ALL).await;
    let (_, options) = call(
        &router,
        &cookie,
        Method::GET,
        "/api/bulk-lots/options",
        None,
    )
    .await;
    assert_eq!(options["purchase_lots"], json!(["L3", "L13"]));
    assert_eq!(options["default_spec"]["unlisted"], json!([]));

    let spec = mixed_spec(5, &[("L13", 3)], &[]);
    let (status, preview) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(json!({ "spec": spec })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(
        (preview["size"].clone(), preview["unlisted"].clone()),
        (json!(2), json!(3))
    );
    assert_eq!(
        preview["summary"]["copies"], 2,
        "the stock fills only the rest"
    );
    assert_eq!(preview["default_name"], "5 Commons");

    let (status, made) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": spec })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(piles(&made).len(), 2);
    assert_eq!(made["spec"]["unlisted"][0]["lot"], "L13");
    pick_all(&router, &cookie, &made).await;
    let (status, done) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/finish",
        Some(json!({ "name": "5 Commons", "price": 5.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(
        (done["copies"].clone(), done["unlisted_copies"].clone()),
        (json!(2), json!(3))
    );
    assert_eq!(done["csv_available"], true);
    let id = done["id"].as_i64().unwrap();

    let (_, history) = call(&router, &cookie, Method::GET, "/api/bulk-lots", None).await;
    assert_eq!(history[0]["copies"], 2);
    assert_eq!(history[0]["unlisted_copies"], 3);
    assert_eq!(
        history[0]["pending_copies"], 2,
        "unlisted copies never wait for an import"
    );
    let (_, contents) = call(
        &router,
        &cookie,
        Method::GET,
        &format!("/api/bulk-lots/{id}/cards"),
        None,
    )
    .await;
    assert_eq!(contents["cards"].as_array().unwrap().len(), 2);
    assert_eq!(contents["unlisted"], json!([{ "lot": "L13", "copies": 3 }]));
    let (_, _, csv) = send(
        &router,
        request(
            Method::GET,
            &format!("/api/bulk-lots/{id}/csv"),
            None,
            Some(&cookie),
        ),
    )
    .await;
    assert_eq!(
        csv.as_str().unwrap().lines().count(),
        3,
        "header + 2 stock lines"
    );
    let actions = app.audit_actions().await;
    assert_eq!(actions[0].0, "bulk_lot.finished");
    assert_eq!(
        actions[0].2["unlisted"],
        json!([{ "lot": "L13", "copies": 3 }])
    );

    // The lot price is split over all 5 copies: 3 of them credit L13.
    let breakdown = app
        .state
        .db
        .read(|conn| {
            check_stock_core::inventory_db::get_db_stats_conn(conn, DEFAULT_CATEGORY, "2026-12-09")
        })
        .await
        .unwrap()
        .lot_breakdown;
    let l13 = breakdown.iter().find(|l| l.lot == "L13").unwrap();
    let l3 = breakdown.iter().find(|l| l.lot == "L3").unwrap();
    assert_eq!((l13.bulk_copies, l3.bulk_copies), (3, 2));
    assert!(
        (l13.bulk_revenue - 3.0).abs() < 1e-9,
        "{}",
        l13.bulk_revenue
    );
    assert!((l3.bulk_revenue - 2.0).abs() < 1e-9, "{}", l3.bulk_revenue);
}

#[tokio::test]
async fn a_lot_of_unlisted_copies_alone_needs_no_picking_and_no_csv() {
    let app = stocked().await;
    know_l13(&app).await;
    let (router, cookie) = user(&app, "seller", &ALL).await;
    let (status, made) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": mixed_spec(100, &[("L13", 100)], &[]) })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert!(piles(&made).is_empty());
    let (status, done) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/finish",
        Some(json!({ "name": "100 Tokens", "price": 4.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(
        (done["copies"].clone(), done["unlisted_copies"].clone()),
        (json!(0), json!(100))
    );
    assert_eq!(done["csv_available"], false);
    let id = done["id"].as_i64().unwrap();

    let (_, history) = call(&router, &cookie, Method::GET, "/api/bulk-lots", None).await;
    assert_eq!(history[0]["status"], "done");
    assert_eq!(history[0]["csv_available"], false);
    let (status, _) = call(
        &router,
        &cookie,
        Method::GET,
        &format!("/api/bulk-lots/{id}/csv"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Undo needs no typed number: no copy ever left the stock.
    let (status, body) = call(
        &router,
        &cookie,
        Method::POST,
        &format!("/api/bulk-lots/{id}/undo"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, history) = call(&router, &cookie, Method::GET, "/api/bulk-lots", None).await;
    assert_eq!(history, json!([]));
}

#[tokio::test]
async fn unlisted_copies_need_a_known_purchase_lot_and_fit_the_lot() {
    let app = stocked().await;
    know_l13(&app).await;
    let (router, cookie) = user(&app, "seller", &ALL).await;
    let refused = [
        (mixed_spec(5, &[("L99", 3)], &[]), "unknown_lot"),
        (mixed_spec(5, &[("13", 3)], &[]), "invalid_spec"),
        (mixed_spec(5, &[("L0", 3)], &[]), "invalid_spec"),
        (mixed_spec(5, &[("L13", 0)], &[]), "invalid_spec"),
        (mixed_spec(5, &[("L13", 6)], &[]), "invalid_spec"),
        (
            mixed_spec(5, &[("L13", 2), ("L13", 1)], &[]),
            "invalid_spec",
        ),
        (mixed_spec(5, &[], &["L3; DROP"]), "invalid_spec"),
        (
            {
                let mut s = mixed_spec(5, &[("L13", 4)], &[]);
                s["hits"] = json!(2);
                s
            },
            "invalid_spec",
        ),
    ];
    for (spec, code) in refused {
        for path in ["/api/bulk-lots/preview", "/api/bulk-lots/draft"] {
            let (status, body) = call(
                &router,
                &cookie,
                Method::POST,
                path,
                Some(json!({ "spec": spec })),
            )
            .await;
            assert_eq!(
                status,
                StatusCode::UNPROCESSABLE_ENTITY,
                "{path} {spec}: {body}"
            );
            assert_eq!(body["error"]["code"], code, "{path} {spec}");
        }
    }
    let many: Vec<(String, u32)> = (1..=21).map(|n| (format!("L{n}"), 1)).collect();
    let many: Vec<(&str, u32)> = many.iter().map(|(l, n)| (l.as_str(), *n)).collect();
    let (status, _) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(json!({ "spec": mixed_spec(50, &many, &[]) })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn the_lot_filter_takes_stock_from_the_chosen_purchase_lots_only() {
    let app = stocked().await;
    know_l13(&app).await;
    let (router, cookie) = user(&app, "seller", &ALL).await;
    let (_, from_l3) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(json!({ "spec": mixed_spec(4, &[], &["L3"]) })),
    )
    .await;
    assert_eq!(from_l3["summary"]["copies"], 4);
    let (_, from_l13) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(json!({ "spec": mixed_spec(4, &[], &["L13"]) })),
    )
    .await;
    assert_eq!(from_l13["summary"]["copies"], 0);
    assert_eq!(from_l13["funnel"]["bottleneck"], "From purchase lot L13");
    let (status, body) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": mixed_spec(4, &[], &["L13"]) })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "no_cards");
}

#[tokio::test]
async fn a_lot_with_unpicked_stock_lines_is_refused_even_with_unlisted_copies() {
    let app = stocked().await;
    know_l13(&app).await;
    let (router, cookie) = user(&app, "seller", &ALL).await;
    let (status, _) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": mixed_spec(4, &[("L13", 2)], &[]) })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = finish(&router, &cookie).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["code"], "nothing_picked");
}

/// A tokens-only lot from choosing to the CSV: no rarity, no Scryfall (the
/// app has none here), no emblems, together with unlisted cards.
#[tokio::test]
async fn a_lot_of_only_tokens_is_built_replaced_and_finished() {
    let app = TestApp::new();
    let mut csv = export();
    for (id, name) in [
        (11, "Goblin Token (Red 1/1)"),
        (12, "Food Token (V.1)"),
        (13, "Clue Token // Art Card"),
        (14, "The Monarch"),
        (15, "Bear Token (Green 2/2)"),
    ] {
        csv.push_str(&format!(
            "{id},1,{name},Test Tokens,TTST,T {id}/9,NM,English,,,Regular,0.10,,A-0-1-{id}-L3-R,,,,,Token,\n"
        ));
    }
    app.state
        .db
        .write(move |conn| {
            let cards = parse_csv(csv.as_bytes(), 100).unwrap();
            sync_inventory_on_conn(conn, &cards, DEFAULT_CATEGORY, "2025-01-01")?;
            Ok(keep_file(conn, &csv))
        })
        .await
        .unwrap();
    know_l13(&app).await;
    let (router, cookie) = user(&app, "seller", &ALL).await;

    let (_, options) = call(
        &router,
        &cookie,
        Method::GET,
        "/api/bulk-lots/options",
        None,
    )
    .await;
    let preset = options["presets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["label"] == "100 tokens")
        .expect("a preset for tokens");
    let mut spec = preset["spec"].clone();
    assert_eq!(spec["card_type"], "token");
    assert_eq!(spec["size"], 100);
    spec["size"] = json!(10);

    let (_, all) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(json!({ "spec": spec })),
    )
    .await;
    assert_eq!(all["summary"]["copies"], 4, "four real tokens: {all}");
    assert_eq!(all["types_needed"], 0);
    assert_eq!(all["default_name"], "4 Tokens");
    assert_eq!(all["funnel"]["bottleneck"], "Tokens");

    // 3 tokens from the stock and 2 that were never listed.
    spec["size"] = json!(5);
    spec["unlisted"] = json!([{ "lot": "L13", "copies": 2 }]);
    spec["rarities"] = json!([]);
    let (status, made) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": spec })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let names = |draft: &Value| -> Vec<String> {
        draft["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| l["name"].as_str().unwrap().to_string())
            .collect()
    };
    let before = names(&made);
    assert_eq!(before.len(), 3);
    let replaced = replace_pile(&router, &cookie, &made["lines"][0]["pile"]).await;
    assert_eq!(replaced["added"], 1);
    let after = names(&replaced["draft"]);
    assert_eq!(after.len(), 3);
    assert!(!after.contains(&before[0]));
    assert!(after.iter().all(|n| n.contains("Token")), "{after:?}");

    pick_all(&router, &cookie, &replaced["draft"]).await;
    let (status, done) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/finish",
        Some(json!({ "name": "5 Tokens", "price": 1.0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");
    assert_eq!(
        (done["copies"].clone(), done["unlisted_copies"].clone()),
        (json!(3), json!(2))
    );
    let id = done["id"].as_i64().unwrap();
    let (_, _, csv) = send(
        &router,
        request(
            Method::GET,
            &format!("/api/bulk-lots/{id}/csv"),
            None,
            Some(&cookie),
        ),
    )
    .await;
    let csv = csv.as_str().unwrap();
    assert_eq!(csv.lines().count(), 4, "header + 3 tokens: {csv}");
    assert!(csv.lines().skip(1).all(|l| l.contains("Token")), "{csv}");
}

async fn preview(router: &Router, cookie: &str, spec: &Value) -> Value {
    let (status, body) = call(
        router,
        cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(json!({ "spec": spec })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

/// The stock of [`stocked`] with changed rows (each `(from, to)` once).
async fn stocked_with(changes: &[(&str, &str)]) -> TestApp {
    let mut csv = export();
    for (from, to) in changes {
        assert_eq!(csv.matches(from).count(), 1, "{from}");
        csv = csv.replace(from, to);
    }
    let app = TestApp::new();
    app.state
        .db
        .write(move |conn| {
            let cards = parse_csv(csv.as_bytes(), 100).unwrap();
            sync_inventory_on_conn(conn, &cards, DEFAULT_CATEGORY, "2025-01-01")?;
            Ok(keep_file(conn, &csv))
        })
        .await
        .unwrap();
    app
}

fn line_names(view: &Value) -> Vec<String> {
    let mut names: Vec<String> = view["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn hits_are_the_cheapest_and_stay_below_their_maximum() {
    // Common 1 lies next to the others but is the dearest hit.
    let app = stocked_with(&[
        ("Regular,0.10,,A-0-0-1-", "Regular,7.00,,A-0-0-1-"),
        ("Regular,0.10,,A-0-0-6-", "Regular,0.60,,A-0-0-6-"),
    ])
    .await;
    let (router, cookie) = user(&app, "builder", &["bulk_lot.build"]).await;
    let mut hits = spec(3);
    hits["hits"] = json!(1);
    let one = preview(&router, &cookie, &hits).await;
    let hit_names = |view: &Value| -> Vec<Value> {
        view["lines"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["hit"] == true)
            .map(|l| l["name"].clone())
            .collect()
    };
    assert_eq!(hit_names(&one), ["Common 6"]);
    assert_eq!(one["funnel"]["hit_pool"], 4, "two copies of each");

    hits["hits"] = json!(2);
    assert_eq!(hit_names(&preview(&router, &cookie, &hits).await).len(), 2);
    hits["hit_max_price"] = json!(1.0);
    let limited = preview(&router, &cookie, &hits).await;
    assert_eq!(hit_names(&limited), ["Common 6"]);
    assert_eq!(limited["funnel"]["hit_pool"], 2);

    hits["hit_max_price"] = json!(0.4);
    let (status, body) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(json!({ "spec": hits })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"]["message"],
        "The maximum hit price must not be below the minimum"
    );
}

#[tokio::test]
async fn suggested_names_count_the_cards_the_lot_holds() {
    let app = stocked().await;
    know_l13(&app).await;
    let (router, cookie) = user(&app, "seller", &ALL).await;
    let spec = mixed_spec(60, &[("L13", 20)], &[]);
    let short = preview(&router, &cookie, &spec).await;
    assert_eq!(short["default_name"], "26 Commons", "6 found, 20 unlisted");
    let (_, made) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": spec })),
    )
    .await;
    assert_eq!(made["cards_label"], "Commons");
}

#[tokio::test]
async fn stock_without_a_purchase_lot_is_offered_and_filtered() {
    let app = stocked().await;
    let (router, cookie) = user(&app, "builder", &["bulk_lot.build"]).await;
    let path = "/api/bulk-lots/options";
    let (_, options) = call(&router, &cookie, Method::GET, path, None).await;
    assert_eq!(options["stock_without_lot"], 0);

    let app = stocked_with(&[
        ("A-0-0-1-L3-R", "A-0-0-1-L0-R"),
        ("A-0-0-2-L3-R", "A-0-0-2"),
    ])
    .await;
    let (router, cookie) = user(&app, "builder", &["bulk_lot.build"]).await;
    let (_, options) = call(&router, &cookie, Method::GET, path, None).await;
    assert_eq!(options["stock_without_lot"], 4);
    assert_eq!(
        options["purchase_lots"],
        json!(["L3"]),
        "not for unlisted cards"
    );
    let lot = preview(&router, &cookie, &mixed_spec(4, &[], &["L0"])).await;
    assert_eq!(line_names(&lot), ["Common 1", "Common 2"]);

    let (status, body) = call(
        &router,
        &cookie,
        Method::POST,
        "/api/bulk-lots/preview",
        Some(json!({ "spec": mixed_spec(4, &[("L0", 1)], &[]) })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        body["error"]["message"],
        "Unlisted cards need a purchase lot like L13"
    );
}

/// A draft from before the price limits, as it lies in the database.
#[tokio::test]
async fn a_saved_draft_without_the_new_rules_still_opens() {
    let app = stocked().await;
    let (router, cookie) = user(&app, "seller", &ALL).await;
    draft(&router, &cookie, 4).await;
    let old = spec(4).to_string();
    assert!(!old.contains("hit_max_price") && !old.contains("max_market_price"));
    app.state
        .db
        .write(move |conn| conn.execute("UPDATE srv_bulk_lot_drafts SET spec = ?1", [old]))
        .await
        .unwrap();
    let (status, view) = call(&router, &cookie, Method::GET, "/api/bulk-lots/draft", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(view["lines"].as_array().unwrap().len(), 4);
    assert_eq!(view["spec"]["hit_max_price"], Value::Null);
    assert_eq!(view["spec"]["max_market_price"], Value::Null);
    replace_pile(&router, &cookie, &view["lines"][0]["pile"]).await;
}

// ── The check of the Cardmarket price ───────────────────────────────────────

fn with_tracker(app: TestApp, url: &str) -> TestApp {
    use crate::market::MarketService;
    use check_stock_core::api::inventory_sync::InventorySyncClient;
    app.with(|state, _| {
        state.with_market(
            MarketService::new(Some(InventorySyncClient::new(url)))
                .with_cooldown(std::time::Duration::ZERO),
        )
    })
}

/// Loads the market data through the page's routes; the job's end state.
async fn load_market(router: &Router, cookie: &str) -> Value {
    let (status, body) = call(
        router,
        cookie,
        Method::POST,
        "/api/bulk-lots/market/load",
        Some(json!({ "refresh": false })),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    for _ in 0..500 {
        let path = "/api/bulk-lots/market/status";
        let (_, status) = call(router, cookie, Method::GET, path, None).await;
        if status["job"]["state"] != "running" {
            return status;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("the load did not end");
}

fn checked_spec(size: u32) -> Value {
    let mut spec = spec(size);
    spec["max_market_price"] = json!(1.0);
    spec
}

async fn try_draft(router: &Router, cookie: &str, spec: &Value) -> (StatusCode, Value) {
    call(
        router,
        cookie,
        Method::POST,
        "/api/bulk-lots/draft",
        Some(json!({ "spec": spec })),
    )
    .await
}

#[tokio::test]
async fn cards_worth_more_on_cardmarket_stay_out_of_the_lot_and_its_replacements() {
    // Common 2 costs 5 € there, common 4 has no price.
    let prices = [(1, 0.1), (2, 5.0), (3, 0.2), (5, 1.0), (6, 0.1), (7, 0.1)];
    let tracker = crate::market::tests::fake_tracker_with(&prices).await;
    let app = with_tracker(stocked().await, &tracker.uri());
    let (router, cookie) = user(&app, "builder", &["bulk_lot.build"]).await;
    let status = load_market(&router, &cookie).await;
    assert_eq!(status["job"]["state"], "finished", "{status}");

    let off = preview(&router, &cookie, &spec(6)).await;
    assert_eq!(off["summary"]["copies"], 6);
    assert_eq!(
        (&off["market"], &off["market_unknown"]),
        (&json!("off"), &json!(0))
    );

    let on = preview(&router, &cookie, &checked_spec(6)).await;
    let names = ["Common 1", "Common 3", "Common 4", "Common 5", "Common 6"];
    assert_eq!(line_names(&on), names);
    assert_eq!(on["market"], "done");
    assert_eq!(on["market_unknown"], 1, "common 4");
    assert_eq!(on["funnel"]["market_unknown"], 2, "both of its copies");
    assert_eq!(on["funnel"]["bottleneck"], "No repeated card names");
    let step = on["funnel"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["label"] == "Cardmarket price ≤ €1.00")
        .expect("a step of its own");
    assert_eq!(step["copies"], 10);

    // Three cards of the lot are swapped; common 2 never comes in.
    let (status, mut made) = try_draft(&router, &cookie, &checked_spec(2)).await;
    assert_eq!(status, StatusCode::OK, "{made}");
    for _ in 0..3 {
        let result = replace_pile(&router, &cookie, &made["lines"][0]["pile"]).await;
        assert_eq!(result["added"], 1);
        made = result["draft"].clone();
        assert!(!line_names(&made).contains(&"Common 2".to_string()));
    }
    let last = replace_pile(&router, &cookie, &made["lines"][0]["pile"]).await;
    assert_eq!(last["added"], 0, "only common 2 is left");
}

/// Without prices the page keeps working and says so, but nothing is chosen
/// as if the check had run.
#[tokio::test]
async fn without_todays_prices_no_lot_is_started_and_no_card_replaced() {
    let failing = wiremock::MockServer::start().await;
    for app in [
        stocked().await,
        with_tracker(stocked().await, &failing.uri()),
    ] {
        let (router, cookie) = user(&app, "builder", &["bulk_lot.build"]).await;
        if app.state.market.is_configured() {
            let status = load_market(&router, &cookie).await;
            assert_eq!(status["job"]["state"], "failed", "{status}");
        }
        let view = preview(&router, &cookie, &checked_spec(4)).await;
        assert_eq!(view["market"], "missing");
        assert_eq!(view["summary"]["copies"], 4, "a preview without the check");
        assert_eq!(view["funnel"]["market_unknown"], 0);
        assert!(!view["funnel"].to_string().contains("Cardmarket price"));

        let (status, body) = try_draft(&router, &cookie, &checked_spec(4)).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "market_missing");
        let path = "/api/bulk-lots/draft";
        let (_, none) = call(&router, &cookie, Method::GET, path, None).await;
        assert_eq!(none, Value::Null, "nothing saved");

        // Off: as always. A lot started with the check (the prices are gone
        // after a restart) keeps its cards.
        let made = draft(&router, &cookie, 4).await;
        let with_check = checked_spec(4).to_string();
        app.state
            .db
            .write(move |conn| {
                conn.execute("UPDATE srv_bulk_lot_drafts SET spec = ?1", [with_check])
            })
            .await
            .unwrap();
        let (status, body) = call(
            &router,
            &cookie,
            Method::POST,
            "/api/bulk-lots/draft/replace",
            Some(json!({ "pile": made["lines"][0]["pile"] })),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "market_missing");
        let (_, kept) = call(&router, &cookie, Method::GET, path, None).await;
        assert_eq!(kept["lines"], made["lines"]);
    }
}

#[tokio::test]
async fn unlisted_cards_alone_need_no_prices() {
    let app = stocked().await;
    know_l13(&app).await;
    let (router, cookie) = user(&app, "builder", &["bulk_lot.build"]).await;
    let mut spec = mixed_spec(5, &[("L13", 5)], &[]);
    spec["max_market_price"] = json!(1.0);
    let (status, body) = try_draft(&router, &cookie, &spec).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

// ── Pictures ────────────────────────────────────────────────────────────────

#[tokio::test]
async fn a_token_gets_its_picture_by_the_product_id_of_its_pile() {
    use crate::cards::tests::JPEG;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};
    let scryfall = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/cards/cardmarket/1"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "x", "name": "Clue", "set": "ttst", "set_name": "Test Tokens",
            "collector_number": "9", "rarity": "common",
            "image_uris": { "normal": format!("{}/img/clue.jpg", scryfall.uri()) },
        })))
        .expect(1)
        .mount(&scryfall)
        .await;
    Mock::given(method("GET"))
        .and(path("/img/clue.jpg"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(JPEG))
        .expect(1)
        .mount(&scryfall)
        .await;
    // "T 1/9" cannot be asked for as a printing.
    let app = stocked_with(&[("TST,1,NM", "TST,T 1/9,NM")])
        .await
        .with(|state, dir| {
            state.with_cards(crate::cards::CardLookup::with_endpoints(
                &dir.join("cache"),
                &scryfall.uri(),
                |url| url.starts_with("http://127.0.0.1:"),
                std::time::Duration::ZERO,
            ))
        });
    let (router, cookie) = user(&app, "builder", &["bulk_lot.build"]).await;
    let lot = preview(&router, &cookie, &spec(1)).await;
    let line = &lot["lines"][0];
    assert_eq!(line["collector_number"], "T 1/9");
    let image = line["image"].as_str().expect("a picture to ask for");
    assert_eq!(
        image,
        format!("/api/bulk-lots/image/{}", line["pile"].as_str().unwrap())
    );
    for _ in 0..2 {
        let (status, headers, _) =
            send(&router, request(Method::GET, image, None, Some(&cookie))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers[header::CONTENT_TYPE], "image/jpeg");
    }

    // Only piles of the stock: no product id, no set and number.
    for path in [
        "/api/bulk-lots/image/ffffffffffffffff",
        "/api/bulk-lots/image/1",
        "/api/bulk-lots/image/cardmarket/1",
    ] {
        let (status, _) = call(&router, &cookie, Method::GET, path, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}
