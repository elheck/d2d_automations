use super::*;

fn view() -> SpecView {
    SpecView::from(&LotSpec::default())
}

#[test]
fn the_default_spec_round_trips() {
    let spec = view().to_spec().unwrap();
    assert_eq!(spec, LotSpec::default());
}

/// A change to the rules and the message it must give.
type Case = (fn(&mut SpecView), &'static str);

#[test]
fn every_rule_is_checked() {
    let cases: Vec<Case> = vec![
        (|v| v.size = 0, "The lot size must be 1 to 1,000 copies"),
        (|v| v.size = 1001, "The lot size must be 1 to 1,000 copies"),
        (|v| v.rarities.clear(), "Choose at least one rarity"),
        (
            |v| v.excluded_conditions = vec!["MINT".into()],
            "Unknown condition",
        ),
        (
            |v| v.excluded_languages = vec![String::new()],
            "Too many or too long languages",
        ),
        (
            |v| v.excluded_languages = vec!["x".repeat(41)],
            "Too many or too long languages",
        ),
        (
            |v| v.excluded_languages = vec!["German".into(); 21],
            "Too many or too long languages",
        ),
        (
            |v| v.max_price = -0.01,
            "The price per card must be 0 to 10,000 €",
        ),
        (
            |v| v.max_price = f64::NAN,
            "The price per card must be 0 to 10,000 €",
        ),
        (
            |v| v.min_age_days = 3651,
            "The time in stock must be 0 to 3,650 days",
        ),
        (
            |v| v.max_copies_per_name = 0,
            "Copies per card name must be 1 to 1,000",
        ),
        (
            |v| v.hits = v.size + 1,
            "More guaranteed hits than cards from the stock",
        ),
        (
            |v| {
                v.unlisted = vec![unlisted("L13", v.size - 1)];
                v.hits = 2;
            },
            "More guaranteed hits than cards from the stock",
        ),
        (
            |v| v.unlisted = vec![unlisted("L13", v.size + 1)],
            "More unlisted cards than cards in the lot",
        ),
        (
            |v| v.unlisted = vec![unlisted("L13", u32::MAX), unlisted("L14", u32::MAX)],
            "More unlisted cards than cards in the lot",
        ),
        (
            |v| v.unlisted = vec![unlisted("L13", 0)],
            "Every purchase lot of unlisted cards needs at least one card",
        ),
        (
            |v| v.unlisted = vec![unlisted("13", 1)],
            "Unlisted cards need a purchase lot like L13",
        ),
        (
            |v| v.unlisted = vec![unlisted("L0", 1)],
            "Unlisted cards need a purchase lot like L13",
        ),
        (
            |v| v.unlisted = vec![unlisted("L13", 1), unlisted("L13", 1)],
            "A purchase lot is named twice among the unlisted cards",
        ),
        (
            |v| v.unlisted = (1..=21).map(|n| unlisted(&format!("L{n}"), 1)).collect(),
            "At most 20 purchase lots of unlisted cards",
        ),
        (
            |v| v.purchase_lots = vec!["L1x".into()],
            "Too many or invalid purchase lots in the filter",
        ),
        (
            |v| v.purchase_lots = (1..=51).map(|n| format!("L{n}")).collect(),
            "Too many or invalid purchase lots in the filter",
        ),
        (
            |v| v.hit_min_price = f64::INFINITY,
            "The hit price must be 0 to 100,000 €",
        ),
        (
            |v| v.hit_max_price = Some(v.hit_min_price - 0.01),
            "The maximum hit price must not be below the minimum",
        ),
        (
            |v| v.hit_max_price = Some(100_000.01),
            "The maximum hit price must be 0 to 100,000 €",
        ),
        (
            |v| v.hit_max_price = Some(f64::NAN),
            "The maximum hit price must be 0 to 100,000 €",
        ),
        (
            |v| v.max_market_price = Some(-1.0),
            "The maximum Cardmarket price must be 0 to 10,000 €",
        ),
        (
            |v| v.max_market_price = Some(f64::INFINITY),
            "The maximum Cardmarket price must be 0 to 10,000 €",
        ),
    ];
    for (change, message) in cases {
        let mut v = view();
        change(&mut v);
        assert_eq!(v.to_spec().unwrap_err(), message);
    }
    let mut ok = view();
    ok.excluded_conditions = vec!["PL".into(), "PO".into()];
    ok.excluded_languages = vec!["Japanese".into()];
    ok.order = OrderKey::Random;
    ok.card_type = CardTypeKey::NonBasicLand;
    ok.foil = FoilKey::Any;
    ok.seed = 7;
    ok.unlisted = vec![unlisted("L13", 50), unlisted("L9", 20)];
    ok.purchase_lots = vec!["L0".into(), "L13".into()];
    ok.hit_max_price = Some(ok.hit_min_price);
    ok.max_market_price = Some(1.0);
    let spec = ok.to_spec().unwrap();
    assert_eq!((spec.unlisted_copies(), spec.stock_size()), (70, 30));
    assert_eq!(SpecView::from(&spec), ok);
}

#[test]
fn tokens_need_no_rarity() {
    let mut tokens = view();
    tokens.card_type = CardTypeKey::Token;
    tokens.rarities.clear();
    let spec = tokens.to_spec().unwrap();
    assert_eq!(spec.card_type, CardType::Token);
    assert_eq!(SpecView::from(&spec), tokens);
    assert_eq!(serde_json::to_value(&tokens).unwrap()["card_type"], "token");
}

fn unlisted(lot: &str, copies: u32) -> UnlistedLine {
    UnlistedLine {
        lot: lot.to_string(),
        copies,
    }
}

#[test]
fn drafts_saved_before_unlisted_cards_still_load() {
    let mut old = serde_json::to_value(view()).unwrap();
    let map = old.as_object_mut().unwrap();
    map.remove("unlisted");
    map.remove("purchase_lots");
    let back: SpecView = serde_json::from_value(old).unwrap();
    assert_eq!(back, view());
}

#[test]
fn drafts_saved_before_the_new_price_limits_still_load() {
    let mut old = serde_json::to_value(view()).unwrap();
    let map = old.as_object_mut().unwrap();
    assert!(map.remove("hit_max_price").is_some());
    assert!(map.remove("max_market_price").is_some());
    let back: SpecView = serde_json::from_value(old).unwrap();
    assert_eq!((back.hit_max_price, back.max_market_price), (None, None));
    assert_eq!(back, view());
}

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 11, 16).unwrap()
}

/// Market data of `day()`, asked for the products `asked`; rows are
/// `(product, trend, foil trend)`.
fn market(asked: &[u64], rows: &[(u64, Option<f64>, Option<f64>)]) -> MarketData {
    let cards = asked
        .iter()
        .map(|id| check_stock_core::inventory_db::InStockCard {
            cardmarket_id: id.to_string(),
            name: String::new(),
            set_code: String::new(),
            cn: String::new(),
            condition: String::new(),
            language: String::new(),
            is_foil: false,
            rarity: String::new(),
            quantity: 1,
            price: 0.1,
            location: String::new(),
            effective_date: String::new(),
        })
        .collect();
    let latest = rows
        .iter()
        .map(|&(id, trend, trend_foil)| {
            let row = serde_json::json!({
                "id_product": id, "price_date": "2026-11-15", "trend": trend,
                "trend_foil": trend_foil,
            });
            (id, serde_json::from_value(row).unwrap())
        })
        .collect();
    MarketData {
        cards,
        latest,
        snapshots: Default::default(),
        today: day(),
        loaded_at: Utc::now(),
        version: 1,
        products: asked.len(),
    }
}

/// A regular card (1), a foil (2) and a foil the tracker has only a regular
/// price for (3), a card without a row (4) and one without a product id.
fn priced_stock() -> (Source, Vec<Candidate>) {
    let card = |id: &str, foil: &str| check_stock_core::models::Card {
        cardmarket_id: id.to_string(),
        quantity: "1".to_string(),
        price: "0.10".to_string(),
        finish_type: foil.to_string(),
        location: Some("A-0-0-1-L1-R".to_string()),
        ..check_stock_core::models::Card::test_default()
    };
    let cards = vec![
        card("1", "Regular"),
        card("2", "Foil"),
        card("3", "Foil"),
        card("4", "Regular"),
        card("", "Regular"),
    ];
    let candidates = build_candidates(&cards, CATEGORY, &HashMap::new(), &[], day());
    (Source::new(1, 0, "x.csv", "", cards), candidates)
}

#[test]
fn foils_get_only_the_foil_price() {
    let (source, mut candidates) = priced_stock();
    let data = market(
        &[1, 2, 3, 4],
        &[
            (1, Some(0.3), Some(9.0)),
            (2, Some(0.3), Some(9.0)),
            (3, Some(0.3), None),
        ],
    );
    assert!(apply_market(&mut candidates, &source, Some(&data), day()));
    let prices: Vec<Option<f64>> = candidates.iter().map(|c| c.market_price).collect();
    assert_eq!(prices, [Some(0.3), Some(9.0), None, None, None]);
}

#[test]
fn a_price_of_zero_is_no_price() {
    let (source, mut candidates) = priced_stock();
    let data = market(&[1, 2, 3, 4], &[(1, Some(0.0), None)]);
    assert!(apply_market(&mut candidates, &source, Some(&data), day()));
    assert_eq!(candidates[0].market_price, None);
}

/// Old prices, or prices nobody asked for since an import brought new cards,
/// must not pass for a check.
#[test]
fn only_todays_prices_for_the_whole_stock_count() {
    let (source, mut candidates) = priced_stock();
    let rows = [(1, Some(0.3), None)];
    let whole = market(&[1, 2, 3, 4], &rows);
    let part = market(&[1, 2, 3], &rows);
    let tomorrow = day().succ_opt().unwrap();
    assert!(!apply_market(&mut candidates, &source, None, day()));
    assert!(!apply_market(
        &mut candidates,
        &source,
        Some(&whole),
        tomorrow
    ));
    assert!(!apply_market(&mut candidates, &source, Some(&part), day()));
    assert!(candidates.iter().all(|c| c.market_price.is_none()));
}

fn pick(pile: &str, copies: i64, hit: bool, picked: bool) -> DraftPick {
    DraftPick {
        pile: pile.to_string(),
        copies,
        hit,
        picked,
    }
}

#[test]
fn a_draft_has_one_line_per_pile() {
    let merged = merge_piles(vec![
        pick("a", 1, false, true),
        pick("b", 1, false, true),
        pick("a", 2, true, false),
        pick("b", 1, false, true),
        pick("c", 1, false, false),
    ]);
    assert_eq!(
        merged,
        [
            // Not all of its copies are picked: it asks again.
            pick("a", 3, true, false),
            pick("b", 2, false, true),
            pick("c", 1, false, false),
        ]
    );
}
