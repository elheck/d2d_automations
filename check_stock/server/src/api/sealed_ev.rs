//! Sealed EV (permission `sealed_ev.use`): booster boxes, packs, bundles and
//! prerelease kits ranked by the expected value of their singles against the
//! sealed price.
//!
//! - `GET /api/sealed-ev/status`: what is loaded, and the load / sales jobs
//! - `POST /api/sealed-ev/load` `{refresh_mtgjson}`: starts a load for everyone
//! - `GET /api/sealed-ev/ranking?…`: one row per product for the parameters
//! - `GET /api/sealed-ev/products/{id}?…`: packs, sheets, top cards, promos,
//!   land packs and the simulated value spread
//! - `GET` / `PUT /api/sealed-ev/settings`: the user's own parameters
//!
//! The data is loaded once on the server ([`crate::sealed`]); the parameters
//! (price columns, cutoff, foil check, sorting, filter) only change the
//! calculation. Price columns, cutoff and foil rule are those of the precon
//! EV ([`super::precon_ev::ev_params`]).

use super::precon_ev::{ev_params, invalid_params, PriceColumn, MAX_FILTER_LEN};
use super::{blocking, in_transaction, Access, Api, ApiJson, ApiQuery, CurrentUser};
use crate::app::AppState;
use crate::audit::{self, action};
use crate::http::ApiError;
use crate::jobs::JobStatus;
use crate::permissions::Permission;
use crate::precon::StartError;
use crate::user_settings::{self, Setting, SettingValue};
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Json;
use check_stock_core::api::cardmarket::product_url;
use check_stock_core::api::mtgjson::SealedKind;
use check_stock_core::precon_ev::{price_note, EvParams, DEFAULT_CUTOFF_EUR};
use check_stock_core::sealed_ev::{
    build_rows, deck_lines, fixed_card_worth, pack_breakdown, product_row, sort_rows, top_cards,
    value_spread, visible_rows, SealedEv, SealedRow, SealedSort, SealedStatus, Unpacked, TOP_CARDS,
};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub(super) fn routes(api: Api) -> Api {
    let access = Access::Permission(Permission::SealedEvUse);
    api.route("/api/sealed-ev/status", access, get(status))
        .route("/api/sealed-ev/load", access, post(load))
        .route("/api/sealed-ev/ranking", access, get(ranking))
        .route("/api/sealed-ev/products/{id}", access, get(product))
        .route(
            "/api/sealed-ev/settings",
            access,
            get(get_settings).put(put_settings),
        )
}

// ── Parameters ─────────────────────────────────────────────────────────────

/// What kind of sealed product.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SealedKindKey {
    BoosterBox,
    BoosterPack,
    Bundle,
    PrereleaseKit,
}

impl From<SealedKind> for SealedKindKey {
    fn from(k: SealedKind) -> Self {
        match k {
            SealedKind::BoosterBox => SealedKindKey::BoosterBox,
            SealedKind::BoosterPack => SealedKindKey::BoosterPack,
            SealedKind::Bundle => SealedKindKey::Bundle,
            SealedKind::PrereleaseKit => SealedKindKey::PrereleaseKit,
        }
    }
}

/// Which kinds the ranking shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SealedKindFilter {
    #[default]
    All,
    BoosterBox,
    BoosterPack,
    Bundle,
    PrereleaseKit,
}

impl SealedKindFilter {
    fn kind(self) -> Option<SealedKind> {
        match self {
            SealedKindFilter::All => None,
            SealedKindFilter::BoosterBox => Some(SealedKind::BoosterBox),
            SealedKindFilter::BoosterPack => Some(SealedKind::BoosterPack),
            SealedKindFilter::Bundle => Some(SealedKind::Bundle),
            SealedKindFilter::PrereleaseKit => Some(SealedKind::PrereleaseKit),
        }
    }
}

/// Ranking columns that can be sorted by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SealedRankingSort {
    Ratio,
    Ev,
    Liquid,
    PerPack,
    Sealed,
    Coverage,
    Release,
    Name,
}

impl From<SealedRankingSort> for SealedSort {
    fn from(s: SealedRankingSort) -> Self {
        match s {
            SealedRankingSort::Ratio => SealedSort::Ratio,
            SealedRankingSort::Ev => SealedSort::Ev,
            SealedRankingSort::Liquid => SealedSort::Liquid,
            SealedRankingSort::PerPack => SealedSort::PerPack,
            SealedRankingSort::Sealed => SealedSort::Sealed,
            SealedRankingSort::Coverage => SealedSort::Coverage,
            SealedRankingSort::Release => SealedSort::Release,
            SealedRankingSort::Name => SealedSort::Name,
        }
    }
}

/// The pricing parameters of a request.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EvQuery {
    field: PriceColumn,
    sealed_field: PriceColumn,
    cutoff: f64,
    foil_needs_sales: bool,
}

impl EvQuery {
    fn params(&self) -> Result<EvParams, ApiError> {
        ev_params(
            self.field,
            self.sealed_field,
            self.cutoff,
            self.foil_needs_sales,
        )
    }
}

/// Pricing parameters plus the table's sorting and filters.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RankingQuery {
    field: PriceColumn,
    sealed_field: PriceColumn,
    cutoff: f64,
    foil_needs_sales: bool,
    sort: SealedRankingSort,
    desc: bool,
    #[serde(default)]
    filter: String,
    #[serde(default)]
    kind: SealedKindFilter,
    #[serde(default)]
    hide_unvalued: bool,
}

// ── Answers ────────────────────────────────────────────────────────────────

/// What is loaded and what the background jobs are doing.
#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SealedStatusView {
    /// A price tracker is configured (without one nothing can be loaded).
    pub configured: bool,
    pub load: JobStatus,
    pub sales: JobStatus,
    pub loaded: Option<SealedLoadedInfo>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SealedLoadedInfo {
    /// Changes with every load and when the sales history arrives.
    pub version: u64,
    pub loaded_at: String,
    pub products: usize,
    /// Products with an EV.
    pub valued: usize,
    /// First release date included (`YYYY-MM-DD`).
    pub since: String,
    pub catalog_version: Option<String>,
    /// Date (`YYYY-MM-DD`) of MTGJSON's sealed product list in use.
    pub catalog_date: Option<String>,
    /// MTGJSON was unreachable; an older product list is in use.
    pub catalog_stale: bool,
    pub set_files: usize,
    /// Set files that could not be loaded (their packs have no EV).
    pub missing_sets: usize,
    /// Set files served from an outdated copy (MTGJSON unreachable).
    pub stale_sets: usize,
    /// The sales history is in (foil check and Liquid EV apply).
    pub sales_loaded: bool,
    pub sales_error: Option<String>,
}

/// EV figures of a product.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[ts(export)]
pub struct SealedEvSummary {
    pub ev: f64,
    pub gross: f64,
    pub liquid: Option<f64>,
    pub per_pack: Option<f64>,
    pub packs: u32,
    /// Expected card copies.
    pub copies: f64,
    /// Expected share of copies with a price, 0–1.
    pub coverage: f64,
    /// Expected copies at or above the cutoff.
    pub counted: f64,
    /// Expected copies valued at the non-foil price instead of the foil's.
    pub foil_fallback: f64,
    /// Land packs left out (decklist not available).
    pub unvalued_decks: u32,
}

impl From<&SealedEv> for SealedEvSummary {
    fn from(e: &SealedEv) -> Self {
        Self {
            ev: e.ev,
            gross: e.gross,
            liquid: e.liquid,
            per_pack: e.per_pack(),
            packs: e.packs,
            copies: e.copies,
            coverage: e.coverage(),
            counted: e.counted,
            foil_fallback: e.foil_fallback,
            unvalued_decks: e.unvalued_decks,
        }
    }
}

/// Why a product has (or lacks) an EV.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum SealedProductState {
    Ready,
    /// MTGJSON lists no contents.
    Empty,
    /// The contents differ from copy to copy.
    Variable,
    /// More packs than are valued.
    TooBig,
    /// A pack type's contents could not be loaded.
    PackDataMissing,
}

/// One product of the ranking.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[ts(export)]
pub struct SealedRankingRow {
    pub id_product: u64,
    pub name: String,
    pub kind: SealedKindKey,
    /// MTGJSON's subtype (`play`, `collector`, `gift_bundle`, …).
    pub subtype: Option<String>,
    pub set_code: String,
    pub set_name: String,
    pub release_date: Option<String>,
    pub state: SealedProductState,
    pub sealed_price: Option<f64>,
    /// Cheapest current offer (Cardmarket `low`).
    pub sealed_low: Option<f64>,
    /// The cheapest offer, when the sealed price used is stale below it.
    pub stale_sealed: Option<f64>,
    pub ev: Option<SealedEvSummary>,
    /// EV ÷ sealed price.
    pub ratio: Option<f64>,
    /// Short note for the table, and an optional longer explanation.
    pub note: String,
    pub note_detail: Option<String>,
    pub cardmarket_url: String,
}

impl From<&SealedRow> for SealedRankingRow {
    fn from(row: &SealedRow) -> Self {
        let state = match &row.status {
            SealedStatus::Ready => SealedProductState::Ready,
            SealedStatus::Empty => SealedProductState::Empty,
            SealedStatus::Variable => SealedProductState::Variable,
            SealedStatus::TooBig => SealedProductState::TooBig,
            SealedStatus::PackDataMissing(_) => SealedProductState::PackDataMissing,
        };
        let (note, note_detail) = row.notes();
        Self {
            id_product: row.id_product,
            name: row.name.clone(),
            kind: row.kind.into(),
            subtype: row.subtype.clone(),
            set_code: row.set_code.clone(),
            set_name: row.set_name.clone(),
            release_date: row.release_date.clone(),
            state,
            sealed_price: row.sealed_price,
            sealed_low: row.sealed_low,
            stale_sealed: row.stale_sealed(),
            ev: row.ev.as_ref().map(SealedEvSummary::from),
            ratio: row.ratio,
            note,
            note_detail,
            cardmarket_url: product_url(row.id_product),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SealedRankingView {
    pub version: u64,
    pub rows: Vec<SealedRankingRow>,
    /// Products in scope / with an EV (before the filters).
    pub total: usize,
    pub valued: usize,
}

/// One sheet of a pack type.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[ts(export)]
pub struct SheetDetail {
    /// MTGJSON's sheet name (`rareMythic`, `foilCommon`, …).
    pub name: String,
    pub foil: bool,
    /// Different cards on the sheet.
    pub cards: usize,
    /// Expected cards per pack from this sheet.
    pub picks: f64,
    pub ev_per_pick: f64,
    pub ev_per_pack: f64,
    /// Expected share of picks with a price, 0–1.
    pub coverage: f64,
}

/// One pack type of a product.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[ts(export)]
pub struct PackDetail {
    pub set_code: String,
    /// MTGJSON's booster code (`play`, `collector`, …).
    pub booster: String,
    pub name: Option<String>,
    /// Packs of this type in the product.
    pub count: u32,
    /// Per pack.
    pub ev: f64,
    pub gross: f64,
    pub liquid: Option<f64>,
    pub cards: f64,
    pub sheets: Vec<SheetDetail>,
}

/// A card that adds to the product's EV.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[ts(export)]
pub struct TopCardLine {
    pub rank: usize,
    pub name: String,
    pub set_code: String,
    pub number: String,
    pub rarity: Option<String>,
    pub foil: bool,
    /// Always in the product (a promo), not from a pack.
    pub fixed: bool,
    /// Expected copies per product.
    pub expected: f64,
    pub unit: Option<f64>,
    pub foil_fallback: bool,
    /// Priced at or above the cutoff.
    pub counted: bool,
    /// Expected copies × counted unit price.
    pub value: f64,
    pub sale_days: Option<u8>,
    pub observed_days: Option<u8>,
    pub liquidity: Option<f64>,
    pub note: String,
    pub cardmarket_url: Option<String>,
}

/// A promo card that is always in the product.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[ts(export)]
pub struct PromoLine {
    pub name: String,
    pub set_code: String,
    pub number: String,
    pub foil: bool,
    pub count: u32,
    pub unit: Option<f64>,
    pub line: Option<f64>,
    pub counted: bool,
    pub note: String,
    pub cardmarket_url: Option<String>,
}

/// A deck in the product (a bundle's land pack).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[ts(export)]
pub struct LandPackLine {
    pub name: String,
    pub count: u32,
    /// `null` when the decklist is not available.
    pub ev: Option<f64>,
    pub copies: u32,
}

/// An extra without card value (dice, deck box, …).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[ts(export)]
pub struct ExtraItem {
    pub name: String,
    pub count: u32,
}

/// What one product's singles are worth in a simulation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[ts(export)]
pub struct ValueSpreadView {
    pub samples: usize,
    pub mean: f64,
    pub p10: f64,
    pub median: f64,
    pub p90: f64,
    /// Share of simulated products whose singles reach the sealed price.
    pub chance_at_least_sealed: Option<f64>,
}

#[derive(Debug, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SealedProductDetail {
    pub version: u64,
    pub row: SealedRankingRow,
    pub packs: Vec<PackDetail>,
    pub top: Vec<TopCardLine>,
    pub promos: Vec<PromoLine>,
    pub land_packs: Vec<LandPackLine>,
    pub extras: Vec<ExtraItem>,
    /// `null` unless every pack type's contents are loaded.
    pub spread: Option<ValueSpreadView>,
}

#[derive(Debug, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SealedLoadRequest {
    /// Download MTGJSON's product list and every set file again (~170 MB).
    pub refresh_mtgjson: bool,
}

// ── Handlers ───────────────────────────────────────────────────────────────

fn not_loaded() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "not_loaded",
        "The sealed products are not loaded yet",
    )
}

fn not_configured() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "not_configured",
        "No price tracker is configured on the server",
    )
}

fn status_view(state: &AppState) -> SealedStatusView {
    let sealed = &state.sealed;
    let loaded = sealed.loaded().map(|l| {
        let data = &l.data;
        // Products whose contents are known and whose packs all loaded (cheap:
        // no prices are evaluated).
        let valued = data
            .products
            .iter()
            .filter(|p| match &p.contents {
                Unpacked::Ready(c) => c
                    .packs
                    .iter()
                    .all(|(pack, _)| data.configs.contains_key(pack)),
                _ => false,
            })
            .count();
        SealedLoadedInfo {
            version: l.version,
            loaded_at: crate::migrations::format_utc(l.loaded_at),
            products: data.products.len(),
            valued,
            since: data.since.clone(),
            catalog_version: data.catalog_version.clone(),
            catalog_date: chrono::DateTime::from_timestamp(data.catalog_fetched_at_unix, 0)
                .map(|d| d.format("%Y-%m-%d").to_string()),
            catalog_stale: data.catalog_stale,
            set_files: data.set_files,
            missing_sets: data.set_errors.len(),
            stale_sets: data.stale_sets.len(),
            sales_loaded: data.sales.is_some(),
            sales_error: data.sales_error.clone(),
        }
    });
    SealedStatusView {
        configured: sealed.is_configured(),
        load: sealed.load_status(),
        sales: sealed.sales_status(),
        loaded,
    }
}

async fn status(State(state): State<AppState>) -> Json<SealedStatusView> {
    Json(status_view(&state))
}

/// `POST /api/sealed-ev/load`: starts a load unless one runs (then it just
/// answers with the status).
async fn load(
    State(state): State<AppState>,
    user: CurrentUser,
    ApiJson(request): ApiJson<SealedLoadRequest>,
) -> Result<Response, ApiError> {
    match state.sealed.start_load(request.refresh_mtgjson) {
        Ok(()) => log::info!(
            "Sealed load started by {} (refresh MTGJSON: {})",
            user.username,
            request.refresh_mtgjson
        ),
        Err(StartError::Running) => {}
        Err(StartError::NotConfigured) => return Err(not_configured()),
        Err(StartError::TooSoon { wait }) => {
            let seconds = wait.as_secs().max(1);
            return Err(ApiError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "too_soon",
                format!("The sealed products were just loaded; try again in {seconds} s"),
            )
            .with_header(
                header::RETRY_AFTER,
                HeaderValue::from_str(&seconds.to_string()).map_err(|_| ApiError::internal())?,
            ));
        }
    }
    Ok((StatusCode::ACCEPTED, Json(status_view(&state))).into_response())
}

async fn ranking(
    State(state): State<AppState>,
    ApiQuery(query): ApiQuery<RankingQuery>,
) -> Result<Json<SealedRankingView>, ApiError> {
    let params = ev_params(
        query.field,
        query.sealed_field,
        query.cutoff,
        query.foil_needs_sales,
    )?;
    if query.filter.chars().count() > MAX_FILTER_LEN {
        return Err(invalid_params("The filter is too long"));
    }
    let loaded = state.sealed.loaded().ok_or_else(not_loaded)?;
    let view = blocking(move || {
        let mut rows = build_rows(&loaded.data, params);
        sort_rows(&mut rows, query.sort.into(), query.desc);
        let valued = rows.iter().filter(|r| r.is_ready()).count();
        let total = rows.len();
        let rows = visible_rows(&rows, &query.filter, query.kind.kind(), query.hide_unvalued)
            .into_iter()
            .map(SealedRankingRow::from)
            .collect();
        SealedRankingView {
            version: loaded.version,
            rows,
            total,
            valued,
        }
    })
    .await?;
    Ok(Json(view))
}

fn unknown_product() -> ApiError {
    ApiError::new(
        StatusCode::NOT_FOUND,
        "unknown_product",
        "No sealed product with this id is loaded",
    )
}

async fn product(
    State(state): State<AppState>,
    Path(id): Path<u64>,
    ApiQuery(query): ApiQuery<EvQuery>,
) -> Result<Json<SealedProductDetail>, ApiError> {
    let params = query.params()?;
    let loaded = state.sealed.loaded().ok_or_else(not_loaded)?;
    let permit = state
        .sealed
        .simulations()
        .acquire_owned()
        .await
        .map_err(|_| ApiError::internal())?;
    let detail = blocking(move || {
        let _permit = permit;
        let data = &loaded.data;
        let row = product_row(data, id, params)?;
        let mut detail = SealedProductDetail {
            version: loaded.version,
            row: SealedRankingRow::from(&row),
            packs: Vec::new(),
            top: Vec::new(),
            promos: Vec::new(),
            land_packs: Vec::new(),
            extras: Vec::new(),
            spread: None,
        };
        let Some(Unpacked::Ready(contents)) = data.product(id).map(|p| &p.contents) else {
            return Some(detail);
        };
        let has_sales = data.sales.is_some();
        detail.packs = pack_breakdown(data, contents, params)
            .into_iter()
            .map(|p| PackDetail {
                set_code: p.pack.set_code,
                booster: p.pack.code,
                name: p.name,
                count: p.count,
                ev: p.per_pack.ev,
                gross: p.per_pack.gross,
                liquid: has_sales.then_some(p.per_pack.liquid),
                cards: p.per_pack.copies,
                sheets: p
                    .sheets
                    .into_iter()
                    .map(|s| SheetDetail {
                        name: s.name,
                        foil: s.foil,
                        cards: s.cards,
                        picks: s.picks,
                        ev_per_pick: s.per_pick.ev,
                        ev_per_pack: s.per_pick.ev * s.picks,
                        coverage: if s.per_pick.copies > 0.0 {
                            s.per_pick.priced / s.per_pick.copies
                        } else {
                            0.0
                        },
                    })
                    .collect(),
            })
            .collect();
        detail.top = top_cards(data, contents, params, TOP_CARDS)
            .into_iter()
            .enumerate()
            .map(|(i, c)| TopCardLine {
                rank: i + 1,
                note: price_note(
                    c.mcm_id,
                    c.worth.unit,
                    &data.prices,
                    params.field,
                    params.cutoff,
                )
                .to_string(),
                cardmarket_url: c.mcm_id.map(product_url),
                name: c.name,
                set_code: c.set_code,
                number: c.number,
                rarity: c.rarity,
                foil: c.foil,
                fixed: c.fixed,
                expected: c.expected,
                unit: c.worth.unit.map(|u| u.eur),
                foil_fallback: c.worth.unit.is_some_and(|u| u.foil_fallback),
                counted: c.worth.counted > 0.0,
                value: c.value,
                sale_days: c.worth.sale_days,
                observed_days: c.worth.observed_days,
                liquidity: c.worth.liquidity,
            })
            .collect();
        detail.promos = contents
            .cards
            .iter()
            .map(|(card, count)| {
                let (found, worth) = fixed_card_worth(data, card, params);
                let mcm_id = found.and_then(|c| c.mcm_id);
                PromoLine {
                    name: card.name.clone(),
                    set_code: card.set_code.clone(),
                    number: card.number.clone(),
                    foil: card.foil,
                    count: *count,
                    unit: worth.unit.map(|u| u.eur),
                    line: worth.unit.map(|u| u.eur * f64::from(*count)),
                    counted: worth.counted > 0.0,
                    note: price_note(
                        mcm_id,
                        worth.unit,
                        &data.prices,
                        params.field,
                        params.cutoff,
                    )
                    .to_string(),
                    cardmarket_url: mcm_id.map(product_url),
                }
            })
            .collect();
        detail.land_packs = deck_lines(data, contents, params)
            .into_iter()
            .map(|d| LandPackLine {
                name: d.key.name,
                count: d.count,
                copies: d.ev.as_ref().map_or(0, |e| e.total_copies),
                ev: d.ev.map(|e| e.ev),
            })
            .collect();
        detail.extras = contents
            .others
            .iter()
            .map(|(name, count)| ExtraItem {
                name: name.clone(),
                count: *count,
            })
            .collect();
        if row.is_ready() {
            detail.spread = value_spread(data, contents, params, row.sealed_price, id).map(|s| {
                ValueSpreadView {
                    samples: s.samples,
                    mean: s.mean,
                    p10: s.p10,
                    median: s.median,
                    p90: s.p90,
                    chance_at_least_sealed: s.chance_at_least_sealed,
                }
            });
        }
        Some(detail)
    })
    .await?
    .ok_or_else(unknown_product)?;
    Ok(Json(detail))
}

// ── Settings ───────────────────────────────────────────────────────────────

/// The user's sealed EV parameters.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct SealedSettings {
    pub field: PriceColumn,
    pub sealed_field: PriceColumn,
    pub cutoff: f64,
    pub foil_needs_sales: bool,
    pub sort: SealedRankingSort,
    pub desc: bool,
    pub kind: SealedKindFilter,
    pub hide_unvalued: bool,
}

impl SealedSettings {
    fn validate(&self) -> Result<(), ApiError> {
        ev_params(
            self.field,
            self.sealed_field,
            self.cutoff,
            self.foil_needs_sales,
        )
        .map(|_| ())
    }
}

/// Same defaults as the precon EV.
fn default_settings() -> SealedSettings {
    SealedSettings {
        field: PriceColumn::Trend,
        sealed_field: PriceColumn::Trend,
        cutoff: DEFAULT_CUTOFF_EUR,
        foil_needs_sales: true,
        sort: SealedRankingSort::Ratio,
        desc: true,
        kind: SealedKindFilter::All,
        hide_unvalued: false,
    }
}

#[derive(Debug, Serialize, Deserialize, PartialEq, TS)]
#[ts(export)]
pub struct SealedSettingsView {
    pub settings: SealedSettings,
    pub defaults: SealedSettings,
}

async fn get_settings(
    State(state): State<AppState>,
    user: CurrentUser,
) -> Result<Json<SealedSettingsView>, ApiError> {
    let user_id = user.id;
    let stored = state
        .db
        .read(move |conn| user_settings::get(conn, user_id, Setting::SealedEv))
        .await?;
    let settings = stored
        .and_then(|v| serde_json::from_value::<SealedSettings>(v).ok())
        .filter(|s| s.validate().is_ok())
        .unwrap_or_else(default_settings);
    Ok(Json(SealedSettingsView {
        settings,
        defaults: default_settings(),
    }))
}

async fn put_settings(
    State(state): State<AppState>,
    user: CurrentUser,
    ApiJson(settings): ApiJson<SealedSettings>,
) -> Result<Json<SealedSettingsView>, ApiError> {
    settings.validate()?;
    let value = serde_json::to_value(&settings)
        .ok()
        .and_then(|v| SettingValue::new(v).ok())
        .ok_or_else(|| invalid_params("The settings cannot be stored"))?;
    let now = chrono::Utc::now();
    state
        .db
        .write(move |conn| {
            in_transaction(conn, |tx| {
                if user_settings::put(tx, user.id, Setting::SealedEv, &value, now)? {
                    audit::record(
                        tx,
                        now,
                        user.actor(),
                        action::SETTINGS_CHANGED,
                        Some(Setting::SealedEv.key()),
                        value.value().clone(),
                    )?;
                }
                Ok(())
            })
        })
        .await??;
    Ok(Json(SealedSettingsView {
        settings,
        defaults: default_settings(),
    }))
}

#[cfg(test)]
#[path = "sealed_ev_tests.rs"]
mod tests;
