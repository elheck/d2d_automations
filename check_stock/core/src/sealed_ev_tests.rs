//! Tests of the sealed EV logic on a small hand-computable set.
//!
//! The pack `TST play`: 3 in 4 packs take 2 commons + 1 rare, 1 in 4 take
//! 2 commons + 1 foil rare. Commons c1 €0.10 / c2 €0.30 (below the €0.50
//! cutoff), rare sheet r1 €3 (weight 2) / m1 €12 (weight 1) = €6 per pick,
//! foil sheet r1 foil €8. Pack EV = 0.75 × 6 + 0.25 × 8 = €6.50.

use super::*;
use crate::api::inventory_sync::LatestPrice;
use crate::api::mtgjson::{BoosterVariant, CatalogSet, DeckBoard, DeckCard, SealedContents};
use crate::precon_ev::SalesStats;

const BOX: u64 = 900;
const PACK: u64 = 901;
const BUNDLE: u64 = 902;
const KIT: u64 = 903;

fn params(cutoff: f64) -> EvParams {
    EvParams {
        field: PriceField::Trend,
        sealed_field: PriceField::Trend,
        cutoff,
        foil_needs_sales: true,
    }
}

fn price(id: u64, trend: Option<f64>, trend_foil: Option<f64>) -> LatestPrice {
    LatestPrice {
        id_product: id,
        price_date: "2026-12-08".into(),
        avg: None,
        low: trend.map(|t| t * 0.9),
        trend,
        avg1: None,
        avg7: None,
        avg30: None,
        avg_foil: None,
        low_foil: None,
        trend_foil,
        avg1_foil: None,
        avg7_foil: None,
        avg30_foil: None,
    }
}

fn pack_ref(code: &str) -> PackRef {
    PackRef {
        set_code: "TST".into(),
        code: code.into(),
    }
}

fn sheet(foil: bool, cards: &[(&str, f64)]) -> BoosterSheet {
    BoosterSheet {
        foil,
        cards: cards.iter().map(|(u, w)| (u.to_string(), *w)).collect(),
    }
}

fn variant(weight: f64, contents: &[(&str, u32)]) -> BoosterVariant {
    BoosterVariant {
        weight,
        contents: contents.iter().map(|(s, n)| (s.to_string(), *n)).collect(),
    }
}

fn play_config() -> BoosterConfig {
    BoosterConfig {
        name: Some("Test Play Booster".into()),
        variants: vec![
            variant(3.0, &[("common", 2), ("rare", 1)]),
            variant(1.0, &[("common", 2), ("foilRare", 1)]),
        ],
        sheets: [
            (
                "common".to_string(),
                sheet(false, &[("c1", 1.0), ("c2", 1.0)]),
            ),
            (
                "rare".to_string(),
                sheet(false, &[("m1", 1.0), ("r1", 2.0)]),
            ),
            ("foilRare".to_string(), sheet(true, &[("r1", 1.0)])),
        ]
        .into_iter()
        .collect(),
        source_set_codes: vec!["TST".into()],
    }
}

fn card(name: &str, number: &str, mcm: u64) -> CardRef {
    CardRef {
        set_code: "TST".into(),
        name: name.into(),
        number: number.into(),
        rarity: None,
        mcm_id: Some(mcm),
    }
}

fn product(
    uuid: &str,
    category: &str,
    mcm: Option<u64>,
    contents: SealedContents,
) -> CatalogProduct {
    CatalogProduct {
        uuid: uuid.into(),
        name: format!("Test {uuid}"),
        set_code: "TST".into(),
        category: Some(category.into()),
        subtype: Some("play".into()),
        mcm_id: mcm,
        release_date: None,
        contents,
    }
}

fn land_pack_key() -> DeckKey {
    DeckKey {
        set_code: "TST".into(),
        name: "Test Bundle Land Pack".into(),
    }
}

fn promo() -> FixedCard {
    FixedCard {
        set_code: "TST".into(),
        uuid: "p1".into(),
        name: "Promo".into(),
        number: "300".into(),
        foil: true,
    }
}

fn catalog() -> SealedCatalog {
    let packs = |code: &str| SealedContents {
        packs: vec![pack_ref(code)],
        ..SealedContents::default()
    };
    let nested = |uuid: &str, n: u32| SealedContents {
        sealed: vec![(uuid.to_string(), n)],
        ..SealedContents::default()
    };
    let bundle = SealedContents {
        sealed: vec![("pack".into(), 9)],
        cards: vec![promo()],
        decks: vec![land_pack_key()],
        other: vec!["Spindown".into()],
        ..SealedContents::default()
    };
    let kit = SealedContents {
        packs: vec![pack_ref("prerelease")],
        sealed: vec![("pack".into(), 6)],
        ..SealedContents::default()
    };
    SealedCatalog {
        mtgjson_version: Some("v".into()),
        sets: vec![
            CatalogSet {
                code: "TST".into(),
                name: "Test Set".into(),
                release_date: Some("2025-04-11".into()),
                online_only: false,
            },
            CatalogSet {
                code: "OLD".into(),
                name: "Old Set".into(),
                release_date: Some("2020-01-01".into()),
                online_only: false,
            },
        ],
        products: vec![
            product("box", "booster_box", Some(BOX), nested("pack", 30)),
            product("pack", "booster_pack", Some(PACK), packs("play")),
            product("bundle", "bundle", Some(BUNDLE), bundle),
            CatalogProduct {
                subtype: Some("prerelease_kit".into()),
                ..product("kit", "limited_aid_tool", Some(KIT), kit)
            },
            CatalogProduct {
                set_code: "OLD".into(),
                ..product("old", "booster_box", Some(904), nested("pack", 36))
            },
            product("case", "booster_case", Some(905), nested("box", 6)),
        ],
    }
}

fn land_pack() -> PreconDeck {
    let line = |name: &str, count: u32, mcm: u64| DeckCard {
        name: name.into(),
        set_code: "TST".into(),
        number: "1".into(),
        count,
        is_foil: false,
        mcm_id: Some(mcm),
        board: DeckBoard::Main,
    };
    PreconDeck {
        code: "TST".into(),
        name: "Test Bundle Land Pack".into(),
        release_date: None,
        cards: vec![line("Plains", 20, 106), line("Special Land", 1, 107)],
    }
}

fn data() -> SealedData {
    let products = scope_products(&catalog(), "2023-12-08");
    let mut data = SealedData {
        products,
        since: "2023-12-08".into(),
        ..SealedData::default()
    };
    data.configs.insert(pack_ref("play"), play_config());
    for (uuid, c) in [
        ("c1", card("Common One", "1", 101)),
        ("c2", card("Common Two", "2", 102)),
        ("r1", card("Rare", "3", 103)),
        ("m1", card("Mythic", "4", 104)),
        ("p1", card("Promo", "300", 105)),
    ] {
        data.cards.insert(uuid.into(), c);
    }
    data.deck_files.insert(
        normalized_deck_key(&land_pack_key()),
        "TestBundleLandPack_TST".into(),
    );
    data.decks
        .insert("TestBundleLandPack_TST".into(), land_pack());
    for p in [
        price(BOX, Some(180.0), None),
        price(PACK, Some(7.0), None),
        price(BUNDLE, Some(50.0), None),
        price(KIT, Some(40.0), None),
        price(101, Some(0.10), None),
        price(102, Some(0.30), None),
        price(103, Some(3.0), Some(8.0)),
        price(104, Some(12.0), None),
        price(105, Some(1.0), Some(4.0)),
        price(106, Some(0.05), None),
        price(107, Some(2.0), None),
    ] {
        data.prices.insert(p.id_product, p);
    }
    data
}

fn row(rows: &[SealedRow], id: u64) -> &SealedRow {
    rows.iter().find(|r| r.id_product == id).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn contents_of(data: &SealedData, id: u64) -> ProductContents {
    match &data.product(id).unwrap().contents {
        Unpacked::Ready(c) => c.clone(),
        other => panic!("not ready: {other:?}"),
    }
}

// ── Scope and contents ───────────────────────────────────────────────────────

#[test]
fn the_window_is_three_years() {
    let day = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
    assert_eq!(since_date(day(2026, 12, 8)), day(2023, 12, 8));
    assert_eq!(since_date(day(2028, 2, 29)), day(2025, 2, 28));
}

#[test]
fn only_ranked_kinds_of_recent_sets_are_in_scope() {
    let data = data();
    let ids: Vec<u64> = data.products.iter().map(|p| p.id_product).collect();
    // Old set and the case (not a ranked kind) are left out.
    assert_eq!(ids, [BOX, BUNDLE, KIT, PACK], "same date: by name");
    let kit = data.product(KIT).unwrap();
    assert_eq!(kit.kind, SealedKind::PrereleaseKit);
    assert_eq!(kit.set_name, "Test Set");
    assert_eq!(kit.release_date.as_deref(), Some("2025-04-11"));
}

#[test]
fn nested_products_are_unpacked_and_multiplied() {
    let data = data();
    let bx = contents_of(&data, BOX);
    assert_eq!(bx.packs, [(pack_ref("play"), 30)]);
    assert_eq!(bx.pack_count(), 30);
    let bundle = contents_of(&data, BUNDLE);
    assert_eq!(bundle.packs, [(pack_ref("play"), 9)]);
    assert_eq!(bundle.cards, [(promo(), 1)]);
    assert_eq!(bundle.decks, [(land_pack_key(), 1)]);
    assert_eq!(bundle.others, [("Spindown".to_string(), 1)]);
    let kit = contents_of(&data, KIT);
    assert_eq!(
        kit.packs,
        [(pack_ref("play"), 6), (pack_ref("prerelease"), 1)]
    );
}

#[test]
fn cycles_missing_children_variable_and_huge_products() {
    let nested = |uuid: &str, n: u32| SealedContents {
        sealed: vec![(uuid.to_string(), n)],
        ..SealedContents::default()
    };
    let a = product("a", "booster_box", Some(1), nested("b", 2));
    let b = CatalogProduct {
        contents: SealedContents {
            packs: vec![pack_ref("play")],
            sealed: vec![("a".into(), 1), ("ghost".into(), 3)],
            ..SealedContents::default()
        },
        ..product("b", "booster_pack", None, SealedContents::default())
    };
    let by_uuid: HashMap<&str, &CatalogProduct> = [("a", &a), ("b", &b)].into_iter().collect();
    match unpack(&a, &by_uuid) {
        Unpacked::Ready(c) => {
            assert_eq!(c.packs, [(pack_ref("play"), 2)]);
            // 2 × (the cycle back to `a` + 3 ghosts).
            assert_eq!(c.unknown, 8);
        }
        other => panic!("{other:?}"),
    }

    let varied = product(
        "v",
        "booster_pack",
        Some(2),
        SealedContents {
            variable: true,
            packs: vec![pack_ref("play")],
            ..SealedContents::default()
        },
    );
    assert_eq!(unpack(&varied, &HashMap::new()), Unpacked::Variable);
    let empty = product("e", "booster_pack", Some(3), SealedContents::default());
    assert_eq!(unpack(&empty, &HashMap::new()), Unpacked::Empty);

    let pack = product(
        "p",
        "booster_pack",
        None,
        SealedContents {
            packs: vec![pack_ref("play")],
            ..SealedContents::default()
        },
    );
    let big_box = product("bb", "booster_box", None, nested("p", 200));
    let case = product("c", "booster_box", Some(4), nested("bb", 6));
    let by_uuid: HashMap<&str, &CatalogProduct> =
        [("p", &pack), ("bb", &big_box)].into_iter().collect();
    assert_eq!(unpack(&case, &by_uuid), Unpacked::TooBig);
}

#[test]
fn one_product_per_cardmarket_id_preferring_one_with_contents() {
    let mut cat = catalog();
    let mut empty_first = product("dup", "booster_pack", Some(PACK), SealedContents::default());
    empty_first.name = "A duplicate".into();
    cat.products.insert(0, empty_first);
    let products = scope_products(&cat, "2023-12-08");
    let packs: Vec<&RankedProduct> = products.iter().filter(|p| p.id_product == PACK).collect();
    assert_eq!(packs.len(), 1);
    assert!(matches!(packs[0].contents, Unpacked::Ready(_)));
}

// ── EV ───────────────────────────────────────────────────────────────────────

#[test]
fn pack_and_box_ev_follow_the_weights() {
    let data = data();
    let rows = build_rows(&data, params(0.5));
    let pack = row(&rows, PACK).ev.clone().unwrap();
    assert!(close(pack.ev, 6.5), "{}", pack.ev);
    // Gross also counts the commons: 0.75 × (0.4 + 6) + 0.25 × (0.4 + 8).
    assert!(close(pack.gross, 6.9), "{}", pack.gross);
    assert!(close(pack.copies, 3.0));
    assert!(close(pack.counted, 1.0));
    assert!(close(pack.coverage(), 1.0));
    assert_eq!(pack.liquid, None, "no sales history loaded");

    let bx = row(&rows, BOX);
    let ev = bx.ev.as_ref().unwrap();
    assert!(close(ev.ev, 195.0));
    assert_eq!(ev.packs, 30);
    assert!(close(ev.per_pack().unwrap(), 6.5));
    assert!(close(bx.ratio.unwrap(), 195.0 / 180.0));
    assert_eq!(bx.sealed_price, Some(180.0));
    assert_eq!(bx.status, SealedStatus::Ready);

    // Without a cutoff, EV equals gross.
    let rows = build_rows(&data, params(0.0));
    let pack = row(&rows, PACK).ev.clone().unwrap();
    assert!(close(pack.ev, pack.gross));
}

#[test]
fn bundles_add_promos_and_land_packs() {
    let mut data = data();
    let rows = build_rows(&data, params(0.5));
    let bundle = row(&rows, BUNDLE);
    let ev = bundle.ev.as_ref().unwrap();
    // 9 packs + foil promo €4 + land pack (only the €2 land counts).
    assert!(close(ev.ev, 9.0 * 6.5 + 4.0 + 2.0), "{}", ev.ev);
    assert!(close(ev.copies, 9.0 * 3.0 + 1.0 + 21.0));
    assert_eq!(ev.unvalued_decks, 0);
    assert_eq!(bundle.extras, 1);
    assert_eq!(bundle.notes().0, "");

    data.decks.clear();
    let rows = build_rows(&data, params(0.5));
    let bundle = row(&rows, BUNDLE);
    let ev = bundle.ev.as_ref().unwrap();
    assert!(close(ev.ev, 9.0 * 6.5 + 4.0));
    assert_eq!(ev.unvalued_decks, 1);
    assert_eq!(bundle.notes().0, "land pack not valued");
}

#[test]
fn a_pack_without_booster_data_has_no_ev() {
    let data = data();
    let rows = build_rows(&data, params(0.5));
    let kit = row(&rows, KIT);
    assert_eq!(
        kit.status,
        SealedStatus::PackDataMissing(vec![pack_ref("prerelease")])
    );
    assert!(kit.ev.is_none() && kit.ratio.is_none());
    assert_eq!(
        kit.notes(),
        (
            "pack contents missing".to_string(),
            Some("TST prerelease".to_string())
        )
    );
}

#[test]
fn foils_fall_back_to_non_foil_never_the_reverse() {
    let mut data = data();
    data.prices.insert(103, price(103, Some(3.0), None));
    let rows = build_rows(&data, params(0.5));
    let pack = row(&rows, PACK).ev.clone().unwrap();
    // The foil sheet now pays €3: 0.75 × 6 + 0.25 × 3.
    assert!(close(pack.ev, 5.25), "{}", pack.ev);
    assert!(close(pack.foil_fallback, 0.25));
    let box_row = row(&rows, BOX).clone();
    assert_eq!(box_row.notes().0, "≈8 foil→non-foil");

    // A non-foil card never takes a foil price.
    let mut data = self::data();
    data.prices.insert(104, price(104, None, Some(50.0)));
    let rows = build_rows(&data, params(0.5));
    let pack = row(&rows, PACK).ev.clone().unwrap();
    assert!(close(pack.ev, 0.75 * 2.0 + 0.25 * 8.0), "{}", pack.ev);
    assert!(pack.coverage() < 1.0);
}

#[test]
fn unsold_foils_count_at_non_foil_and_liquid_ev_weights_sales() {
    let mut data = data();
    let sold_daily = SalesStats {
        nonfoil_days: 14,
        foil_days: 14,
        observed_days: 14,
        nonfoil_recent: true,
        foil_recent: true,
    };
    let mut sales = SalesMap::new();
    sales.insert(104, sold_daily);
    // r1: non-foil sells on 7 of 14 days (full weight), the foil never.
    sales.insert(
        103,
        SalesStats {
            nonfoil_days: 7,
            foil_days: 0,
            observed_days: 14,
            nonfoil_recent: true,
            foil_recent: false,
        },
    );
    data.sales = Some(sales);
    let rows = build_rows(&data, params(0.5));
    let pack = row(&rows, PACK).ev.clone().unwrap();
    assert!(close(pack.ev, 0.75 * 6.0 + 0.25 * 3.0), "{}", pack.ev);
    assert!(close(pack.liquid.unwrap(), pack.ev));

    let mut off = params(0.5);
    off.foil_needs_sales = false;
    let rows = build_rows(&data, off);
    assert!(close(row(&rows, PACK).ev.as_ref().unwrap().ev, 6.5));
}

#[test]
fn stale_sealed_prices_are_flagged() {
    let mut data = data();
    let mut p = price(BOX, Some(100.0), None);
    p.low = Some(150.0);
    data.prices.insert(BOX, p);
    let rows = build_rows(&data, params(0.5));
    let bx = row(&rows, BOX);
    assert_eq!(bx.stale_sealed(), Some(150.0));
    let (note, hover) = bx.notes();
    assert!(note.starts_with("⚠ cheapest offer €150.00"), "{note}");
    assert!(hover.is_some());
}

// ── Ranking ──────────────────────────────────────────────────────────────────

#[test]
fn rows_sort_with_missing_values_last_and_filter_by_kind_and_text() {
    let data = data();
    let mut rows = build_rows(&data, params(0.5));
    sort_rows(&mut rows, SealedSort::Ev, true);
    let ids: Vec<u64> = rows.iter().map(|r| r.id_product).collect();
    assert_eq!(ids, [BOX, BUNDLE, PACK, KIT]);
    sort_rows(&mut rows, SealedSort::Ev, false);
    assert_eq!(
        rows.last().unwrap().id_product,
        KIT,
        "no EV: last both ways"
    );
    sort_rows(&mut rows, SealedSort::Ratio, true);
    assert_eq!(rows[0].id_product, BUNDLE, "64.5 / 50");
    sort_rows(&mut rows, SealedSort::Name, false);
    assert_eq!(rows[0].name, "Test box");

    let shown = |kind, filter: &str, hide| -> Vec<u64> {
        visible_rows(&rows, filter, kind, hide)
            .iter()
            .map(|r| r.id_product)
            .collect()
    };
    assert_eq!(shown(Some(SealedKind::Bundle), "", false), [BUNDLE]);
    assert_eq!(shown(None, "", true).len(), 3);
    assert_eq!(shown(None, "tst", false).len(), 4, "set code");
    assert_eq!(shown(None, "test set", false).len(), 4, "set name");
    assert_eq!(shown(None, "KIT", false), [KIT]);
    assert!(
        shown(None, "ts", false).is_empty(),
        "set code matches whole"
    );
}

// ── Detail ───────────────────────────────────────────────────────────────────

#[test]
fn the_pack_breakdown_shows_sheets_by_value() {
    let data = data();
    let packs = pack_breakdown(&data, &contents_of(&data, BOX), params(0.5));
    assert_eq!(packs.len(), 1);
    let pack = &packs[0];
    assert_eq!(pack.count, 30);
    assert_eq!(pack.name.as_deref(), Some("Test Play Booster"));
    assert!(close(pack.per_pack.ev, 6.5));
    let names: Vec<&str> = pack.sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["rare", "foilRare", "common"]);
    assert!(close(pack.sheets[0].picks, 0.75));
    assert!(close(pack.sheets[0].per_pick.ev, 6.0));
    assert!(close(pack.sheets[2].picks, 2.0));
    assert_eq!(pack.sheets[1].cards, 1);
    assert!(pack.sheets[1].foil);
}

#[test]
fn top_cards_rank_by_expected_value_added() {
    let data = data();
    let top = top_cards(&data, &contents_of(&data, BOX), params(0.5), 3);
    let summary: Vec<(&str, bool, f64, f64)> = top
        .iter()
        .map(|c| (c.name.as_str(), c.foil, c.expected, c.value))
        .collect();
    // Mythic: 30 × 0.75 × 1/3 = 7.5 copies × 12; foil rare 7.5 × 8; rare 15 × 3.
    assert_eq!(
        summary,
        [
            ("Mythic", false, 7.5, 90.0),
            ("Rare", true, 7.5, 60.0),
            ("Rare", false, 15.0, 45.0)
        ]
    );
    assert!(top.iter().all(|c| !c.fixed));

    let top = top_cards(&data, &contents_of(&data, BUNDLE), params(0.5), 10);
    let promo = top.iter().find(|c| c.fixed).unwrap();
    assert_eq!(
        (promo.name.as_str(), promo.expected, promo.value),
        ("Promo", 1.0, 4.0)
    );
    let commons = top.iter().filter(|c| c.value == 0.0).count();
    assert_eq!(commons, 2, "below the cutoff: listed with no value");
}

#[test]
fn deck_lines_and_promos_are_valued() {
    let data = data();
    let bundle = contents_of(&data, BUNDLE);
    let decks = deck_lines(&data, &bundle, params(0.5));
    assert_eq!(decks.len(), 1);
    assert!(close(decks[0].ev.as_ref().unwrap().ev, 2.0));
    let (found, worth) = fixed_card_worth(&data, &promo(), params(0.5));
    assert_eq!(found.unwrap().mcm_id, Some(105));
    assert!(close(worth.counted, 4.0));
}

// ── Value spread ─────────────────────────────────────────────────────────────

#[test]
fn the_value_spread_is_seeded_and_centred_on_the_ev() {
    let data = data();
    let bx = contents_of(&data, BOX);
    let spread = value_spread(&data, &bx, params(0.5), Some(180.0), 7).unwrap();
    assert_eq!(
        spread,
        value_spread(&data, &bx, params(0.5), Some(180.0), 7).unwrap()
    );
    assert_eq!(spread.samples, PRODUCT_SAMPLES);
    assert!(
        (spread.mean - 195.0).abs() < 195.0 * 0.03,
        "{}",
        spread.mean
    );
    assert!(spread.p10 <= spread.median && spread.median <= spread.p90);
    assert!(spread.p10 < 195.0 && spread.p90 > 195.0);
    let chance = spread.chance_at_least_sealed.unwrap();
    assert!((0.0..=1.0).contains(&chance) && chance > 0.5, "{chance}");

    let other = value_spread(&data, &bx, params(0.5), None, 8).unwrap();
    assert_ne!(other.mean, spread.mean, "another seed, other samples");
    assert_eq!(other.chance_at_least_sealed, None);
}

#[test]
fn the_spread_needs_every_packs_data() {
    let data = data();
    assert!(value_spread(&data, &contents_of(&data, KIT), params(0.5), None, 1).is_none());
    // Only fixed value: every sample the same.
    let fixed = ProductContents {
        cards: vec![(promo(), 2)],
        ..ProductContents::default()
    };
    let spread = value_spread(&data, &fixed, params(0.5), Some(10.0), 1).unwrap();
    assert!(close(spread.p10, 8.0) && close(spread.p90, 8.0));
    assert_eq!(spread.chance_at_least_sealed, Some(0.0));
}

// ── Prices and sales ─────────────────────────────────────────────────────────

#[test]
fn price_ids_and_sales_candidates_cover_every_card() {
    let data = data();
    assert_eq!(
        data.price_ids(),
        [101, 102, 103, 104, 105, 106, 107, BOX, PACK, BUNDLE, KIT]
    );
    // ≥ €0.50 in the finish found: r1 (both), m1, foil promo, the €2 land.
    assert_eq!(data.sales_candidates(), [103, 104, 105, 107]);
}
