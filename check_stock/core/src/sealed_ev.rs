//! Sealed EV: expected singles value of booster boxes, packs, bundles and
//! prerelease kits.
//!
//! Pure logic behind the Sealed EV page — no network. What a product
//! contains comes from MTGJSON's sealed catalog; what a pack contains comes
//! from the set's booster configuration (weighted pack variants made of
//! weighted print sheets); every price comes from the inventory_sync tracker
//! (see [`crate::sealed_loader`]). This module joins them:
//!
//! - **Pack EV** = Σ over variants (variant weight ÷ total) × Σ over its
//!   sheets (cards taken × the sheet's expected value per card), where a
//!   sheet's value per card = Σ (card weight ÷ sheet weight) × unit price.
//!   Expectation is linear, so this is exact for the given weights; MTGJSON's
//!   duplicate and colour-balance rules do not change it.
//! - **Product EV** = packs × pack EV + fixed promo cards + decks (a bundle's
//!   land pack, valued like a precon). Extras (dice, deck boxes) count 0.
//! - The precon rules apply unchanged: a card copy counts when its unit price
//!   is at least the bulk cutoff; foils use the foil price and fall back to
//!   non-foil (flagged), never the reverse; with `foil_needs_sales` an unsold
//!   foil is valued at its non-foil price; Liquid EV weights each counted card
//!   by how often it sold.
//! - **Value spread** ([`value_spread`]): EV is an average, but one box is
//!   far from it — most boxes are worth less, a few much more. A seeded
//!   simulation opens [`PACK_SAMPLES`] packs per pack type and builds
//!   [`PRODUCT_SAMPLES`] products from them, for the median, the 10–90 %
//!   range and the chance that the singles reach the sealed price.

use crate::api::inventory_sync::{LatestPrice, PriceField};
use crate::api::mtgjson::{
    BoosterConfig, BoosterSheet, CatalogProduct, DeckKey, FixedCard, PackRef, PreconDeck,
    SealedCatalog, SealedKind,
};
use crate::precon_ev::{
    card_unit, liquidity_weight, sales_candidates_from, sealed_price, stale_below_offer, summarize,
    value_cards, DeckEv, EvParams, SalesMap, UnitPrice,
};
use chrono::{Months, NaiveDate};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

/// Products from sets released in the last this many years are ranked
/// (owner's decision, 2026-12-08).
pub const SEALED_YEARS: u32 = 3;
/// Products with more packs than this (cases of cases) are not valued.
pub const MAX_PACKS_PER_PRODUCT: u32 = 1_000;
/// How deep nested products (box → pack) are followed.
const MAX_NESTING: usize = 4;
/// Cards listed as the biggest contributors on the product page.
pub const TOP_CARDS: usize = 25;
/// Packs opened per pack type in the value-spread simulation.
pub const PACK_SAMPLES: usize = 4_000;
/// Products built from those packs.
pub const PRODUCT_SAMPLES: usize = 2_000;

/// First release date of the ranked products: [`SEALED_YEARS`] before `today`.
pub fn since_date(today: NaiveDate) -> NaiveDate {
    today
        .checked_sub_months(Months::new(SEALED_YEARS * 12))
        .unwrap_or(today)
}

// ── Contents ─────────────────────────────────────────────────────────────────

/// What a product contains once nested products are unpacked; every list is
/// sorted and counts are per product.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProductContents {
    pub packs: Vec<(PackRef, u32)>,
    pub cards: Vec<(FixedCard, u32)>,
    pub decks: Vec<(DeckKey, u32)>,
    /// Extras without card value.
    pub others: Vec<(String, u32)>,
    /// Nested products MTGJSON names but does not describe (not valued).
    pub unknown: u32,
}

impl ProductContents {
    pub fn pack_count(&self) -> u32 {
        self.packs.iter().map(|(_, n)| n).sum()
    }
}

/// A product's contents, or why it has none that can be valued.
#[derive(Debug, Clone, PartialEq)]
pub enum Unpacked {
    Ready(ProductContents),
    /// MTGJSON lists no packs, cards or decks.
    Empty,
    /// The contents differ from copy to copy.
    Variable,
    /// More than [`MAX_PACKS_PER_PRODUCT`] packs.
    TooBig,
}

#[derive(Default)]
struct Acc {
    packs: BTreeMap<PackRef, u32>,
    cards: BTreeMap<(String, String, bool), (FixedCard, u32)>,
    decks: BTreeMap<(String, String), (DeckKey, u32)>,
    others: BTreeMap<String, u32>,
    unknown: u32,
    variable: bool,
}

fn add_contents<'a>(
    product: &'a CatalogProduct,
    times: u32,
    depth: usize,
    path: &mut Vec<&'a str>,
    by_uuid: &HashMap<&str, &'a CatalogProduct>,
    acc: &mut Acc,
) {
    let c = &product.contents;
    acc.variable |= c.variable;
    for pack in &c.packs {
        let n = acc.packs.entry(pack.clone()).or_default();
        *n = n.saturating_add(times);
    }
    for card in &c.cards {
        let key = (card.set_code.clone(), card.uuid.clone(), card.foil);
        let entry = acc.cards.entry(key).or_insert_with(|| (card.clone(), 0));
        entry.1 = entry.1.saturating_add(times);
    }
    for deck in &c.decks {
        let key = (deck.set_code.clone(), deck.name.to_lowercase());
        let entry = acc.decks.entry(key).or_insert_with(|| (deck.clone(), 0));
        entry.1 = entry.1.saturating_add(times);
    }
    for other in &c.other {
        let n = acc.others.entry(other.clone()).or_default();
        *n = n.saturating_add(times);
    }
    for (uuid, count) in &c.sealed {
        let times = times.saturating_mul(*count);
        let child = by_uuid.get(uuid.as_str()).copied();
        match child {
            Some(child) if depth < MAX_NESTING && !path.contains(&child.uuid.as_str()) => {
                path.push(child.uuid.as_str());
                add_contents(child, times, depth + 1, path, by_uuid, acc);
                path.pop();
            }
            _ => acc.unknown = acc.unknown.saturating_add(times),
        }
    }
}

/// Unpacks a product: its own contents plus every nested product's,
/// multiplied by their counts (cycles and depth beyond [`MAX_NESTING`] are
/// counted as unknown items).
pub fn unpack(product: &CatalogProduct, by_uuid: &HashMap<&str, &CatalogProduct>) -> Unpacked {
    let mut acc = Acc::default();
    let mut path = vec![product.uuid.as_str()];
    add_contents(product, 1, 0, &mut path, by_uuid, &mut acc);
    if acc.variable {
        return Unpacked::Variable;
    }
    let contents = ProductContents {
        packs: acc.packs.into_iter().collect(),
        cards: acc.cards.into_values().collect(),
        decks: acc.decks.into_values().collect(),
        others: acc.others.into_iter().collect(),
        unknown: acc.unknown,
    };
    if contents.pack_count() > MAX_PACKS_PER_PRODUCT {
        return Unpacked::TooBig;
    }
    if contents.packs.is_empty() && contents.cards.is_empty() && contents.decks.is_empty() {
        return Unpacked::Empty;
    }
    Unpacked::Ready(contents)
}

/// A product the sealed EV ranks.
#[derive(Debug, Clone, PartialEq)]
pub struct RankedProduct {
    pub id_product: u64,
    pub name: String,
    pub kind: SealedKind,
    /// MTGJSON's subtype (`play`, `collector`, `gift_bundle`, …).
    pub subtype: Option<String>,
    pub set_code: String,
    pub set_name: String,
    pub release_date: Option<String>,
    pub contents: Unpacked,
}

/// The ranked products of the catalog: a [`SealedKind`], a Cardmarket id, not
/// online-only, released (product date, else set date) on or after `since`
/// (`YYYY-MM-DD`). One product per Cardmarket id (the first that can be
/// valued wins). Newest first, then by name.
pub fn scope_products(catalog: &SealedCatalog, since: &str) -> Vec<RankedProduct> {
    let by_uuid: HashMap<&str, &CatalogProduct> = catalog
        .products
        .iter()
        .map(|p| (p.uuid.as_str(), p))
        .collect();
    let sets: HashMap<&str, _> = catalog.sets.iter().map(|s| (s.code.as_str(), s)).collect();
    let mut out: Vec<RankedProduct> = Vec::new();
    let mut seen: HashMap<u64, usize> = HashMap::new();
    for p in &catalog.products {
        let (Some(kind), Some(id)) = (p.kind(), p.mcm_id) else {
            continue;
        };
        let set = sets.get(p.set_code.as_str());
        if set.is_some_and(|s| s.online_only) {
            continue;
        }
        let release = p
            .release_date
            .clone()
            .or_else(|| set.and_then(|s| s.release_date.clone()));
        if release.as_deref().is_none_or(|r| r < since) {
            continue;
        }
        let product = RankedProduct {
            id_product: id,
            name: p.name.clone(),
            kind,
            subtype: p.subtype.clone(),
            set_code: p.set_code.clone(),
            set_name: set.map(|s| s.name.clone()).unwrap_or_default(),
            release_date: release,
            contents: unpack(p, &by_uuid),
        };
        match seen.get(&id) {
            Some(&i) => {
                let ready = |c: &Unpacked| matches!(c, Unpacked::Ready(_));
                if !ready(&out[i].contents) && ready(&product.contents) {
                    out[i] = product;
                }
            }
            None => {
                seen.insert(id, out.len());
                out.push(product);
            }
        }
    }
    out.sort_by(|a, b| {
        b.release_date
            .cmp(&a.release_date)
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

// ── Loaded data ──────────────────────────────────────────────────────────────

/// A deck key in lower case: MTGJSON's sealed contents and its deck list
/// do not always spell set codes and names alike.
pub fn normalized_deck_key(key: &DeckKey) -> DeckKey {
    DeckKey {
        set_code: key.set_code.to_lowercase(),
        name: key.name.to_lowercase(),
    }
}

/// A card a sheet or a product names, with what pricing needs.
#[derive(Debug, Clone, PartialEq)]
pub struct CardRef {
    pub set_code: String,
    pub name: String,
    pub number: String,
    pub rarity: Option<String>,
    pub mcm_id: Option<u64>,
}

/// Everything a load produced; rows are rebuilt from it without refetching.
#[derive(Debug, Clone, Default)]
pub struct SealedData {
    pub products: Vec<RankedProduct>,
    /// First release date included (`YYYY-MM-DD`).
    pub since: String,
    pub catalog_version: Option<String>,
    pub catalog_fetched_at_unix: i64,
    /// MTGJSON was unreachable and an older cached catalog was used.
    pub catalog_stale: bool,
    /// Booster configurations of the products' packs.
    pub configs: HashMap<PackRef, BoosterConfig>,
    /// Set files used (cached or downloaded).
    pub set_files: usize,
    /// Set code → why its file is missing (log only; may name addresses).
    pub set_errors: BTreeMap<String, String>,
    /// Sets served from an outdated cache because the download failed.
    pub stale_sets: Vec<String>,
    /// uuid → card, for every sheet card and fixed card.
    pub cards: HashMap<String, CardRef>,
    pub deck_list_version: Option<String>,
    /// Deck key ([`normalized_deck_key`]) → MTGJSON deck file.
    pub deck_files: HashMap<DeckKey, String>,
    /// Deck file → decklist.
    pub decks: HashMap<String, PreconDeck>,
    /// Latest tracker price per product id (cards and sealed products).
    pub prices: HashMap<u64, LatestPrice>,
    /// Sales stats of the cards (cached per day); `None` until loaded.
    pub sales: Option<SalesMap>,
    pub sales_error: Option<String>,
}

impl SealedData {
    pub fn product(&self, id_product: u64) -> Option<&RankedProduct> {
        self.products.iter().find(|p| p.id_product == id_product)
    }

    fn deck(&self, key: &DeckKey) -> Option<&PreconDeck> {
        self.decks
            .get(self.deck_files.get(&normalized_deck_key(key))?)
    }

    /// Every `(card id, is foil)` the products can contain.
    fn priced_cards(&self) -> impl Iterator<Item = (u64, bool)> + '_ {
        let sheets = self.configs.values().flat_map(|c| c.sheets.values());
        let sheet_cards = sheets.flat_map(move |s| {
            s.cards
                .iter()
                .filter_map(move |(uuid, _)| Some((self.cards.get(uuid)?.mcm_id?, s.foil)))
        });
        let fixed = self.products.iter().flat_map(move |p| match &p.contents {
            Unpacked::Ready(c) => c
                .cards
                .iter()
                .filter_map(|(card, _)| Some((self.cards.get(&card.uuid)?.mcm_id?, card.foil)))
                .collect(),
            _ => Vec::new(),
        });
        let decks = self
            .decks
            .values()
            .flat_map(|d| d.cards.iter())
            .filter_map(|c| Some((c.mcm_id?, c.is_foil)));
        sheet_cards.chain(fixed).chain(decks)
    }

    /// Every product id whose price is needed: the ranked products and all
    /// cards. Sorted, deduplicated.
    pub fn price_ids(&self) -> Vec<u64> {
        let mut ids: Vec<u64> = self
            .products
            .iter()
            .map(|p| p.id_product)
            .chain(self.priced_cards().map(|(id, _)| id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// Cards worth fetching sales history for (see
    /// [`crate::precon_ev::sales_candidates_from`]).
    pub fn sales_candidates(&self) -> Vec<u64> {
        sales_candidates_from(self.priced_cards(), &self.prices)
    }
}

// ── Valuing cards ────────────────────────────────────────────────────────────

/// One card copy under the EV rules.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CardWorth {
    pub unit: Option<UnitPrice>,
    /// The unit price if it reaches the cutoff, else 0.
    pub counted: f64,
    /// `counted` × liquidity weight (0 without sales history).
    pub liquid: f64,
    pub sale_days: Option<u8>,
    pub observed_days: Option<u8>,
    pub liquidity: Option<f64>,
}

struct Valuer<'a> {
    data: &'a SealedData,
    params: EvParams,
}

impl Valuer<'_> {
    fn worth(&self, mcm_id: Option<u64>, foil: bool) -> CardWorth {
        let row = mcm_id.and_then(|id| self.data.prices.get(&id));
        let stats = self
            .data
            .sales
            .as_ref()
            .zip(mcm_id)
            .map(|(m, id)| m.get(&id).copied().unwrap_or_default());
        let unit = card_unit(row, stats, self.params, foil);
        let sale_days = stats.zip(unit).map(|(s, u)| {
            if foil && !u.foil_fallback {
                s.foil_days
            } else {
                s.nonfoil_days
            }
        });
        let observed_days = sale_days.and(stats.map(|s| s.observed_days));
        let liquidity = sale_days
            .zip(observed_days)
            .map(|(d, o)| liquidity_weight(d, o));
        let counted = unit
            .filter(|u| u.eur >= self.params.cutoff)
            .map_or(0.0, |u| u.eur);
        CardWorth {
            unit,
            counted,
            liquid: counted * liquidity.unwrap_or(0.0),
            sale_days,
            observed_days,
            liquidity,
        }
    }

    fn card_id(&self, uuid: &str) -> Option<u64> {
        self.data.cards.get(uuid)?.mcm_id
    }
}

/// Expected value and copies, for one card pick, one pack or one product.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Expect {
    /// Value of the copies at or above the cutoff.
    pub ev: f64,
    /// Value of all priced copies.
    pub gross: f64,
    /// `ev` weighted by sales frequency.
    pub liquid: f64,
    pub copies: f64,
    pub priced: f64,
    /// Copies at or above the cutoff.
    pub counted: f64,
    /// Copies valued at the non-foil price instead of the foil price.
    pub foil_fallback: f64,
}

impl Expect {
    fn add(&mut self, other: &Expect, times: f64) {
        self.ev += other.ev * times;
        self.gross += other.gross * times;
        self.liquid += other.liquid * times;
        self.copies += other.copies * times;
        self.priced += other.priced * times;
        self.counted += other.counted * times;
        self.foil_fallback += other.foil_fallback * times;
    }

    fn card(worth: &CardWorth) -> Expect {
        let unit = worth.unit;
        Expect {
            ev: worth.counted,
            gross: unit.map_or(0.0, |u| u.eur),
            liquid: worth.liquid,
            copies: 1.0,
            priced: if unit.is_some() { 1.0 } else { 0.0 },
            counted: if worth.counted > 0.0 { 1.0 } else { 0.0 },
            foil_fallback: if unit.is_some_and(|u| u.foil_fallback) {
                1.0
            } else {
                0.0
            },
        }
    }
}

fn sheet_expect(sheet: &BoosterSheet, v: &Valuer) -> Expect {
    let total = sheet.total_weight();
    let mut out = Expect::default();
    if total <= 0.0 {
        return out;
    }
    for (uuid, w) in &sheet.cards {
        let worth = v.worth(v.card_id(uuid), sheet.foil);
        out.add(&Expect::card(&worth), w / total);
    }
    out
}

/// Expected value of one pack; `sheets` caches the sheets' values per pick.
fn pack_expect(config: &BoosterConfig, v: &Valuer) -> Expect {
    let total = config.total_weight();
    let mut out = Expect::default();
    if total <= 0.0 {
        return out;
    }
    let per_pick: HashMap<&str, Expect> = config
        .sheets
        .iter()
        .map(|(name, sheet)| (name.as_str(), sheet_expect(sheet, v)))
        .collect();
    for variant in &config.variants {
        let share = variant.weight / total;
        for (sheet, picks) in &variant.contents {
            if let Some(e) = per_pick.get(sheet.as_str()) {
                out.add(e, share * f64::from(*picks));
            }
        }
    }
    out
}

/// Aggregated value of a product.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SealedEv {
    pub ev: f64,
    pub gross: f64,
    /// `None` without sales history.
    pub liquid: Option<f64>,
    pub packs: u32,
    /// Expected card copies (packs, promos and decks).
    pub copies: f64,
    pub priced: f64,
    pub counted: f64,
    pub foil_fallback: f64,
    /// Decks (land packs) whose decklist is not loaded: left out.
    pub unvalued_decks: u32,
}

impl SealedEv {
    /// Expected share of copies with a price (0.0–1.0).
    pub fn coverage(&self) -> f64 {
        if self.copies > 0.0 {
            self.priced / self.copies
        } else {
            0.0
        }
    }

    /// EV per pack, when the product has packs.
    pub fn per_pack(&self) -> Option<f64> {
        (self.packs > 0).then(|| self.ev / f64::from(self.packs))
    }
}

fn deck_expect(deck: &PreconDeck, data: &SealedData, params: EvParams) -> (DeckEv, Expect) {
    let values = value_cards(
        &[deck],
        |i| data.prices.get(&i),
        data.sales.as_ref(),
        params,
    );
    let ev = summarize(&values, params.cutoff);
    let expect = Expect {
        ev: ev.ev,
        gross: ev.gross,
        liquid: ev.liquid.unwrap_or(0.0),
        copies: f64::from(ev.total_copies),
        priced: f64::from(ev.priced_copies),
        counted: f64::from(ev.counted_copies),
        foil_fallback: f64::from(ev.foil_fallback_copies),
    };
    (ev, expect)
}

/// Why a product has (or lacks) an EV.
#[derive(Debug, Clone, PartialEq)]
pub enum SealedStatus {
    Ready,
    Empty,
    Variable,
    TooBig,
    /// These packs' booster data could not be loaded.
    PackDataMissing(Vec<PackRef>),
}

/// One row of the ranking table.
#[derive(Debug, Clone, PartialEq)]
pub struct SealedRow {
    pub id_product: u64,
    pub name: String,
    pub kind: SealedKind,
    pub subtype: Option<String>,
    pub set_code: String,
    pub set_name: String,
    pub release_date: Option<String>,
    pub status: SealedStatus,
    pub sealed_price: Option<f64>,
    /// Cheapest current offer (Cardmarket `low`).
    pub sealed_low: Option<f64>,
    pub ev: Option<SealedEv>,
    pub ratio: Option<f64>,
    /// Extras without card value, and nested items MTGJSON does not describe.
    pub extras: u32,
    pub unknown: u32,
}

impl SealedRow {
    pub fn is_ready(&self) -> bool {
        self.status == SealedStatus::Ready
    }

    /// The cheapest offer, when the sealed price used is stale below it.
    pub fn stale_sealed(&self) -> Option<f64> {
        stale_below_offer(self.sealed_price, self.sealed_low)
    }

    /// Short note for the ranking table plus optional hover detail.
    pub fn notes(&self) -> (String, Option<String>) {
        match &self.status {
            SealedStatus::Ready => {
                let mut parts = Vec::new();
                let mut hover = None;
                if let (Some(low), Some(price)) = (self.stale_sealed(), self.sealed_price) {
                    parts.push(format!("⚠ cheapest offer €{low:.2}"));
                    hover = Some(format!(
                        "Nobody sells near the sealed price used (€{price:.2}) — the cheapest \
                         offer is €{low:.2}. Thin market: EV/Sealed is overstated."
                    ));
                }
                if let Some(ev) = &self.ev {
                    if ev.unvalued_decks > 0 {
                        parts.push("land pack not valued".to_string());
                    }
                    // Expected copies: whole numbers from one copy on.
                    if ev.foil_fallback >= 0.95 {
                        parts.push(format!("≈{:.0} foil→non-foil", ev.foil_fallback));
                    } else if ev.foil_fallback >= 0.05 {
                        parts.push(format!("{:.1} foil→non-foil", ev.foil_fallback));
                    }
                }
                if self.unknown > 0 {
                    parts.push(format!("{} unknown item(s)", self.unknown));
                }
                (parts.join(" · "), hover)
            }
            SealedStatus::Empty => ("contents not on MTGJSON".to_string(), None),
            SealedStatus::Variable => ("contents vary".to_string(), None),
            SealedStatus::TooBig => (
                format!("more than {MAX_PACKS_PER_PRODUCT} packs: not valued"),
                None,
            ),
            SealedStatus::PackDataMissing(packs) => (
                "pack contents missing".to_string(),
                Some(
                    packs
                        .iter()
                        .map(|p| format!("{} {}", p.set_code, p.code))
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
            ),
        }
    }
}

/// The EV of a product's contents, or the packs whose data is missing.
fn contents_ev(
    contents: &ProductContents,
    data: &SealedData,
    params: EvParams,
    packs: &mut HashMap<PackRef, Expect>,
) -> Result<SealedEv, Vec<PackRef>> {
    let v = Valuer { data, params };
    let missing: Vec<PackRef> = contents
        .packs
        .iter()
        .filter(|(p, _)| !data.configs.contains_key(p))
        .map(|(p, _)| p.clone())
        .collect();
    if !missing.is_empty() {
        return Err(missing);
    }
    let mut total = Expect::default();
    for (pack, n) in &contents.packs {
        let e = *packs
            .entry(pack.clone())
            .or_insert_with(|| pack_expect(&data.configs[pack], &v));
        total.add(&e, f64::from(*n));
    }
    for (card, n) in &contents.cards {
        let worth = v.worth(v.card_id(&card.uuid), card.foil);
        total.add(&Expect::card(&worth), f64::from(*n));
    }
    let mut unvalued_decks = 0;
    for (key, n) in &contents.decks {
        match data.deck(key) {
            Some(deck) => total.add(&deck_expect(deck, data, params).1, f64::from(*n)),
            None => unvalued_decks += n,
        }
    }
    Ok(SealedEv {
        ev: total.ev,
        gross: total.gross,
        liquid: data.sales.is_some().then_some(total.liquid),
        packs: contents.pack_count(),
        copies: total.copies,
        priced: total.priced,
        counted: total.counted,
        foil_fallback: total.foil_fallback,
        unvalued_decks,
    })
}

/// Builds one ranking row per ranked product.
pub fn build_rows(data: &SealedData, params: EvParams) -> Vec<SealedRow> {
    let mut packs = HashMap::new();
    data.products
        .iter()
        .map(|p| build_row(p, data, params, &mut packs))
        .collect()
}

/// The ranking row of one product.
pub fn product_row(data: &SealedData, id_product: u64, params: EvParams) -> Option<SealedRow> {
    let p = data.product(id_product)?;
    Some(build_row(p, data, params, &mut HashMap::new()))
}

fn build_row(
    p: &RankedProduct,
    data: &SealedData,
    params: EvParams,
    packs: &mut HashMap<PackRef, Expect>,
) -> SealedRow {
    let sealed = sealed_price(data.prices.get(&p.id_product), params.sealed_field);
    let sealed_low = sealed_price(data.prices.get(&p.id_product), PriceField::Low);
    let (status, ev, extras, unknown) = match &p.contents {
        Unpacked::Ready(c) => {
            let extras = c.others.iter().map(|(_, n)| n).sum();
            match contents_ev(c, data, params, packs) {
                Ok(ev) => (SealedStatus::Ready, Some(ev), extras, c.unknown),
                Err(missing) => (
                    SealedStatus::PackDataMissing(missing),
                    None,
                    extras,
                    c.unknown,
                ),
            }
        }
        Unpacked::Empty => (SealedStatus::Empty, None, 0, 0),
        Unpacked::Variable => (SealedStatus::Variable, None, 0, 0),
        Unpacked::TooBig => (SealedStatus::TooBig, None, 0, 0),
    };
    let ratio = ev
        .as_ref()
        .and_then(|e| sealed.filter(|s| *s > 0.0).map(|s| e.ev / s));
    SealedRow {
        id_product: p.id_product,
        name: p.name.clone(),
        kind: p.kind,
        subtype: p.subtype.clone(),
        set_code: p.set_code.clone(),
        set_name: p.set_name.clone(),
        release_date: p.release_date.clone(),
        status,
        sealed_price: sealed,
        sealed_low,
        ev,
        ratio,
        extras,
        unknown,
    }
}

// ── Ranking ──────────────────────────────────────────────────────────────────

/// Columns the ranking can be sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SealedSort {
    #[default]
    Ratio,
    Ev,
    Liquid,
    PerPack,
    Sealed,
    Coverage,
    Release,
    Name,
}

fn cmp_none_last<T>(
    a: Option<T>,
    b: Option<T>,
    desc: bool,
    cmp: impl Fn(&T, &T) -> Ordering,
) -> Ordering {
    match (a, b) {
        (Some(x), Some(y)) => {
            let ord = cmp(&x, &y);
            if desc {
                ord.reverse()
            } else {
                ord
            }
        }
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// Sorts rows in place; rows without a value for the column go last, ties
/// break by name, then Cardmarket id.
pub fn sort_rows(rows: &mut [SealedRow], sort: SealedSort, desc: bool) {
    let num = |r: &SealedRow| -> Option<f64> {
        match sort {
            SealedSort::Ratio => r.ratio,
            SealedSort::Ev => r.ev.as_ref().map(|e| e.ev),
            SealedSort::Liquid => r.ev.as_ref().and_then(|e| e.liquid),
            SealedSort::PerPack => r.ev.as_ref().and_then(SealedEv::per_pack),
            SealedSort::Sealed => r.sealed_price,
            SealedSort::Coverage => r.ev.as_ref().map(SealedEv::coverage),
            SealedSort::Release | SealedSort::Name => None,
        }
    };
    rows.sort_by(|a, b| {
        let ord = match sort {
            SealedSort::Name => cmp_none_last(
                Some(a.name.to_lowercase()),
                Some(b.name.to_lowercase()),
                desc,
                |x, y| x.cmp(y),
            ),
            SealedSort::Release => cmp_none_last(
                a.release_date.as_deref(),
                b.release_date.as_deref(),
                desc,
                |x, y| x.cmp(y),
            ),
            _ => cmp_none_last(num(a), num(b), desc, f64::total_cmp),
        };
        ord.then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.id_product.cmp(&b.id_product))
    });
}

/// Rows matching the text filter (name, set name or set code,
/// case-insensitive) and the kind; with `hide_unvalued`, only rows with an EV.
pub fn visible_rows<'a>(
    rows: &'a [SealedRow],
    filter: &str,
    kind: Option<SealedKind>,
    hide_unvalued: bool,
) -> Vec<&'a SealedRow> {
    let needle = filter.trim().to_lowercase();
    rows.iter()
        .filter(|r| kind.is_none_or(|k| r.kind == k))
        .filter(|r| !hide_unvalued || r.is_ready())
        .filter(|r| {
            needle.is_empty()
                || r.name.to_lowercase().contains(&needle)
                || r.set_name.to_lowercase().contains(&needle)
                || r.set_code.to_lowercase() == needle
        })
        .collect()
}

// ── Product detail ───────────────────────────────────────────────────────────

/// One sheet of a pack: how many cards a pack takes from it on average and
/// what each is worth.
#[derive(Debug, Clone, PartialEq)]
pub struct SheetBreakdown {
    pub name: String,
    pub foil: bool,
    pub cards: usize,
    /// Expected cards per pack from this sheet.
    pub picks: f64,
    pub per_pick: Expect,
}

/// One pack type of a product.
#[derive(Debug, Clone, PartialEq)]
pub struct PackBreakdown {
    pub pack: PackRef,
    pub name: Option<String>,
    pub count: u32,
    pub per_pack: Expect,
    /// Most valuable first.
    pub sheets: Vec<SheetBreakdown>,
}

/// The pack types of a product with their sheets (only packs whose data is
/// loaded).
pub fn pack_breakdown(
    data: &SealedData,
    contents: &ProductContents,
    params: EvParams,
) -> Vec<PackBreakdown> {
    let v = Valuer { data, params };
    contents
        .packs
        .iter()
        .filter_map(|(pack, count)| {
            let config = data.configs.get(pack)?;
            let total = config.total_weight();
            let mut picks: BTreeMap<&str, f64> = BTreeMap::new();
            for variant in &config.variants {
                for (sheet, n) in &variant.contents {
                    *picks.entry(sheet.as_str()).or_default() +=
                        variant.weight / total * f64::from(*n);
                }
            }
            let mut sheets: Vec<SheetBreakdown> = picks
                .into_iter()
                .filter_map(|(name, picks)| {
                    let sheet = config.sheets.get(name)?;
                    Some(SheetBreakdown {
                        name: name.to_string(),
                        foil: sheet.foil,
                        cards: sheet.cards.len(),
                        picks,
                        per_pick: sheet_expect(sheet, &v),
                    })
                })
                .collect();
            sheets.sort_by(|a, b| {
                (b.per_pick.ev * b.picks)
                    .total_cmp(&(a.per_pick.ev * a.picks))
                    .then_with(|| a.name.cmp(&b.name))
            });
            Some(PackBreakdown {
                pack: pack.clone(),
                name: config.name.clone(),
                count: *count,
                per_pack: pack_expect(config, &v),
                sheets,
            })
        })
        .collect()
}

/// A card and how much it adds to a product's EV.
#[derive(Debug, Clone, PartialEq)]
pub struct TopCard {
    pub uuid: String,
    pub name: String,
    pub set_code: String,
    pub number: String,
    pub rarity: Option<String>,
    pub mcm_id: Option<u64>,
    pub foil: bool,
    /// Expected copies per product.
    pub expected: f64,
    pub worth: CardWorth,
    /// `expected` × counted unit price.
    pub value: f64,
    /// Always in the product (a promo), not from a pack.
    pub fixed: bool,
}

/// The cards from packs and promos that add most to the product's EV
/// (expected copies × counted price), at most `n`; ties by unit price, then
/// name. Deck cards are not listed (their decks are shown as a whole).
pub fn top_cards(
    data: &SealedData,
    contents: &ProductContents,
    params: EvParams,
    n: usize,
) -> Vec<TopCard> {
    let v = Valuer { data, params };
    let mut expected: HashMap<(&str, bool), (f64, bool)> = HashMap::new();
    for (pack, count) in &contents.packs {
        let Some(config) = data.configs.get(pack) else {
            continue;
        };
        let total = config.total_weight();
        for variant in &config.variants {
            let share = variant.weight / total * f64::from(*count);
            for (name, picks) in &variant.contents {
                let Some(sheet) = config.sheets.get(name) else {
                    continue;
                };
                let sheet_total = sheet.total_weight();
                for (uuid, w) in &sheet.cards {
                    let e = expected.entry((uuid.as_str(), sheet.foil)).or_default();
                    e.0 += share * f64::from(*picks) * w / sheet_total;
                }
            }
        }
    }
    for (card, count) in &contents.cards {
        let e = expected.entry((card.uuid.as_str(), card.foil)).or_default();
        e.0 += f64::from(*count);
        e.1 = true;
    }
    let fixed: HashMap<&str, &FixedCard> = contents
        .cards
        .iter()
        .map(|(c, _)| (c.uuid.as_str(), c))
        .collect();
    let mut out: Vec<TopCard> = expected
        .into_iter()
        .map(|((uuid, foil), (expected, is_fixed))| {
            let card = data.cards.get(uuid);
            let worth = v.worth(card.and_then(|c| c.mcm_id), foil);
            let promo = fixed.get(uuid);
            TopCard {
                uuid: uuid.to_string(),
                name: card
                    .map(|c| c.name.clone())
                    .or_else(|| promo.map(|c| c.name.clone()))
                    .unwrap_or_default(),
                set_code: card
                    .map(|c| c.set_code.clone())
                    .or_else(|| promo.map(|c| c.set_code.clone()))
                    .unwrap_or_default(),
                number: card
                    .map(|c| c.number.clone())
                    .or_else(|| promo.map(|c| c.number.clone()))
                    .unwrap_or_default(),
                rarity: card.and_then(|c| c.rarity.clone()),
                mcm_id: card.and_then(|c| c.mcm_id),
                foil,
                expected,
                value: expected * worth.counted,
                worth,
                fixed: is_fixed,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.value
            .total_cmp(&a.value)
            .then_with(|| {
                let unit = |c: &TopCard| c.worth.unit.map_or(0.0, |u| u.eur);
                unit(b).total_cmp(&unit(a))
            })
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.uuid.cmp(&b.uuid))
    });
    out.truncate(n);
    out
}

/// A deck of a product (a bundle's land pack) with its value.
#[derive(Debug, Clone, PartialEq)]
pub struct DeckLine {
    pub key: DeckKey,
    pub count: u32,
    /// `None` when the decklist is not loaded.
    pub ev: Option<DeckEv>,
}

pub fn deck_lines(
    data: &SealedData,
    contents: &ProductContents,
    params: EvParams,
) -> Vec<DeckLine> {
    contents
        .decks
        .iter()
        .map(|(key, count)| DeckLine {
            key: key.clone(),
            count: *count,
            ev: data.deck(key).map(|d| deck_expect(d, data, params).0),
        })
        .collect()
}

/// A promo card of a product with its value.
pub fn fixed_card_worth<'a>(
    data: &'a SealedData,
    card: &FixedCard,
    params: EvParams,
) -> (Option<&'a CardRef>, CardWorth) {
    let v = Valuer { data, params };
    let found = data.cards.get(&card.uuid);
    (found, v.worth(found.and_then(|c| c.mcm_id), card.foil))
}

// ── Value spread ─────────────────────────────────────────────────────────────

/// How much one product's singles are worth, from a simulation.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueSpread {
    pub samples: usize,
    pub mean: f64,
    pub p10: f64,
    pub median: f64,
    pub p90: f64,
    /// Share of simulated products whose singles reach the sealed price.
    pub chance_at_least_sealed: Option<f64>,
}

/// SplitMix64: small, fast and the same on every machine.
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)`.
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Uniform in `0..n` (`n` > 0).
    fn below(&mut self, n: usize) -> usize {
        ((self.unit() * n as f64) as usize).min(n - 1)
    }
}

/// Weighted choice by cumulative weights.
struct Picker<T> {
    cumulative: Vec<f64>,
    items: Vec<T>,
}

impl<T: Copy> Picker<T> {
    fn new(weighted: impl IntoIterator<Item = (f64, T)>) -> Self {
        let mut cumulative = Vec::new();
        let mut items = Vec::new();
        let mut sum = 0.0;
        for (w, item) in weighted {
            sum += w;
            cumulative.push(sum);
            items.push(item);
        }
        Self { cumulative, items }
    }

    fn pick(&self, rng: &mut Rng) -> Option<T> {
        let total = *self.cumulative.last()?;
        let x = rng.unit() * total;
        let i = self
            .cumulative
            .partition_point(|c| *c <= x)
            .min(self.items.len() - 1);
        Some(self.items[i])
    }
}

/// Opens packs of one configuration: counted value per pack.
struct PackOpener {
    variants: Picker<usize>,
    /// Per variant: (sheet index, picks).
    contents: Vec<Vec<(usize, u32)>>,
    sheets: Vec<Picker<f64>>,
}

impl PackOpener {
    fn new(config: &BoosterConfig, v: &Valuer) -> Self {
        let names: Vec<&String> = config.sheets.keys().collect();
        let sheets = config
            .sheets
            .values()
            .map(|sheet| {
                Picker::new(
                    sheet
                        .cards
                        .iter()
                        .map(|(uuid, w)| (*w, v.worth(v.card_id(uuid), sheet.foil).counted)),
                )
            })
            .collect();
        let contents = config
            .variants
            .iter()
            .map(|variant| {
                variant
                    .contents
                    .iter()
                    .filter_map(|(sheet, n)| Some((names.iter().position(|s| *s == sheet)?, *n)))
                    .collect()
            })
            .collect();
        Self {
            variants: Picker::new(
                config
                    .variants
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (v.weight, i)),
            ),
            contents,
            sheets,
        }
    }

    fn open(&self, rng: &mut Rng) -> f64 {
        let Some(variant) = self.variants.pick(rng) else {
            return 0.0;
        };
        let mut total = 0.0;
        for &(sheet, n) in &self.contents[variant] {
            for _ in 0..n {
                total += self.sheets[sheet].pick(rng).unwrap_or(0.0);
            }
        }
        total
    }
}

fn quantile(sorted: &[f64], q: f64) -> f64 {
    let i = ((sorted.len() - 1) as f64 * q).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}

/// Simulates the counted singles value of one product (seeded: the same
/// inputs give the same numbers). `None` when a pack's data is missing.
pub fn value_spread(
    data: &SealedData,
    contents: &ProductContents,
    params: EvParams,
    sealed: Option<f64>,
    seed: u64,
) -> Option<ValueSpread> {
    let v = Valuer { data, params };
    let mut rng = Rng(seed);
    let mut fixed = 0.0;
    for (card, n) in &contents.cards {
        fixed += v.worth(v.card_id(&card.uuid), card.foil).counted * f64::from(*n);
    }
    for (key, n) in &contents.decks {
        if let Some(deck) = data.deck(key) {
            fixed += deck_expect(deck, data, params).1.ev * f64::from(*n);
        }
    }
    let mut packs: Vec<(Vec<f64>, u32)> = Vec::new();
    for (pack, n) in &contents.packs {
        let opener = PackOpener::new(data.configs.get(pack)?, &v);
        let opened = (0..PACK_SAMPLES).map(|_| opener.open(&mut rng)).collect();
        packs.push((opened, *n));
    }
    let mut values: Vec<f64> = (0..PRODUCT_SAMPLES)
        .map(|_| {
            let mut total = fixed;
            for (opened, n) in &packs {
                for _ in 0..*n {
                    total += opened[rng.below(opened.len())];
                }
            }
            total
        })
        .collect();
    values.sort_by(f64::total_cmp);
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    Some(ValueSpread {
        samples: values.len(),
        mean,
        p10: quantile(&values, 0.1),
        median: quantile(&values, 0.5),
        p90: quantile(&values, 0.9),
        chance_at_least_sealed: sealed
            .filter(|s| *s > 0.0)
            .map(|s| values.iter().filter(|&&x| x >= s).count() as f64 / values.len() as f64),
    })
}

#[cfg(test)]
#[path = "sealed_ev_tests.rs"]
mod tests;
