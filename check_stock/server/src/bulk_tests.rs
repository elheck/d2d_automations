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
    ok.purchase_lots = vec!["L13".into()];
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
