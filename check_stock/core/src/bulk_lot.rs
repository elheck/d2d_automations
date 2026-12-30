//! Bulk lot builder — which inventory copies go into a lot such as
//! "100 commons", "100 non-basic lands" or "100 tokens".
//!
//! Pure logic: no egui, no database, no network. The screen feeds it the
//! loaded inventory CSV rows (as [`Candidate`]s), the user's [`LotSpec`], and
//! gets back the picks, a summary and a filter funnel that explains a
//! shortfall.
//!
//! Selection, in order:
//! 1. **Guaranteed hits** (optional): copies worth at least the hit
//!    threshold (and at most the hit limit, if there is one), cheapest first
//!    in every order, so the promise costs as little as possible.
//! 2. **Filler**: copies at or below the price cap, in the chosen
//!    [`LotOrder`].
//!
//! Both respect the per-name limit ("no repeats" = one copy per card name,
//! across printings) and never take more copies than a row has left after
//! the copies already promised to other lots. Both also respect the optional
//! limit on the current Cardmarket price ([`LotSpec::max_market_price`]),
//! which the caller fills in ([`Candidate::market_price`]).
//!
//! A lot may also hold copies that were never in the inventory
//! ([`LotSpec::unlisted`]): those are only counted, and the builder fills the
//! rest of the lot ([`LotSpec::stock_size`]) from the stock.

use crate::bin_consolidation::{bin_distance, split_location};
use crate::card_matching::MatchedCard;
use crate::formatters::format_update_stock_csv;
use crate::inventory_db::{card_variant_key, purchase_lot_of, PendingRemoval, UnlistedCopies};
use crate::models::{canonical_condition, Card};
use chrono::NaiveDate;
use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Lot size offered by default.
pub const DEFAULT_LOT_SIZE: usize = 100;
/// Largest lot the builder offers (one picking session).
pub const MAX_LOT_SIZE: usize = 1000;
/// Purchase lot id of stock that belongs to no purchase.
pub const NO_PURCHASE_LOT: &str = "L0";

/// Card rarity as far as lots care: the four booster rarities and the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Rarity {
    Common,
    Uncommon,
    Rare,
    Mythic,
    /// Tokens, basic lands (Cardmarket rarity "Land"), specials, timeshifted…
    Other,
}

impl Rarity {
    pub const ALL: [Rarity; 5] = [
        Rarity::Common,
        Rarity::Uncommon,
        Rarity::Rare,
        Rarity::Mythic,
        Rarity::Other,
    ];

    /// Parses Cardmarket's rarity column (`"Common"`, `"Mythic"`, …).
    pub fn parse(s: &str) -> Self {
        match s.trim().to_lowercase().as_str() {
            "common" | "c" => Rarity::Common,
            "uncommon" | "u" => Rarity::Uncommon,
            "rare" | "r" => Rarity::Rare,
            "mythic" | "mythic rare" | "m" => Rarity::Mythic,
            _ => Rarity::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Rarity::Common => "Common",
            Rarity::Uncommon => "Uncommon",
            Rarity::Rare => "Rare",
            Rarity::Mythic => "Mythic",
            Rarity::Other => "Other",
        }
    }
}

/// Card type a lot is restricted to. Anything but [`CardType::Any`] and
/// [`CardType::Token`] needs the card's type line, which the Cardmarket export
/// does not carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardType {
    Any,
    NonBasicLand,
    Creature,
    InstantSorcery,
    Artifact,
    Enchantment,
    Planeswalker,
    NonLand,
    /// Real tokens only (see [`is_token`]); told from the export itself.
    Token,
}

impl CardType {
    pub const ALL: [CardType; 9] = [
        CardType::Any,
        CardType::NonBasicLand,
        CardType::Creature,
        CardType::InstantSorcery,
        CardType::Artifact,
        CardType::Enchantment,
        CardType::Planeswalker,
        CardType::NonLand,
        CardType::Token,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CardType::Any => "Any type",
            CardType::NonBasicLand => "Non-basic lands",
            CardType::Creature => "Creatures",
            CardType::InstantSorcery => "Instants & sorceries",
            CardType::Artifact => "Artifacts",
            CardType::Enchantment => "Enchantments",
            CardType::Planeswalker => "Planeswalkers",
            CardType::NonLand => "Non-land cards",
            CardType::Token => "Tokens",
        }
    }

    /// Whether matching needs the card's type line.
    pub fn needs_type_line(self) -> bool {
        !matches!(self, CardType::Any | CardType::Token)
    }

    /// Whether the rarity filter applies. Cardmarket gives tokens a rarity of
    /// their own, so the chosen rarities would leave none of them.
    pub fn uses_rarity(self) -> bool {
        self != CardType::Token
    }

    /// Whether a front-face type line (`"Artifact Creature — Golem"`) fits.
    /// Only the card types before the dash count, never subtypes.
    pub fn matches(self, front_type: &str) -> bool {
        let has = |t: &str| has_type(front_type, t);
        match self {
            CardType::Any => true,
            CardType::NonBasicLand => has("Land") && !has("Basic"),
            CardType::Creature => has("Creature"),
            CardType::InstantSorcery => has("Instant") || has("Sorcery"),
            CardType::Artifact => has("Artifact"),
            CardType::Enchantment => has("Enchantment"),
            CardType::Planeswalker => has("Planeswalker"),
            CardType::NonLand => !has("Land"),
            CardType::Token => has("Token"),
        }
    }
}

/// Which finishes may go into the lot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoilFilter {
    NonFoil,
    FoilOnly,
    Any,
}

impl FoilFilter {
    pub const ALL: [FoilFilter; 3] = [FoilFilter::NonFoil, FoilFilter::FoilOnly, FoilFilter::Any];

    pub fn label(self) -> &'static str {
        match self {
            FoilFilter::NonFoil => "Non-foil only",
            FoilFilter::FoilOnly => "Foil only",
            FoilFilter::Any => "Foil and non-foil",
        }
    }

    fn allows(self, is_foil: bool) -> bool {
        match self {
            FoilFilter::NonFoil => !is_foil,
            FoilFilter::FoilOnly => is_foil,
            FoilFilter::Any => true,
        }
    }
}

/// Which matching cards are taken first. Cards equal by the chosen order
/// are drawn in a random order (fixed per [`LotSpec::seed`]), never by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LotOrder {
    /// From as few neighbouring bins as possible — the quickest lot to pick.
    Nearby,
    /// Longest in stock first, then cheapest — clears dead stock.
    OldestFirst,
    /// Cheapest first, then longest in stock.
    CheapestFirst,
    /// Shuffled.
    Random,
}

impl LotOrder {
    pub const ALL: [LotOrder; 4] = [
        LotOrder::Nearby,
        LotOrder::OldestFirst,
        LotOrder::CheapestFirst,
        LotOrder::Random,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LotOrder::Nearby => "Closest together",
            LotOrder::OldestFirst => "Oldest first",
            LotOrder::CheapestFirst => "Cheapest first",
            LotOrder::Random => "Random",
        }
    }
}

/// Conditions in Cardmarket order, best first (canonical short codes).
pub const CONDITIONS: [&str; 6] = ["NM", "EX", "GD", "LP", "PL", "PO"];

/// What the user asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct LotSpec {
    /// Copies in the lot, unlisted ones included.
    pub size: usize,
    /// Copies that were never in the inventory, per purchase lot; the stock
    /// fills only the rest.
    pub unlisted: Vec<UnlistedCopies>,
    /// Only stock from these purchase lots (`L13`); empty = any.
    /// [`NO_PURCHASE_LOT`] stands for all stock without a purchase lot.
    pub purchase_lots: BTreeSet<String>,
    /// Not used by a card type without [`CardType::uses_rarity`].
    pub rarities: BTreeSet<Rarity>,
    pub card_type: CardType,
    /// Leave out basic lands (recognised by name, or by type line when known).
    pub exclude_basic_lands: bool,
    pub foil: FoilFilter,
    /// Canonical conditions (`"PL"`) not allowed in the lot.
    pub excluded_conditions: BTreeSet<String>,
    /// Languages (as in the CSV) not allowed in the lot.
    pub excluded_languages: BTreeSet<String>,
    /// Filler copies cost at most this much each, in EUR.
    pub max_price: f64,
    /// Skip cards whose current Cardmarket price is above this, in EUR;
    /// `None` = no check. Cards without a known price stay in.
    pub max_market_price: Option<f64>,
    /// Filler and hits must have been listed at least this many days.
    pub min_age_days: i64,
    /// Copies allowed per card name (1 = no repeats).
    pub max_copies_per_name: i64,
    /// Guaranteed copies worth at least `hit_min_price` each.
    pub hits: usize,
    pub hit_min_price: f64,
    /// Hits cost at most this much each, in EUR; `None` = no limit.
    pub hit_max_price: Option<f64>,
    pub order: LotOrder,
    /// Seed for the random draw among equally good cards (and for
    /// [`LotOrder::Random`]); a new seed gives a different mix. For
    /// [`LotOrder::Nearby`], seed 1 gathers the lot at the most compact
    /// stretch of bins and the next seeds at the next similarly compact ones.
    pub seed: u64,
}

impl Default for LotSpec {
    fn default() -> Self {
        Self {
            size: DEFAULT_LOT_SIZE,
            unlisted: Vec::new(),
            purchase_lots: BTreeSet::new(),
            rarities: BTreeSet::from([Rarity::Common]),
            card_type: CardType::Any,
            exclude_basic_lands: true,
            foil: FoilFilter::NonFoil,
            excluded_conditions: BTreeSet::new(),
            excluded_languages: BTreeSet::new(),
            max_price: 0.25,
            max_market_price: None,
            min_age_days: 90,
            max_copies_per_name: 1,
            hits: 0,
            hit_min_price: 0.50,
            hit_max_price: None,
            order: LotOrder::Nearby,
            seed: 1,
        }
    }
}

impl LotSpec {
    /// Copies that were never in the inventory.
    pub fn unlisted_copies(&self) -> usize {
        self.unlisted
            .iter()
            .map(|u| usize::try_from(u.copies).unwrap_or(0))
            .fold(0, usize::saturating_add)
    }

    /// Copies the stock has to fill: the lot minus its unlisted copies.
    pub fn stock_size(&self) -> usize {
        self.size.saturating_sub(self.unlisted_copies())
    }

    /// Whether a card listed at `price` counts as a hit.
    fn is_hit_price(&self, price: f64) -> bool {
        price + 1e-9 >= self.hit_min_price
            && self.hit_max_price.is_none_or(|max| price <= max + 1e-9)
    }
}

/// One-click starting points for common lots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Commons,
    Uncommons,
    NonBasicLands,
    Tokens,
}

impl Preset {
    pub const ALL: [Preset; 4] = [
        Preset::Commons,
        Preset::Uncommons,
        Preset::NonBasicLands,
        Preset::Tokens,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Preset::Commons => "100 commons",
            Preset::Uncommons => "50 uncommons",
            Preset::NonBasicLands => "100 non-basic lands",
            Preset::Tokens => "100 tokens",
        }
    }

    /// Sets what defines the lot; leaves condition, language, finish, age and
    /// order as the user chose them.
    pub fn apply(self, spec: &mut LotSpec) {
        spec.exclude_basic_lands = true;
        spec.max_copies_per_name = 1;
        match self {
            Preset::Commons => {
                spec.size = 100;
                spec.rarities = BTreeSet::from([Rarity::Common]);
                spec.card_type = CardType::Any;
                spec.max_price = 0.25;
            }
            Preset::Uncommons => {
                spec.size = 50;
                spec.rarities = BTreeSet::from([Rarity::Uncommon]);
                spec.card_type = CardType::Any;
                spec.max_price = 0.30;
            }
            Preset::NonBasicLands => {
                spec.size = 100;
                spec.rarities = BTreeSet::from([
                    Rarity::Common,
                    Rarity::Uncommon,
                    Rarity::Rare,
                    Rarity::Mythic,
                ]);
                spec.card_type = CardType::NonBasicLand;
                spec.max_price = 0.25;
            }
            // The rarities stay: they do not apply to tokens.
            Preset::Tokens => {
                spec.size = 100;
                spec.card_type = CardType::Token;
                spec.max_price = 0.25;
            }
        }
    }
}

/// An inventory CSV row that could go into a lot.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    /// Index of the row in the loaded CSV.
    pub source: usize,
    /// Article key of the variant (see [`card_variant_key`]).
    pub variant: String,
    pub name: String,
    /// Name used for the repeat limit (see [`name_key`]).
    pub name_key: String,
    pub set_name: String,
    pub set_code: String,
    pub cn: String,
    pub rarity: Rarity,
    /// A real token (see [`is_token`]).
    pub is_token: bool,
    /// Canonical condition (`"NM"`).
    pub condition: String,
    pub language: String,
    pub is_foil: bool,
    /// Listed unit price, in EUR.
    pub price: f64,
    /// Current Cardmarket price of this finish, in EUR; `None` when unknown.
    pub market_price: Option<f64>,
    /// Days since listing (or first import); `None` when unknown.
    pub age_days: Option<i64>,
    /// Copies free for a new lot.
    pub available: i64,
    /// Copies already promised to lots no sync has seen leave yet.
    pub reserved: i64,
    pub location: String,
    /// Purchase lot (`"L12"`), `""` when the location names none.
    pub purchase_lot: String,
    /// Front-face type line, once looked up.
    pub front_type: Option<String>,
}

impl Candidate {
    /// Purchase lot id, [`NO_PURCHASE_LOT`] also for a location without one.
    pub fn purchase_lot_id(&self) -> &str {
        if self.purchase_lot.is_empty() {
            NO_PURCHASE_LOT
        } else {
            &self.purchase_lot
        }
    }

    /// Basic land, by name or — when known — by type line.
    pub fn is_basic_land(&self) -> bool {
        is_basic_land_name(&self.name)
            || self
                .front_type
                .as_deref()
                .is_some_and(|t| has_type(t, "Basic") && has_type(t, "Land"))
    }
}

/// Whether a type line names `t` among its super/card types (before the
/// dash), so subtypes never match.
fn has_type(front_type: &str, t: &str) -> bool {
    front_type
        .split('—')
        .next()
        .unwrap_or("")
        .split_whitespace()
        .any(|w| w.eq_ignore_ascii_case(t))
}

/// Whether a row is a real token. Cardmarket's rarity "Token" also covers
/// emblems, helper cards ("The Monarch") and game pieces of special products,
/// so the name has to say "Token" too (`"Food Token // Clue Token"`).
pub fn is_token(rarity: &str, name: &str) -> bool {
    rarity.trim().eq_ignore_ascii_case("token")
        && name
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word.eq_ignore_ascii_case("token"))
}

/// `name` without the version number Cardmarket appends when a set has a card
/// in several artworks (`"Plains (V.2)"` → `"Plains"`).
fn without_version(name: &str) -> &str {
    let name = name.trim();
    let base = name.rsplit_once(" (").and_then(|(base, tag)| {
        let number = tag.strip_prefix(['V', 'v'])?.strip_prefix('.')?;
        let number = number.strip_suffix(')')?;
        (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())).then_some(base)
    });
    base.unwrap_or(name).trim_end()
}

/// Basic land names, including Wastes and the snow-covered versions.
pub fn is_basic_land_name(name: &str) -> bool {
    let front = without_version(name.split(" // ").next().unwrap_or(name));
    let base = front.strip_prefix("Snow-Covered ").unwrap_or(front).trim();
    ["Plains", "Island", "Swamp", "Mountain", "Forest", "Wastes"]
        .iter()
        .any(|b| b.eq_ignore_ascii_case(base))
}

/// Key for the "no repeats" rule: printings and artworks (`"(V.2)"`) of one
/// card share it.
pub fn name_key(name: &str) -> String {
    without_version(name)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn parse_price(price: &str) -> Option<f64> {
    price
        .trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|p| p.is_finite() && *p >= 0.0)
}

fn parse_day(s: &str) -> Option<NaiveDate> {
    let day = s.trim().get(..10)?;
    NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()
}

/// Turns inventory CSV rows into lot candidates.
///
/// Rows without stock or a readable price are skipped. Age comes from the
/// row's `listedAt`, else from `listing_dates` (the database's first-seen
/// date per variant, keyed by article key). Copies promised to lots awaiting
/// a sync (`pending`) are taken out, matching the same location first.
pub fn build_candidates(
    cards: &[Card],
    category: &str,
    listing_dates: &HashMap<String, String>,
    pending: &[PendingRemoval],
    today: NaiveDate,
) -> Vec<Candidate> {
    let mut candidates: Vec<Candidate> = cards
        .iter()
        .enumerate()
        .filter_map(|(source, card)| {
            let quantity: i64 = card.quantity.trim().parse().ok().filter(|q| *q > 0)?;
            let price = parse_price(&card.price)?;
            let variant = card_variant_key(card, category);
            let listed = parse_day(&card.listed_at)
                .or_else(|| listing_dates.get(&variant).and_then(|d| parse_day(d)));
            let location = card.location.as_deref().unwrap_or("").trim().to_string();
            Some(Candidate {
                source,
                name: card.name.trim().to_string(),
                name_key: name_key(&card.name),
                set_name: card.set.clone(),
                set_code: card.set_code.clone(),
                cn: card.cn.clone(),
                rarity: Rarity::parse(&card.rarity),
                is_token: is_token(&card.rarity, &card.name),
                condition: canonical_condition(&card.condition),
                language: card.language.trim().to_string(),
                is_foil: card.is_foil_card(),
                price,
                market_price: None,
                age_days: listed.map(|d| (today - d).num_days().max(0)),
                available: quantity,
                reserved: 0,
                purchase_lot: purchase_lot_of(&location).unwrap_or("").to_string(),
                location,
                front_type: None,
                variant,
            })
        })
        .collect();
    reserve_pending(&mut candidates, pending);
    candidates
}

/// Takes copies promised to lots awaiting a sync out of the candidates: from
/// the row at the recorded location first, then from any row of the variant.
fn reserve_pending(candidates: &mut [Candidate], pending: &[PendingRemoval]) {
    for removal in pending {
        let mut left = removal.pending;
        for same_location in [true, false] {
            for c in candidates.iter_mut() {
                if left == 0 {
                    break;
                }
                if c.variant != removal.variant || (same_location && c.location != removal.location)
                {
                    continue;
                }
                let take = left.min(c.available);
                c.available -= take;
                c.reserved += take;
                left -= take;
            }
        }
    }
}

// ── Matching ────────────────────────────────────────────────────────────────

fn passes_rarity(c: &Candidate, spec: &LotSpec) -> bool {
    !spec.card_type.uses_rarity() || spec.rarities.contains(&c.rarity)
}

/// Type filter plus the basic-land rule. A card whose type line is needed but
/// unknown does not pass.
fn passes_type(c: &Candidate, spec: &LotSpec) -> bool {
    if spec.card_type == CardType::Token {
        return c.is_token;
    }
    if spec.exclude_basic_lands && c.is_basic_land() {
        return false;
    }
    if !spec.card_type.needs_type_line() {
        return true;
    }
    c.front_type
        .as_deref()
        .is_some_and(|t| spec.card_type.matches(t))
}

fn passes_finish(c: &Candidate, spec: &LotSpec) -> bool {
    spec.foil.allows(c.is_foil)
        && !spec.excluded_conditions.contains(&c.condition)
        && !spec.excluded_languages.contains(&c.language)
}

fn passes_age(c: &Candidate, spec: &LotSpec) -> bool {
    spec.min_age_days <= 0 || c.age_days.is_some_and(|a| a >= spec.min_age_days)
}

fn passes_lot(c: &Candidate, spec: &LotSpec) -> bool {
    spec.purchase_lots.is_empty() || spec.purchase_lots.contains(c.purchase_lot_id())
}

/// The optional limit on the current Cardmarket price; a card without a known
/// price passes.
fn passes_market(c: &Candidate, spec: &LotSpec) -> bool {
    match (spec.max_market_price, c.market_price) {
        (Some(max), Some(price)) => price <= max + 1e-9,
        _ => true,
    }
}

/// Every filter except the listed price.
fn base_match(c: &Candidate, spec: &LotSpec) -> bool {
    c.available > 0
        && passes_lot(c, spec)
        && passes_rarity(c, spec)
        && passes_type(c, spec)
        && passes_finish(c, spec)
        && passes_age(c, spec)
        && passes_market(c, spec)
}

fn is_filler(c: &Candidate, spec: &LotSpec) -> bool {
    base_match(c, spec) && c.price <= spec.max_price + 1e-9
}

fn is_hit(c: &Candidate, spec: &LotSpec) -> bool {
    base_match(c, spec) && spec.is_hit_price(c.price)
}

/// Candidates whose type line the current filters need but nobody has
/// looked up yet — one index per printing (set code + collector number).
/// Only candidates that pass every other filter are listed, which keeps the
/// lookup small.
pub fn type_lookups_needed(candidates: &[Candidate], spec: &LotSpec) -> Vec<usize> {
    if !spec.card_type.needs_type_line() {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            c.front_type.is_none()
                && c.available > 0
                && !c.set_code.trim().is_empty()
                && !c.cn.trim().is_empty()
                && passes_lot(c, spec)
                && passes_rarity(c, spec)
                && !(spec.exclude_basic_lands && is_basic_land_name(&c.name))
                && passes_finish(c, spec)
                && passes_age(c, spec)
                && passes_market(c, spec)
                && (c.price <= spec.max_price + 1e-9
                    || (spec.hits > 0 && spec.is_hit_price(c.price)))
        })
        .filter_map(|(i, c)| {
            let key = (c.set_code.trim().to_lowercase(), c.cn.trim().to_string());
            seen.insert(key).then_some(i)
        })
        .collect()
}

// ── Funnel ──────────────────────────────────────────────────────────────────

/// Copies left after one filter.
#[derive(Debug, Clone, PartialEq)]
pub struct FunnelStep {
    pub label: String,
    pub copies: i64,
}

/// How many copies survive each filter in turn — tells the user which one to
/// loosen when the lot comes up short.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Funnel {
    pub steps: Vec<FunnelStep>,
    /// Copies set aside for lots awaiting a sync.
    pub reserved: i64,
    /// Copies of the requested rarity whose type line is still unknown.
    pub types_unknown: i64,
    /// Copies the check of the Cardmarket price kept only because their price
    /// is unknown.
    pub market_unknown: i64,
    /// Copies eligible as guaranteed hits.
    pub hit_pool: i64,
}

/// Number of a purchase lot id (`L13` → 13) for sorting; others last.
fn lot_number(lot: &str) -> u64 {
    lot.get(1..)
        .and_then(|n| n.parse().ok())
        .unwrap_or(u64::MAX)
}

impl Funnel {
    /// The first filter that leaves fewer than `needed` copies (pass
    /// [`filler_needed`]: the filters are the filler's, hits come on top).
    pub fn bottleneck(&self, needed: usize) -> Option<&FunnelStep> {
        self.steps.iter().find(|s| s.copies < needed as i64)
    }
}

/// Copies the filler has to bring: the stock's share of the lot minus the
/// guaranteed hits among `picks`.
pub fn filler_needed(spec: &LotSpec, picks: &[LotPick]) -> usize {
    let hits: i64 = picks.iter().filter(|p| p.hit).map(|p| p.copies).sum();
    // A pile taken as hit and as filler counts all its copies as hits.
    let hits = usize::try_from(hits).unwrap_or(0).min(spec.hits);
    spec.stock_size().saturating_sub(hits)
}

pub fn funnel(candidates: &[Candidate], spec: &LotSpec) -> Funnel {
    let in_stock: Vec<&Candidate> = candidates.iter().filter(|c| c.available > 0).collect();
    let sum = |cs: &[&Candidate]| cs.iter().map(|c| c.available).sum::<i64>();
    let mut steps = vec![FunnelStep {
        label: "In stock".to_string(),
        copies: sum(&in_stock),
    }];
    let mut push = |label: String, cs: &[&Candidate]| {
        steps.push(FunnelStep {
            label,
            copies: sum(cs),
        })
    };

    let in_lots: Vec<&Candidate> = in_stock
        .into_iter()
        .filter(|c| passes_lot(c, spec))
        .collect();
    if !spec.purchase_lots.is_empty() {
        let mut lots: Vec<&String> = spec.purchase_lots.iter().collect();
        lots.sort_by_key(|l| (lot_number(l), *l));
        push(
            format!(
                "From purchase lot{} {}",
                if lots.len() == 1 { "" } else { "s" },
                lots.iter()
                    .map(|l| l.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            &in_lots,
        );
    }

    let rarity: Vec<&Candidate> = in_lots
        .into_iter()
        .filter(|c| passes_rarity(c, spec))
        .collect();
    let rarity_labels: Vec<&str> = Rarity::ALL
        .iter()
        .filter(|r| spec.rarities.contains(r))
        .map(|r| r.label())
        .collect();
    if spec.card_type.uses_rarity() {
        push(
            if rarity_labels.is_empty() {
                "Rarity (none selected)".to_string()
            } else {
                rarity_labels.join(", ")
            },
            &rarity,
        );
    }

    let types_unknown = if spec.card_type.needs_type_line() {
        rarity
            .iter()
            .filter(|c| c.front_type.is_none())
            .map(|c| c.available)
            .sum()
    } else {
        0
    };
    let typed: Vec<&Candidate> = rarity
        .into_iter()
        .filter(|c| passes_type(c, spec))
        .collect();
    if spec.card_type != CardType::Any || spec.exclude_basic_lands {
        let label = match (spec.card_type, spec.exclude_basic_lands) {
            (CardType::Any, _) => "Basic lands excluded".to_string(),
            (t, _) => t.label().to_string(),
        };
        push(label, &typed);
    }

    let finish: Vec<&Candidate> = typed
        .into_iter()
        .filter(|c| passes_finish(c, spec))
        .collect();
    push(
        format!("{}, condition & language", spec.foil.label()),
        &finish,
    );

    let aged: Vec<&Candidate> = finish.into_iter().filter(|c| passes_age(c, spec)).collect();
    if spec.min_age_days > 0 {
        push(format!("Listed ≥ {} days", spec.min_age_days), &aged);
    }

    let checked: Vec<&Candidate> = aged
        .into_iter()
        .filter(|c| passes_market(c, spec))
        .collect();
    let mut market_unknown = 0;
    if let Some(max) = spec.max_market_price {
        push(format!("Cardmarket price ≤ €{max:.2}"), &checked);
        market_unknown = checked
            .iter()
            .filter(|c| c.market_price.is_none())
            .map(|c| c.available)
            .sum();
    }
    let hit_pool = if spec.hits > 0 {
        checked
            .iter()
            .filter(|c| spec.is_hit_price(c.price))
            .map(|c| c.available)
            .sum()
    } else {
        0
    };

    let cheap: Vec<&Candidate> = checked
        .into_iter()
        .filter(|c| c.price <= spec.max_price + 1e-9)
        .collect();
    push(format!("≤ €{:.2} per card", spec.max_price), &cheap);

    let mut per_name: HashMap<&str, i64> = HashMap::new();
    for c in &cheap {
        *per_name.entry(c.name_key.as_str()).or_insert(0) += c.available;
    }
    let limit = spec.max_copies_per_name.max(1);
    steps.push(FunnelStep {
        label: if limit == 1 {
            "No repeated card names".to_string()
        } else {
            format!("≤ {limit} copies per card name")
        },
        copies: per_name.values().map(|n| (*n).min(limit)).sum(),
    });

    Funnel {
        steps,
        reserved: candidates.iter().map(|c| c.reserved).sum(),
        types_unknown,
        market_unknown,
        hit_pool,
    }
}

// ── Selection ───────────────────────────────────────────────────────────────

/// Copies of one candidate in the lot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LotPick {
    /// Index into the candidate list.
    pub candidate: usize,
    pub copies: i64,
    /// Chosen as a guaranteed hit (replaced by a hit when swapped out).
    pub hit: bool,
}

/// Picks a lot from scratch.
pub fn build_lot(candidates: &[Candidate], spec: &LotSpec) -> Vec<LotPick> {
    top_up(candidates, spec, &[], &HashSet::new())
}

/// New picks that bring `existing` back up to the spec (missing hits first,
/// then filler), never using a candidate in `excluded` — the rows the user
/// could not find or did not want. Returns only the additions, one per
/// candidate; one that is already in `existing` gives more copies only when
/// no other card fits.
pub fn top_up(
    candidates: &[Candidate],
    spec: &LotSpec,
    existing: &[LotPick],
    excluded: &HashSet<usize>,
) -> Vec<LotPick> {
    let mut used: HashMap<usize, i64> = HashMap::new();
    let mut per_name: HashMap<&str, i64> = HashMap::new();
    let mut total = 0;
    let mut hits = 0;
    for p in existing {
        *used.entry(p.candidate).or_insert(0) += p.copies;
        if let Some(c) = candidates.get(p.candidate) {
            *per_name.entry(c.name_key.as_str()).or_insert(0) += p.copies;
        }
        total += p.copies;
        if p.hit {
            hits += p.copies;
        }
    }

    let size = spec.stock_size() as i64;
    if size == 0 {
        return Vec::new();
    }
    let limit = spec.max_copies_per_name.max(1);
    let in_lot: HashSet<usize> = existing.iter().map(|p| p.candidate).collect();
    let mut added = Vec::new();
    let mut take = |mut pool: Vec<usize>, wanted: i64, hit: bool, added: &mut Vec<LotPick>| {
        // Stable: the pool's order stays within both halves.
        pool.sort_by_key(|i| in_lot.contains(i));
        let mut left = wanted;
        for i in pool {
            if left <= 0 {
                break;
            }
            let c = &candidates[i];
            let free = c.available - used.get(&i).copied().unwrap_or(0);
            let name_left = limit - per_name.get(c.name_key.as_str()).copied().unwrap_or(0);
            let n = free.min(name_left).min(left);
            if n <= 0 {
                continue;
            }
            *used.entry(i).or_insert(0) += n;
            *per_name.entry(c.name_key.as_str()).or_insert(0) += n;
            match added.iter_mut().find(|p| p.candidate == i) {
                // Chosen as a hit already: the filler copies join it.
                Some(pick) => pick.copies += n,
                None => added.push(LotPick {
                    candidate: i,
                    copies: n,
                    hit,
                }),
            }
            left -= n;
        }
        wanted - left
    };

    // "Closest together": every candidate's walking distance to where the lot
    // is gathered — the existing picks' bins when topping up, else a compact
    // stretch of bins that can fill the lot on its own.
    let distance = (spec.order == LotOrder::Nearby).then(|| {
        let anchors: Vec<String> = if existing.is_empty() {
            let filler: Vec<usize> = (0..candidates.len())
                .filter(|i| !excluded.contains(i) && is_filler(&candidates[*i], spec))
                .collect();
            let need = (size - (spec.hits as i64).min(size)).max(1);
            compact_window(candidates, &filler, need, limit, spec.seed)
        } else {
            let bins: BTreeSet<String> = existing
                .iter()
                .filter_map(|p| candidates.get(p.candidate).and_then(bin_of))
                .collect();
            bins.into_iter().collect()
        };
        distances_to(candidates, &anchors)
    });

    let wanted_hits = (spec.hits as i64).min(size) - hits;
    if wanted_hits > 0 {
        let pool = hit_pool(candidates, spec, excluded, distance.as_deref());
        total += take(pool, wanted_hits.min(size - total), true, &mut added);
    }
    if total < size {
        let pool = filler_pool(candidates, spec, excluded, distance.as_deref());
        take(pool, size - total, false, &mut added);
    }
    added
}

/// Hit candidates: cheapest first in every order (keeps the promise as cheap
/// as possible), then nearest for a lot gathered by location, then longest in
/// stock.
fn hit_pool(
    candidates: &[Candidate],
    spec: &LotSpec,
    excluded: &HashSet<usize>,
    distance: Option<&[i64]>,
) -> Vec<usize> {
    let mut pool: Vec<usize> = (0..candidates.len())
        .filter(|i| !excluded.contains(i) && is_hit(&candidates[*i], spec))
        .collect();
    pool.sort_by(|&i, &j| {
        let (a, b) = (&candidates[i], &candidates[j]);
        a.price
            .total_cmp(&b.price)
            .then_with(|| distance.map_or(Ordering::Equal, |d| d[i].cmp(&d[j])))
            .then_with(|| older_first(a, b))
            .then_with(|| random_tie(spec.seed, a, b))
    });
    pool
}

fn filler_pool(
    candidates: &[Candidate],
    spec: &LotSpec,
    excluded: &HashSet<usize>,
    distance: Option<&[i64]>,
) -> Vec<usize> {
    let mut pool: Vec<usize> = (0..candidates.len())
        .filter(|i| !excluded.contains(i) && is_filler(&candidates[*i], spec))
        .collect();
    match (spec.order, distance) {
        (LotOrder::Nearby, Some(d)) => {
            // Nearest bins first, each walked in shelf order.
            let mut keyed: Vec<(i64, LocationKey, u64, usize)> = pool
                .iter()
                .map(|&i| {
                    let c = &candidates[i];
                    (
                        d[i],
                        location_sort_key(&c.location),
                        tie_key(spec.seed, c),
                        i,
                    )
                })
                .collect();
            keyed.sort();
            pool = keyed.into_iter().map(|(.., i)| i).collect();
        }
        (LotOrder::OldestFirst | LotOrder::Nearby, _) => pool.sort_by(|&a, &b| {
            let (a, b) = (&candidates[a], &candidates[b]);
            older_first(a, b)
                .then_with(|| a.price.total_cmp(&b.price))
                .then_with(|| random_tie(spec.seed, a, b))
        }),
        (LotOrder::CheapestFirst, _) => pool.sort_by(|&a, &b| {
            let (a, b) = (&candidates[a], &candidates[b]);
            a.price
                .total_cmp(&b.price)
                .then_with(|| older_first(a, b))
                .then_with(|| random_tie(spec.seed, a, b))
        }),
        (LotOrder::Random, _) => shuffle(&mut pool, spec.seed),
    }
    pool
}

/// Longest in stock first; unknown ages last.
fn older_first(a: &Candidate, b: &Candidate) -> Ordering {
    Reverse(a.age_days.unwrap_or(-1)).cmp(&Reverse(b.age_days.unwrap_or(-1)))
}

/// Order among otherwise equal cards: random but fixed per seed. Ordering by
/// name here would fill a lot of identical commons with cards starting "A".
fn random_tie(seed: u64, a: &Candidate, b: &Candidate) -> Ordering {
    tie_key(seed, a)
        .cmp(&tie_key(seed, b))
        .then_with(|| a.source.cmp(&b.source))
}

fn tie_key(seed: u64, c: &Candidate) -> u64 {
    splitmix(seed ^ (c.source as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15))
}

fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The bin a candidate sits in (`A-0-0-12` of `A-0-0-12-L15-R`), if its
/// location has one.
fn bin_of(c: &Candidate) -> Option<String> {
    split_location(&c.location).map(|(bin, _)| bin)
}

/// Walking distance from every candidate to the nearest anchor bin
/// (weighted aisle/shelf/row/column steps, as in bin consolidation).
/// Candidates without a bin are farthest; with no anchors, all are equal.
fn distances_to(candidates: &[Candidate], anchors: &[String]) -> Vec<i64> {
    let mut per_bin: HashMap<String, i64> = HashMap::new();
    candidates
        .iter()
        .map(|c| match bin_of(c) {
            None => i64::MAX,
            Some(_) if anchors.is_empty() => 0,
            Some(bin) => *per_bin.entry(bin).or_insert_with_key(|bin| {
                anchors
                    .iter()
                    .map(|a| bin_distance(bin, a))
                    .min()
                    .unwrap_or(0)
            }),
        })
        .collect()
}

/// A run of neighbouring bins (in shelf order) that can fill the lot; bins are
/// numbered in shelf order. Ordered by compactness: the shortest walk from its
/// first to its last bin, then the fewest bins, then shelf order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Window {
    span: i64,
    bins: usize,
    first: usize,
    last: usize,
}

impl Window {
    /// Whether this one is about as quick to pick as `best`: at most twice the
    /// walk and the bins, with a little room when `best` is a single bin.
    fn is_similar_to(self, best: Window) -> bool {
        self.span <= 2 * best.span + 2 && self.bins <= 2 * best.bins + 1
    }

    fn overlaps(self, other: Window) -> bool {
        self.first <= other.last && other.first <= self.last
    }
}

/// The bins of a compact stretch whose cards in `pool` can fill `need` copies
/// on their own, honouring the per-name limit: seed 1 gives the most compact
/// one, each next seed the next similarly compact one that shares no bin with
/// those before it, and then from the start again. Every bin when even all of
/// them fall short.
fn compact_window(
    candidates: &[Candidate],
    pool: &[usize],
    need: i64,
    limit: i64,
    seed: u64,
) -> Vec<String> {
    let mut by_bin: HashMap<String, Vec<usize>> = HashMap::new();
    for &i in pool {
        if let Some(bin) = bin_of(&candidates[i]) {
            by_bin.entry(bin).or_default().push(i);
        }
    }
    let mut bins: Vec<(String, Vec<usize>)> = by_bin.into_iter().collect();
    bins.sort_by_cached_key(|(bin, _)| location_sort_key(bin));

    let mut windows = filling_windows(candidates, &bins, need, limit);
    windows.sort();
    let mut stretches: Vec<Window> = Vec::new();
    for window in windows {
        if stretches
            .first()
            .is_some_and(|best| !window.is_similar_to(*best))
        {
            continue;
        }
        if !stretches.iter().any(|s| s.overlaps(window)) {
            stretches.push(window);
        }
    }
    if stretches.is_empty() {
        return bins.into_iter().map(|(b, _)| b).collect();
    }
    let turn = seed.saturating_sub(1) % stretches.len() as u64;
    let chosen = stretches[turn as usize];
    bins[chosen.first..=chosen.last]
        .iter()
        .map(|(b, _)| b.clone())
        .collect()
}

/// The runs of `bins` that hold `need` usable copies, among them the shortest
/// one for every last bin.
fn filling_windows(
    candidates: &[Candidate],
    bins: &[(String, Vec<usize>)],
    need: i64,
    limit: i64,
) -> Vec<Window> {
    // Usable copies in the window = Σ per name of min(copies, limit).
    let mut per_name: HashMap<&str, i64> = HashMap::new();
    let mut usable = 0;
    let mut windows = Vec::new();
    let mut lo = 0;
    for hi in 0..bins.len() {
        for &i in &bins[hi].1 {
            let c = &candidates[i];
            let n = per_name.entry(c.name_key.as_str()).or_insert(0);
            for _ in 0..c.available.max(0) {
                if *n < limit {
                    usable += 1;
                }
                *n += 1;
            }
        }
        while usable >= need && lo <= hi {
            windows.push(Window {
                span: bin_distance(&bins[lo].0, &bins[hi].0),
                bins: hi - lo + 1,
                first: lo,
                last: hi,
            });
            for &i in &bins[lo].1 {
                let c = &candidates[i];
                let n = per_name.entry(c.name_key.as_str()).or_insert(0);
                for _ in 0..c.available.max(0) {
                    *n -= 1;
                    if *n < limit {
                        usable -= 1;
                    }
                }
            }
            lo += 1;
        }
    }
    windows
}

/// Fisher–Yates with SplitMix64: the same seed always gives the same lot, so
/// replacing a card keeps the rest of a random lot stable.
fn shuffle(items: &mut [usize], seed: u64) {
    let mut state = seed;
    for i in (1..items.len()).rev() {
        state = splitmix(state);
        let j = (state % (i as u64 + 1)) as usize;
        items.swap(i, j);
    }
}

// ── Summary ─────────────────────────────────────────────────────────────────

/// Key figures of a lot, for the preview and the finish dialog.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LotSummary {
    pub copies: i64,
    /// What the copies are listed at as singles — the value given away.
    pub listed_value: f64,
    /// Copies whose price counts as a hit.
    pub hits: i64,
    pub distinct_names: usize,
    pub oldest_days: Option<i64>,
    pub newest_days: Option<i64>,
    /// Copies per purchase lot (`""` = no lot), in lot-number order.
    pub purchase_lots: Vec<(String, i64)>,
}

pub fn summarize<'a>(
    candidates: &[Candidate],
    picks: impl IntoIterator<Item = &'a LotPick>,
    spec: &LotSpec,
) -> LotSummary {
    let mut s = LotSummary::default();
    let mut names = HashSet::new();
    let mut lots: BTreeMap<(u64, String), i64> = BTreeMap::new();
    for p in picks {
        let Some(c) = candidates.get(p.candidate) else {
            continue;
        };
        s.copies += p.copies;
        s.listed_value += c.price * p.copies as f64;
        if spec.is_hit_price(c.price) {
            s.hits += p.copies;
        }
        names.insert(c.name_key.as_str());
        if let Some(age) = c.age_days {
            s.oldest_days = Some(s.oldest_days.map_or(age, |o| o.max(age)));
            s.newest_days = Some(s.newest_days.map_or(age, |n| n.min(age)));
        }
        let number = lot_number(&c.purchase_lot);
        *lots.entry((number, c.purchase_lot.clone())).or_insert(0) += p.copies;
    }
    s.distinct_names = names.len();
    s.purchase_lots = lots.into_iter().map(|((_, lot), n)| (lot, n)).collect();
    s
}

/// What the cards of a lot are called in its name: "Commons", "Non-Basic
/// Lands", "Tokens (Foil)".
pub fn lot_cards_label(spec: &LotSpec) -> String {
    let single = |r: Rarity| {
        spec.card_type.uses_rarity() && spec.rarities.len() == 1 && spec.rarities.contains(&r)
    };
    let rarity = Rarity::ALL[..4]
        .iter()
        .copied()
        .find(|r| single(*r))
        .map(|r| r.label());
    let mut label = match (spec.card_type, rarity) {
        (CardType::Any, Some(r)) => format!("{r}s"),
        (CardType::Any, None) => "Cards".to_string(),
        (t, Some(r)) => format!("{r} {}", title_case(t.label())),
        (t, None) => title_case(t.label()),
    };
    if spec.foil == FoilFilter::FoilOnly {
        label.push_str(" (Foil)");
    }
    label
}

/// Suggested name of a lot that holds `copies` cards, unlisted ones included
/// (not the size asked for: the stock may not fill it): "100 Commons".
pub fn default_lot_name(spec: &LotSpec, copies: i64) -> String {
    format!("{copies} {}", lot_cards_label(spec))
}

fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
        .replace("Non-basic", "Non-Basic")
        .replace("Non-land", "Non-Land")
}

// ── Picking and export ──────────────────────────────────────────────────────

/// Shelf-order sort key of a location (see [`location_sort_key`]).
pub type LocationKey = (bool, Vec<(u64, String)>);

/// Sort key that orders locations the way they sit on the shelf:
/// `A-0-0-9` before `A-0-0-10`. Rows without a location sort last.
pub fn location_sort_key(location: &str) -> LocationKey {
    let parts = location
        .trim()
        .split(['-', '_'])
        .map(|part| match part.parse::<u64>() {
            Ok(n) => (n, String::new()),
            Err(_) => (u64::MAX, part.to_lowercase()),
        })
        .collect();
    (location.trim().is_empty(), parts)
}

/// Orders picks for walking the shelves: by location, then card name.
pub fn sort_for_picking(candidates: &[Candidate], picks: &mut [LotPick]) {
    picks.sort_by(|a, b| {
        let (a, b) = (&candidates[a.candidate], &candidates[b.candidate]);
        location_sort_key(&a.location)
            .cmp(&location_sort_key(&b.location))
            .then_with(|| a.name_key.cmp(&b.name_key))
            .then_with(|| a.source.cmp(&b.source))
    });
}

/// Stock-update CSV for TCG Powertools that removes the lot's copies: the
/// same negative-quantity format as the Stock Checker's export. Foils that
/// the inventory report marks only via `finishType` get `isFoil` set, so the
/// right article is reduced.
pub fn powertools_csv(lines: &[(Card, i64)]) -> String {
    let rows: Vec<Card> = lines
        .iter()
        .map(|(card, _)| {
            let mut card = card.clone();
            if card.is_foil_card() && card.is_foil.trim().is_empty() {
                card.is_foil = "true".to_string();
            }
            card
        })
        .collect();
    let matched: Vec<MatchedCard> = rows
        .iter()
        .zip(lines)
        .map(|(card, (_, copies))| MatchedCard {
            card,
            quantity: i32::try_from(*copies).unwrap_or(i32::MAX),
            set_name: card.set.clone(),
        })
        .collect();
    format_update_stock_csv(&matched)
}

/// File name offered when saving a lot's CSV: `bulk-lot_<date>_<name>.csv`,
/// limited to letters, digits and dashes.
pub fn export_file_name(lot_name: &str, date: &str) -> String {
    let mut slug = String::new();
    for ch in lot_name.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_matches('-').chars().take(60).collect();
    let slug = slug.trim_end_matches('-');
    if slug.is_empty() {
        format!("bulk-lot_{date}.csv")
    } else {
        format!("bulk-lot_{date}_{slug}.csv")
    }
}

#[cfg(test)]
#[path = "bulk_lot_tests.rs"]
mod tests;
