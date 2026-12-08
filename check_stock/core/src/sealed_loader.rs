//! Background loading for the Sealed EV page (blocking).
//!
//! Freshness rules:
//! - **Live on every load:** all prices and MTGJSON's `DeckList.json` (which
//!   land packs are published).
//! - **Cached, rebuilt on demand:** the sealed catalog and the set files —
//!   see [`crate::cache::sealed_cache`].
//! - **Cached permanently:** complete decklists (shared with the precon EV,
//!   [`DeckCache`]).
//! - **Cached per day:** card sales stats, as for the precons (a separate
//!   phase run by the caller with `precon_loader::load_sales`).
//!
//! Protection of MTGJSON (owner's decision, 2026-12-08): set codes pass
//! `is_safe_set_code`, at most [`MAX_SET_FILES`] set files per load, at most
//! [`SET_FETCH_THREADS`] downloads at a time, the cancel flag is checked
//! before every download.

use crate::api::inventory_sync::InventorySyncClient;
use crate::api::mtgjson::{
    is_safe_deck_file_name, is_safe_set_code, BoosterConfig, DeckKey, MtgjsonClient, PackRef,
    SetData,
};
use crate::cache::sealed_cache::{
    needs_catalog_rebuild, needs_set_refresh, CachedCatalog, CachedSet,
};
use crate::cache::{DeckCache, SealedCache};
use crate::precon_loader::{load_decks, LoadEvent};
use crate::sealed_ev::{
    normalized_deck_key, scope_products, since_date, CardRef, SealedData, Unpacked,
};
use chrono::NaiveDate;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

/// Most set files one load uses (cached or downloaded); the last three years
/// need about 95.
pub const MAX_SET_FILES: usize = 150;
/// Parallel set-file downloads.
pub const SET_FETCH_THREADS: usize = 2;
/// Pause before retrying the price fetch.
const RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(500);

/// Progress reported while [`load_sealed`] runs.
#[derive(Debug, Clone, PartialEq)]
pub enum SealedLoadEvent {
    /// Human-readable description of the current stage.
    Stage(String),
    /// Set files downloaded so far (cache hits are not counted).
    SetFiles { done: usize, total: usize },
    /// Decklists (land packs) available so far.
    Decks { done: usize, total: usize },
}

/// Inputs for [`load_sealed`].
pub struct SealedLoadOptions {
    pub tracker: InventorySyncClient,
    pub mtgjson: MtgjsonClient,
    /// Download the catalog and every set file again.
    pub force_refresh: bool,
    pub now_unix: i64,
    pub today: NaiveDate,
}

/// The caches a load reads and writes.
pub struct SealedCaches<'a> {
    pub sealed: &'a SealedCache,
    pub decks: &'a DeckCache,
}

const CANCELLED: &str = "Load cancelled";

fn check(cancel: &AtomicBool) -> Result<(), String> {
    if cancel.load(Ordering::Relaxed) {
        Err(CANCELLED.to_string())
    } else {
        Ok(())
    }
}

/// Fetches catalog, set files, land packs and prices — everything the
/// ranking needs. Fails only when there is no catalog at all, the prices
/// cannot be fetched or `cancel` is set; missing set files or decklists
/// leave the products that need them without an EV.
pub fn load_sealed(
    opts: &SealedLoadOptions,
    caches: &SealedCaches,
    progress: &(dyn Fn(SealedLoadEvent) + Sync),
    cancel: &AtomicBool,
) -> Result<SealedData, String> {
    progress(SealedLoadEvent::Stage(
        "Checking MTGJSON's sealed products…".to_string(),
    ));
    let cached = caches.sealed.load_catalog();
    let rebuild = opts.force_refresh || needs_catalog_rebuild(cached.as_ref(), opts.now_unix);
    let (catalog, catalog_fetched_at_unix, catalog_stale) = match (rebuild, cached) {
        (false, Some(c)) => (c.catalog, c.fetched_at_unix, false),
        (_, cached) => {
            progress(SealedLoadEvent::Stage(
                "Downloading MTGJSON SetList (~12 MB)…".to_string(),
            ));
            match opts.mtgjson.sealed_catalog_blocking() {
                Ok(catalog) => {
                    caches.sealed.store_catalog(&CachedCatalog {
                        schema: crate::cache::sealed_cache::SEALED_CACHE_SCHEMA,
                        fetched_at_unix: opts.now_unix,
                        catalog: catalog.clone(),
                    });
                    (catalog, opts.now_unix, false)
                }
                Err(e) => match cached {
                    Some(c) => {
                        log::warn!("MTGJSON SetList failed, using the cached sealed catalog: {e}");
                        (c.catalog, c.fetched_at_unix, true)
                    }
                    None => return Err(format!("MTGJSON SetList download failed: {e}")),
                },
            }
        }
    };
    check(cancel)?;

    let since = since_date(opts.today).format("%Y-%m-%d").to_string();
    let products = scope_products(&catalog, &since);
    log::info!("Sealed EV: {} products since {since}", products.len());

    // Pack types, promo cards and decks the products need.
    let mut packs: BTreeSet<PackRef> = BTreeSet::new();
    let mut fixed: Vec<(String, String)> = Vec::new();
    let mut deck_keys: BTreeSet<DeckKey> = BTreeSet::new();
    for p in &products {
        if let Unpacked::Ready(c) = &p.contents {
            packs.extend(c.packs.iter().map(|(pack, _)| pack.clone()));
            fixed.extend(
                c.cards
                    .iter()
                    .map(|(card, _)| (card.set_code.clone(), card.uuid.clone())),
            );
            deck_keys.extend(c.decks.iter().map(|(key, _)| normalized_deck_key(key)));
        }
    }

    let mut sets = SetFiles::new(opts, caches.sealed);
    let first: BTreeSet<String> = packs
        .iter()
        .map(|p| p.set_code.clone())
        .chain(fixed.iter().map(|(set, _)| set.clone()))
        .collect();
    sets.load(&first, progress, cancel)?;
    let mut configs: HashMap<PackRef, BoosterConfig> = HashMap::new();
    for pack in &packs {
        match sets
            .loaded
            .get(&pack.set_code)
            .and_then(|s| s.boosters.get(&pack.code))
        {
            Some(config) => {
                configs.insert(pack.clone(), config.clone());
            }
            None => log::warn!(
                "Sealed EV: no booster data for {} {}",
                pack.set_code,
                pack.code
            ),
        }
    }
    let sources: BTreeSet<String> = configs
        .values()
        .flat_map(|c| c.source_set_codes.iter().cloned())
        .collect();
    sets.load(&sources, progress, cancel)?;

    // Every card the sheets and promos name, and the sets that still lack
    // Cardmarket ids for them.
    let mut cards: HashMap<String, CardRef> = HashMap::new();
    let mut incomplete: BTreeSet<String> = BTreeSet::new();
    for (pack, config) in &configs {
        let mut source: Vec<&String> = config.source_set_codes.iter().collect();
        source.push(&pack.set_code);
        for sheet in config.sheets.values() {
            for (uuid, _) in &sheet.cards {
                if cards.contains_key(uuid) {
                    continue;
                }
                match sets.find(uuid, &source) {
                    Some(card) => {
                        if card.mcm_id.is_none() {
                            incomplete.insert(card.set_code.clone());
                        }
                        cards.insert(uuid.clone(), card);
                    }
                    None => {
                        incomplete.insert(pack.set_code.clone());
                    }
                }
            }
        }
    }
    for p in &products {
        let Unpacked::Ready(c) = &p.contents else {
            continue;
        };
        for (card, _) in &c.cards {
            if cards.contains_key(&card.uuid) {
                continue;
            }
            match sets.find(&card.uuid, &[&card.set_code]) {
                Some(found) => {
                    if found.mcm_id.is_none() {
                        incomplete.insert(found.set_code.clone());
                    }
                    cards.insert(card.uuid.clone(), found);
                }
                None => {
                    incomplete.insert(card.set_code.clone());
                }
            }
        }
    }
    incomplete.retain(|c| sets.loaded.contains_key(c));
    caches.sealed.store_incomplete(&incomplete);
    check(cancel)?;

    // Land packs of bundles, valued like precon decklists.
    let mut deck_list_version = None;
    let mut deck_files: HashMap<DeckKey, String> = HashMap::new();
    let mut decks = HashMap::new();
    if !deck_keys.is_empty() {
        progress(SealedLoadEvent::Stage(
            "Fetching MTGJSON deck list…".to_string(),
        ));
        match opts.mtgjson.deck_list_blocking() {
            Ok((version, list)) => {
                deck_list_version = version;
                for entry in list {
                    let key = normalized_deck_key(&DeckKey {
                        set_code: entry.code,
                        name: entry.name,
                    });
                    if deck_keys.contains(&key) && is_safe_deck_file_name(&entry.file_name) {
                        deck_files.insert(key, entry.file_name);
                    }
                }
            }
            Err(e) => log::warn!("Sealed EV: MTGJSON DeckList failed; land packs not valued: {e}"),
        }
        let mut needed: Vec<String> = deck_files.values().cloned().collect();
        needed.sort_unstable();
        needed.dedup();
        let deck_progress = |event: LoadEvent| {
            if let LoadEvent::Decks { done, total } = event {
                progress(SealedLoadEvent::Decks { done, total });
            }
        };
        let (loaded, errors) = load_decks(&opts.mtgjson, caches.decks, &needed, &deck_progress);
        for (name, e) in errors {
            log::warn!("Sealed EV: land pack {name} failed: {e}");
        }
        decks = loaded;
    }
    check(cancel)?;

    let mut data = SealedData {
        products,
        since,
        catalog_version: catalog.mtgjson_version.clone(),
        catalog_fetched_at_unix,
        catalog_stale,
        configs,
        set_files: sets.loaded.len(),
        set_errors: sets.errors,
        stale_sets: sets.stale,
        cards,
        deck_list_version,
        deck_files,
        decks,
        ..SealedData::default()
    };

    progress(SealedLoadEvent::Stage(
        "Fetching latest prices…".to_string(),
    ));
    let ids = data.price_ids();
    // One retry: a connection dropped mid-body should not cost the load.
    data.prices = opts
        .tracker
        .latest_prices_blocking(&ids)
        .or_else(|e| {
            log::warn!("Price fetch failed, retrying once: {e}");
            std::thread::sleep(RETRY_DELAY);
            opts.tracker.latest_prices_blocking(&ids)
        })
        .map_err(|e| format!("Price fetch failed: {e}"))?
        .into_iter()
        .map(|p| (p.id_product, p))
        .collect();
    Ok(data)
}

/// The set files of one load: cache first, downloads where the cache says
/// so, an outdated copy when a download fails.
struct SetFiles<'a> {
    opts: &'a SealedLoadOptions,
    cache: &'a SealedCache,
    incomplete: BTreeSet<String>,
    loaded: HashMap<String, SetData>,
    errors: BTreeMap<String, String>,
    stale: Vec<String>,
}

impl<'a> SetFiles<'a> {
    fn new(opts: &'a SealedLoadOptions, cache: &'a SealedCache) -> Self {
        Self {
            opts,
            cache,
            incomplete: cache.load_incomplete(),
            loaded: HashMap::new(),
            errors: BTreeMap::new(),
            stale: Vec::new(),
        }
    }

    /// The card `uuid` in the first of `sets` that has it.
    fn find(&self, uuid: &str, sets: &[&String]) -> Option<CardRef> {
        sets.iter().find_map(|code| {
            let card = self.loaded.get(code.as_str())?.cards.get(uuid)?;
            Some(CardRef {
                set_code: code.to_string(),
                name: card.name.clone(),
                number: card.number.clone(),
                rarity: card.rarity.clone(),
                mcm_id: card.mcm_id,
            })
        })
    }

    /// Makes `codes` available (those not handled yet).
    fn load(
        &mut self,
        codes: &BTreeSet<String>,
        progress: &(dyn Fn(SealedLoadEvent) + Sync),
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let mut downloads: Vec<(String, Option<CachedSet>)> = Vec::new();
        for code in codes {
            if self.loaded.contains_key(code) || self.errors.contains_key(code) {
                continue;
            }
            if !is_safe_set_code(code) {
                self.errors
                    .insert(code.clone(), "unsupported set code".to_string());
                continue;
            }
            if self.loaded.len() + downloads.len() >= MAX_SET_FILES {
                self.errors.insert(
                    code.clone(),
                    format!("more than {MAX_SET_FILES} set files needed"),
                );
                continue;
            }
            let cached = self.cache.load_set(code);
            let refresh = needs_set_refresh(
                cached.as_ref(),
                self.incomplete.contains(code),
                self.opts.now_unix,
                self.opts.force_refresh,
            );
            match cached {
                Some(c) if !refresh => {
                    self.loaded.insert(code.clone(), c.data);
                }
                cached => downloads.push((code.clone(), cached)),
            }
        }
        if downloads.is_empty() {
            return Ok(());
        }
        log::info!("Sealed EV: downloading {} set files", downloads.len());
        let total = downloads.len();
        progress(SealedLoadEvent::SetFiles { done: 0, total });
        let cursor = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        let results: Mutex<Vec<(usize, Result<SetData, String>)>> = Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..SET_FETCH_THREADS.min(total) {
                s.spawn(|| loop {
                    let i = cursor.fetch_add(1, Ordering::Relaxed);
                    let Some((code, _)) = downloads.get(i) else {
                        break;
                    };
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let result = self
                        .opts
                        .mtgjson
                        .set_file_blocking(code)
                        .map_err(|e| e.to_string())
                        .and_then(|data| {
                            if data.code.eq_ignore_ascii_case(code) {
                                Ok(data)
                            } else {
                                Err(format!("the file names set {:?}", data.code))
                            }
                        });
                    results
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((i, result));
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    progress(SealedLoadEvent::SetFiles { done: n, total });
                });
            }
        });
        check(cancel)?;
        let mut results = results.into_inner().unwrap_or_else(|e| e.into_inner());
        results.sort_by_key(|(i, _)| *i);
        let mut downloads: Vec<Option<(String, Option<CachedSet>)>> =
            downloads.into_iter().map(Some).collect();
        for (i, result) in results {
            let Some((code, cached)) = downloads[i].take() else {
                continue;
            };
            match result {
                Ok(data) => {
                    self.cache.store_set(&CachedSet {
                        schema: crate::cache::sealed_cache::SEALED_CACHE_SCHEMA,
                        fetched_at_unix: self.opts.now_unix,
                        data: data.clone(),
                    });
                    self.loaded.insert(code, data);
                }
                Err(e) => match cached {
                    Some(c) => {
                        log::warn!("MTGJSON set {code} failed, using the cached copy: {e}");
                        self.stale.push(code.clone());
                        self.loaded.insert(code, c.data);
                    }
                    None => {
                        log::warn!("MTGJSON set {code} failed: {e}");
                        self.errors.insert(code, e);
                    }
                },
            }
        }
        self.stale.sort_unstable();
        Ok(())
    }
}

#[cfg(test)]
#[path = "sealed_loader_tests.rs"]
mod tests;
