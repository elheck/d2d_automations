//! Sealed products and booster contents from MTGJSON, for the sealed EV.
//!
//! Two kinds of files are read:
//! - `SetList.json` (~12 MB): every sealed product with its Cardmarket id and
//!   contents (packs, nested products, fixed cards, decks, extras). Reduced
//!   to a [`SealedCatalog`] of the products the sealed EV ranks plus every
//!   product nested inside them.
//! - `{SET}.json` (one per set, up to ~20 MB): the set's booster
//!   configurations (weighted pack variants made of weighted card "sheets")
//!   and its cards with their Cardmarket ids. Reduced to a [`SetData`].
//!
//! Everything is untrusted: bodies are size-capped, parsed into minimal
//! structs and bounds-checked ([`SetData::validate`],
//! [`SealedCatalog::validate`]). Set codes come from MTGJSON's own data and
//! are the only remote values used in a URL or file name, so they must pass
//! [`is_safe_set_code`] first; failing codes are refused, never cleaned up.

use super::{api_error, identifiers_mcm_id, DeckKey, Envelope, IdentifiersWire};
use crate::error::MtgResult;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Response size cap of one set file (the largest today, `PLST`, is 18 MB).
pub const MAX_SET_FILE_BYTES: usize = 64 * 1024 * 1024;

/// Shortest and longest accepted set code.
pub const MIN_SET_CODE_LEN: usize = 2;
pub const MAX_SET_CODE_LEN: usize = 8;

/// Bounds of a booster configuration (today's maxima: 121 sheets, 232
/// variants, 75 cards per pack, 1,788 cards per sheet, weights ≤ 1.6e12).
const MAX_BOOSTERS_PER_SET: usize = 64;
const MAX_VARIANTS: usize = 1_024;
const MAX_SHEETS: usize = 256;
const MAX_SHEET_CARDS: usize = 100_000;
const MAX_PICKS_PER_SHEET: u32 = 100;
const MAX_PICKS_PER_PACK: u32 = 200;
const MAX_WEIGHT: f64 = 1e15;
const MAX_SOURCE_SETS: usize = 64;
/// Bounds of a set file and of the sealed catalog.
const MAX_SET_CARDS: usize = 200_000;
const MAX_CATALOG_PRODUCTS: usize = 50_000;
const MAX_CATALOG_SETS: usize = 5_000;
/// Entries of one kind in a product's contents (cards, packs, …).
const MAX_CONTENT_ENTRIES: usize = 64;
/// Highest count of one nested product (a case holds 6 boxes of 36 packs).
const MAX_CONTENT_COUNT: u32 = 1_000;
const MAX_TEXT_LEN: usize = 300;

/// File names Windows reserves; MTGJSON appends `_` to such set codes
/// (Conflux = `CON` is published as `CON_.json`).
const RESERVED_FILE_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

// ── Set codes ───────────────────────────────────────────────────────────────

/// Whitelist for set codes: 2..=8 ASCII letters or digits.
pub fn is_safe_set_code(code: &str) -> bool {
    (MIN_SET_CODE_LEN..=MAX_SET_CODE_LEN).contains(&code.len())
        && code.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The file name (without `.json`) MTGJSON publishes a set under: the code
/// in capitals, with `_` appended to Windows-reserved names. `None` for codes
/// failing [`is_safe_set_code`].
pub fn set_file_name(code: &str) -> Option<String> {
    let upper = code.to_ascii_uppercase();
    if !is_safe_set_code(&upper) {
        return None;
    }
    Some(if RESERVED_FILE_NAMES.contains(&upper.as_str()) {
        format!("{upper}_")
    } else {
        upper
    })
}

/// Builds `{base_url}/{FILE}.json` after checking the set code.
pub fn set_url(base_url: &str, code: &str) -> MtgResult<String> {
    let file =
        set_file_name(code).ok_or_else(|| api_error(format!("unsupported set code {code:?}")))?;
    Ok(format!("{}/{file}.json", base_url.trim_end_matches('/')))
}

// ── Sealed catalog (from SetList.json) ──────────────────────────────────────

/// What the sealed EV ranks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SealedKind {
    BoosterBox,
    BoosterPack,
    Bundle,
    PrereleaseKit,
}

impl SealedKind {
    /// The kind of a product by MTGJSON's `category` and `subtype`; `None`
    /// for everything the sealed EV does not rank (decks, cases, Secret
    /// Lair drops, MTGO redemptions, …).
    pub fn of(category: Option<&str>, subtype: Option<&str>) -> Option<Self> {
        if subtype == Some("mtgo_redemption") {
            return None;
        }
        match category? {
            "booster_box" => Some(SealedKind::BoosterBox),
            "booster_pack" => Some(SealedKind::BoosterPack),
            "bundle" => Some(SealedKind::Bundle),
            "limited_aid_tool" if subtype == Some("prerelease_kit") => {
                Some(SealedKind::PrereleaseKit)
            }
            _ => None,
        }
    }
}

/// A set of `SetList.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogSet {
    pub code: String,
    pub name: String,
    pub release_date: Option<String>,
    pub online_only: bool,
}

/// One booster pack: the booster configuration `code` (`play`,
/// `collector`, …) of the set `set_code`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PackRef {
    pub set_code: String,
    pub code: String,
}

/// A card that is always in the product (a bundle's or kit's promo).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixedCard {
    pub set_code: String,
    pub uuid: String,
    pub name: String,
    pub number: String,
    pub foil: bool,
}

/// What a sealed product contains, one level deep.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SealedContents {
    pub packs: Vec<PackRef>,
    /// Nested products as `(uuid, count)`.
    pub sealed: Vec<(String, u32)>,
    pub cards: Vec<FixedCard>,
    pub decks: Vec<DeckKey>,
    /// Extras without card value (dice, deck boxes, …).
    pub other: Vec<String>,
    /// The contents vary between copies (`variable`); not valued.
    pub variable: bool,
}

/// A sealed product of the catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogProduct {
    pub uuid: String,
    pub name: String,
    pub set_code: String,
    pub category: Option<String>,
    pub subtype: Option<String>,
    pub mcm_id: Option<u64>,
    pub release_date: Option<String>,
    pub contents: SealedContents,
}

impl CatalogProduct {
    pub fn kind(&self) -> Option<SealedKind> {
        SealedKind::of(self.category.as_deref(), self.subtype.as_deref())
    }
}

/// The products the sealed EV ranks (any release date) plus every product
/// nested inside them, and the sets they belong to.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SealedCatalog {
    pub mtgjson_version: Option<String>,
    pub sets: Vec<CatalogSet>,
    pub products: Vec<CatalogProduct>,
}

impl SealedCatalog {
    /// Re-checks the bounds the parser enforces (cached catalogs are
    /// untrusted).
    pub fn validate(&self) -> MtgResult<()> {
        if self.products.len() > MAX_CATALOG_PRODUCTS || self.sets.len() > MAX_CATALOG_SETS {
            return Err(api_error("sealed catalog too large"));
        }
        for set in &self.sets {
            if !is_safe_set_code(&set.code) || set.name.len() > MAX_TEXT_LEN {
                return Err(api_error("invalid set in the sealed catalog"));
            }
        }
        for p in &self.products {
            if !contents_ok(&p.contents)
                || p.mcm_id == Some(0)
                || p.name.len() > MAX_TEXT_LEN
                || p.uuid.len() > MAX_TEXT_LEN
            {
                return Err(api_error("invalid product in the sealed catalog"));
            }
        }
        Ok(())
    }
}

fn contents_ok(c: &SealedContents) -> bool {
    let sizes = [
        c.packs.len(),
        c.sealed.len(),
        c.cards.len(),
        c.decks.len(),
        c.other.len(),
    ];
    sizes.iter().all(|&n| n <= MAX_CONTENT_ENTRIES)
        && c.packs
            .iter()
            .all(|p| is_safe_set_code(&p.set_code) && !p.code.is_empty() && p.code.len() <= 64)
        && c.sealed
            .iter()
            .all(|(uuid, n)| (1..=MAX_CONTENT_COUNT).contains(n) && uuid.len() <= MAX_TEXT_LEN)
        && c.cards
            .iter()
            .all(|card| is_safe_set_code(&card.set_code) && card.uuid.len() <= MAX_TEXT_LEN)
}

#[derive(Deserialize)]
struct CatalogSetWire {
    code: Option<String>,
    name: Option<String>,
    #[serde(rename = "releaseDate")]
    release_date: Option<String>,
    #[serde(rename = "isOnlineOnly")]
    is_online_only: Option<bool>,
    #[serde(rename = "sealedProduct")]
    sealed_product: Option<Vec<CatalogProductWire>>,
}

#[derive(Deserialize)]
struct CatalogProductWire {
    uuid: Option<String>,
    name: Option<String>,
    category: Option<String>,
    subtype: Option<String>,
    #[serde(rename = "releaseDate")]
    release_date: Option<String>,
    identifiers: Option<IdentifiersWire>,
    contents: Option<ContentsWire>,
}

#[derive(Deserialize)]
struct ContentsWire {
    pack: Option<Vec<PackWire>>,
    sealed: Option<Vec<super::SealedContentWire>>,
    card: Option<Vec<CardContentWire>>,
    deck: Option<Vec<super::DeckContentWire>>,
    other: Option<Vec<OtherWire>>,
    variable: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
struct PackWire {
    code: Option<String>,
    set: Option<String>,
}

#[derive(Deserialize)]
struct CardContentWire {
    uuid: Option<String>,
    set: Option<String>,
    name: Option<String>,
    number: Option<String>,
    foil: Option<bool>,
}

#[derive(Deserialize)]
struct OtherWire {
    name: Option<String>,
}

fn text(raw: Option<String>) -> Option<String> {
    let t = raw?.trim().to_string();
    (!t.is_empty() && t.len() <= MAX_TEXT_LEN).then_some(t)
}

fn set_code(raw: Option<&str>) -> Option<String> {
    let code = raw?.trim().to_ascii_uppercase();
    is_safe_set_code(&code).then_some(code)
}

/// Reduces a product's contents; entries with missing or unsafe values are
/// dropped, lists are cut at [`MAX_CONTENT_ENTRIES`].
fn parse_contents(wire: Option<ContentsWire>) -> SealedContents {
    let Some(c) = wire else {
        return SealedContents::default();
    };
    let packs = c
        .pack
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            Some(PackRef {
                set_code: set_code(p.set.as_deref())?,
                code: text(p.code).filter(|c| c.len() <= 64)?,
            })
        })
        .take(MAX_CONTENT_ENTRIES)
        .collect();
    let sealed = c
        .sealed
        .unwrap_or_default()
        .into_iter()
        .filter_map(|s| {
            let count = s.count.unwrap_or(1);
            (1..=MAX_CONTENT_COUNT)
                .contains(&count)
                .then_some((text(s.uuid)?, count))
        })
        .take(MAX_CONTENT_ENTRIES)
        .collect();
    let cards = c
        .card
        .unwrap_or_default()
        .into_iter()
        .filter_map(|card| {
            Some(FixedCard {
                set_code: set_code(card.set.as_deref())?,
                uuid: text(card.uuid)?,
                name: text(card.name).unwrap_or_default(),
                number: text(card.number).unwrap_or_default(),
                foil: card.foil.unwrap_or(false),
            })
        })
        .take(MAX_CONTENT_ENTRIES)
        .collect();
    let decks = c
        .deck
        .unwrap_or_default()
        .into_iter()
        .filter_map(|d| {
            Some(DeckKey {
                set_code: set_code(d.set.as_deref())?,
                name: text(d.name)?,
            })
        })
        .take(MAX_CONTENT_ENTRIES)
        .collect();
    let other = c
        .other
        .unwrap_or_default()
        .into_iter()
        .filter_map(|o| text(o.name))
        .take(MAX_CONTENT_ENTRIES)
        .collect();
    SealedContents {
        packs,
        sealed,
        cards,
        decks,
        other,
        variable: c.variable.is_some(),
    }
}

/// Parses `SetList.json` into the sealed catalog: products of a
/// [`SealedKind`] with a Cardmarket id, plus everything nested inside them
/// (any depth), and the sets of all of these.
pub fn parse_sealed_catalog(bytes: &[u8]) -> MtgResult<SealedCatalog> {
    let envelope: Envelope<Vec<CatalogSetWire>> = serde_json::from_slice(bytes)?;
    let mut sets = Vec::new();
    let mut all: Vec<CatalogProduct> = Vec::new();
    for set in envelope.data {
        let Some(code) = set_code(set.code.as_deref()) else {
            continue;
        };
        for p in set.sealed_product.unwrap_or_default() {
            let Some(uuid) = text(p.uuid) else { continue };
            all.push(CatalogProduct {
                uuid,
                name: text(p.name).unwrap_or_default(),
                set_code: code.clone(),
                category: p.category,
                subtype: p.subtype,
                mcm_id: identifiers_mcm_id(&p.identifiers),
                release_date: p.release_date,
                contents: parse_contents(p.contents),
            });
        }
        sets.push(CatalogSet {
            code,
            name: text(set.name).unwrap_or_default(),
            release_date: set.release_date,
            online_only: set.is_online_only.unwrap_or(false),
        });
    }

    // Keep ranked products and, transitively, what they contain.
    let by_uuid: HashMap<&str, usize> = all
        .iter()
        .enumerate()
        .map(|(i, p)| (p.uuid.as_str(), i))
        .collect();
    let mut keep: HashSet<usize> = HashSet::new();
    let mut queue: Vec<usize> = all
        .iter()
        .enumerate()
        .filter(|(_, p)| p.kind().is_some() && p.mcm_id.is_some())
        .map(|(i, _)| i)
        .collect();
    while let Some(i) = queue.pop() {
        if !keep.insert(i) {
            continue;
        }
        for (uuid, _) in &all[i].contents.sealed {
            if let Some(&child) = by_uuid.get(uuid.as_str()) {
                queue.push(child);
            }
        }
    }
    let products: Vec<CatalogProduct> = all
        .into_iter()
        .enumerate()
        .filter(|(i, _)| keep.contains(i))
        .map(|(_, p)| p)
        .collect();
    let used: HashSet<&str> = products.iter().map(|p| p.set_code.as_str()).collect();
    let sets: Vec<CatalogSet> = sets
        .into_iter()
        .filter(|s| used.contains(s.code.as_str()))
        .collect();
    let catalog = SealedCatalog {
        mtgjson_version: envelope.meta.and_then(|m| m.version),
        sets,
        products,
    };
    catalog.validate()?;
    Ok(catalog)
}

// ── Set files ───────────────────────────────────────────────────────────────

/// A card of a set file, reduced to what pricing needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetCard {
    pub name: String,
    pub number: String,
    pub rarity: Option<String>,
    /// Cardmarket product id; `None` when MTGJSON has not mapped it.
    pub mcm_id: Option<u64>,
}

/// One weighted pack variant: how many cards it takes from which sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoosterVariant {
    pub weight: f64,
    pub contents: BTreeMap<String, u32>,
}

/// A print sheet: cards (by uuid) with their relative weights.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoosterSheet {
    pub foil: bool,
    /// Sorted by uuid, so every load sees the same order.
    pub cards: Vec<(String, f64)>,
}

impl BoosterSheet {
    pub fn total_weight(&self) -> f64 {
        self.cards.iter().map(|(_, w)| w).sum()
    }
}

/// One booster configuration (`play`, `collector`, …) of a set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoosterConfig {
    pub name: Option<String>,
    pub variants: Vec<BoosterVariant>,
    pub sheets: BTreeMap<String, BoosterSheet>,
    /// Sets whose cards the sheets use (the cards' uuids are in their files).
    pub source_set_codes: Vec<String>,
}

impl BoosterConfig {
    pub fn total_weight(&self) -> f64 {
        self.variants.iter().map(|v| v.weight).sum()
    }

    /// Checks the bounds and that every sheet a variant names exists.
    pub fn validate(&self) -> MtgResult<()> {
        let bad = |what: &str| Err(api_error(format!("invalid booster configuration: {what}")));
        if self.variants.is_empty() || self.variants.len() > MAX_VARIANTS {
            return bad("variant count");
        }
        if self.sheets.is_empty() || self.sheets.len() > MAX_SHEETS {
            return bad("sheet count");
        }
        if self.source_set_codes.len() > MAX_SOURCE_SETS
            || !self.source_set_codes.iter().all(|c| is_safe_set_code(c))
        {
            return bad("source sets");
        }
        for v in &self.variants {
            if !weight_ok(v.weight) || v.contents.is_empty() || v.contents.len() > MAX_SHEETS {
                return bad("variant");
            }
            let mut picks = 0u32;
            for (sheet, &n) in &v.contents {
                if !self.sheets.contains_key(sheet) || n == 0 || n > MAX_PICKS_PER_SHEET {
                    return bad("variant contents");
                }
                picks += n;
            }
            if picks > MAX_PICKS_PER_PACK {
                return bad("cards per pack");
            }
        }
        for (name, sheet) in &self.sheets {
            if name.is_empty() || name.len() > 64 {
                return bad("sheet name");
            }
            if sheet.cards.is_empty() || sheet.cards.len() > MAX_SHEET_CARDS {
                return bad("sheet size");
            }
            if !sheet
                .cards
                .iter()
                .all(|(uuid, w)| weight_ok(*w) && !uuid.is_empty() && uuid.len() <= 64)
            {
                return bad("sheet card");
            }
        }
        Ok(())
    }
}

fn weight_ok(w: f64) -> bool {
    w.is_finite() && w > 0.0 && w <= MAX_WEIGHT
}

/// A set file reduced to its booster configurations and cards.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetData {
    pub code: String,
    pub name: String,
    pub release_date: Option<String>,
    pub boosters: BTreeMap<String, BoosterConfig>,
    /// uuid → card.
    pub cards: HashMap<String, SetCard>,
}

impl SetData {
    /// Re-checks the bounds the parser enforces (cached files are untrusted).
    pub fn validate(&self) -> MtgResult<()> {
        if !is_safe_set_code(&self.code) {
            return Err(api_error("invalid set code"));
        }
        if self.boosters.len() > MAX_BOOSTERS_PER_SET || self.cards.len() > MAX_SET_CARDS {
            return Err(api_error("set file too large"));
        }
        if self.cards.values().any(|c| c.mcm_id == Some(0)) {
            return Err(api_error("invalid Cardmarket id"));
        }
        self.boosters.values().try_for_each(BoosterConfig::validate)
    }
}

#[derive(Deserialize)]
struct SetFileWire {
    code: Option<String>,
    name: Option<String>,
    #[serde(rename = "releaseDate")]
    release_date: Option<String>,
    booster: Option<HashMap<String, BoosterWire>>,
    cards: Option<Vec<SetCardWire>>,
}

#[derive(Deserialize)]
struct BoosterWire {
    name: Option<String>,
    boosters: Option<Vec<VariantWire>>,
    sheets: Option<HashMap<String, SheetWire>>,
    #[serde(rename = "sourceSetCodes")]
    source_set_codes: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct VariantWire {
    contents: Option<HashMap<String, u32>>,
    weight: Option<f64>,
}

#[derive(Deserialize)]
struct SheetWire {
    cards: Option<HashMap<String, f64>>,
    foil: Option<bool>,
}

#[derive(Deserialize)]
struct SetCardWire {
    uuid: Option<String>,
    name: Option<String>,
    number: Option<String>,
    rarity: Option<String>,
    identifiers: Option<IdentifiersWire>,
}

fn parse_booster(wire: BoosterWire) -> Option<BoosterConfig> {
    let variants = wire
        .boosters?
        .into_iter()
        .map(|v| {
            Some(BoosterVariant {
                weight: v.weight?,
                contents: v.contents?.into_iter().collect(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let sheets = wire
        .sheets?
        .into_iter()
        .map(|(name, s)| {
            let mut cards: Vec<(String, f64)> = s.cards?.into_iter().collect();
            cards.sort_by(|a, b| a.0.cmp(&b.0));
            Some((
                name,
                BoosterSheet {
                    foil: s.foil.unwrap_or(false),
                    cards,
                },
            ))
        })
        .collect::<Option<BTreeMap<_, _>>>()?;
    let mut source_set_codes: Vec<String> = wire
        .source_set_codes
        .unwrap_or_default()
        .iter()
        .map(|c| set_code(Some(c)))
        .collect::<Option<Vec<_>>>()?;
    source_set_codes.sort_unstable();
    source_set_codes.dedup();
    Some(BoosterConfig {
        name: text(wire.name),
        variants,
        sheets,
        source_set_codes,
    })
}

/// Parses a `{SET}.json` body. Booster configurations that fail
/// [`BoosterConfig::validate`] are left out (and logged); the rest of the
/// file is still used.
pub fn parse_set_file(bytes: &[u8]) -> MtgResult<SetData> {
    let envelope: Envelope<SetFileWire> = serde_json::from_slice(bytes)?;
    let wire = envelope.data;
    let code = set_code(wire.code.as_deref()).ok_or_else(|| api_error("set file without code"))?;
    let mut boosters = BTreeMap::new();
    for (name, b) in wire.booster.unwrap_or_default() {
        if name.is_empty() || name.len() > 64 {
            continue;
        }
        match parse_booster(b).filter(|c| c.validate().is_ok()) {
            Some(config) => {
                boosters.insert(name, config);
            }
            None => log::warn!("MTGJSON {code}: booster configuration {name:?} left out"),
        }
        if boosters.len() >= MAX_BOOSTERS_PER_SET {
            break;
        }
    }
    let raw_cards = wire.cards.unwrap_or_default();
    if raw_cards.len() > MAX_SET_CARDS {
        return Err(api_error("set file has too many cards"));
    }
    let cards = raw_cards
        .into_iter()
        .filter_map(|c| {
            let uuid = text(c.uuid).filter(|u| u.len() <= 64)?;
            let card = SetCard {
                name: text(c.name).unwrap_or_default(),
                number: text(c.number).unwrap_or_default(),
                rarity: text(c.rarity),
                mcm_id: identifiers_mcm_id(&c.identifiers),
            };
            Some((uuid, card))
        })
        .collect();
    let data = SetData {
        code,
        name: text(wire.name).unwrap_or_default(),
        release_date: wire.release_date,
        boosters,
        cards,
    };
    data.validate()?;
    Ok(data)
}

#[cfg(test)]
#[path = "sealed_tests.rs"]
mod tests;
