//! Sealed EV data on the server, shared by all users.
//!
//! "Load" runs core's `sealed_loader` as a background [`Job`]: the sealed
//! catalog and set files from MTGJSON (cached in `<data>/cache`), land packs
//! through the precon decklist cache, prices from inventory_sync. The sales
//! history follows as a second job (own daily cache, `sealed_sales`). Pages
//! compute rankings and details from the loaded data with the parameters
//! they send; nothing is fetched for that.
//!
//! Protection of the outside services (owner's decision, 2026-12-08):
//! - one load at a time, the next only [`LOAD_COOLDOWN`] after the last
//!   one ended; shutdown cancels both jobs (checked between downloads);
//! - MTGJSON only at its fixed address, set codes checked by core, at most
//!   150 set files per load, 2 downloads at a time;
//! - value-spread simulations run on blocking threads, at most
//!   [`SIMULATION_PERMITS`] at a time.

use crate::jobs::{public_message, Job, JobRun, JobStatus};
use crate::precon::StartError;
use check_stock_core::api::inventory_sync::InventorySyncClient;
use check_stock_core::api::mtgjson::MtgjsonClient;
use check_stock_core::cache::{DeckCache, SalesCache, SealedCache};
use check_stock_core::precon_ev::SalesMap;
use check_stock_core::precon_loader::{load_sales, local_date, LoadEvent};
use check_stock_core::sealed_ev::SealedData;
use check_stock_core::sealed_loader::{
    load_sealed, SealedCaches, SealedLoadEvent, SealedLoadOptions,
};
use chrono::{DateTime, Utc};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;

/// Shortest time between the end of a load and the start of the next.
pub const LOAD_COOLDOWN: Duration = Duration::from_secs(30);
/// Value-spread simulations running at the same time.
pub const SIMULATION_PERMITS: usize = 2;

/// The result of a load.
pub struct SealedLoaded {
    pub data: SealedData,
    pub loaded_at: DateTime<Utc>,
    /// Increases with every load and when the sales history arrives.
    pub version: u64,
}

/// Sealed EV state of the server.
pub struct SealedService {
    tracker: Option<InventorySyncClient>,
    mtgjson: MtgjsonClient,
    sealed_cache: Arc<SealedCache>,
    deck_cache: Arc<DeckCache>,
    sales_cache: Arc<SalesCache>,
    data: RwLock<Option<Arc<SealedLoaded>>>,
    load_job: Arc<Job>,
    sales_job: Arc<Job>,
    /// When the last load (its ranking phase) ended, however it ended.
    last_end: Mutex<Option<Instant>>,
    cooldown: Duration,
    simulations: Arc<Semaphore>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl SealedService {
    /// Caches under `cache_root`; `tracker` = the inventory_sync server.
    pub fn new(
        cache_root: &Path,
        tracker: Option<InventorySyncClient>,
        mtgjson: MtgjsonClient,
    ) -> Self {
        Self {
            tracker,
            mtgjson,
            sealed_cache: Arc::new(SealedCache::in_root(cache_root)),
            deck_cache: Arc::new(DeckCache::in_root(cache_root)),
            sales_cache: Arc::new(SalesCache::sealed_in_root(cache_root)),
            data: RwLock::new(None),
            load_job: Arc::new(Job::default()),
            sales_job: Arc::new(Job::default()),
            last_end: Mutex::new(None),
            cooldown: LOAD_COOLDOWN,
            simulations: Arc::new(Semaphore::new(SIMULATION_PERMITS)),
        }
    }

    /// Another cooldown (tests).
    pub fn with_cooldown(mut self, cooldown: Duration) -> Self {
        self.cooldown = cooldown;
        self
    }

    pub fn is_configured(&self) -> bool {
        self.tracker.is_some()
    }

    pub fn loaded(&self) -> Option<Arc<SealedLoaded>> {
        self.data
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn load_status(&self) -> JobStatus {
        self.load_job.status()
    }

    pub fn sales_status(&self) -> JobStatus {
        self.sales_job.status()
    }

    /// Limits concurrent simulations; hold a permit while one runs.
    pub fn simulations(&self) -> Arc<Semaphore> {
        self.simulations.clone()
    }

    /// Stops running jobs at their next check (server shutdown).
    pub fn shutdown(&self) {
        self.load_job.cancel();
        self.sales_job.cancel();
    }

    /// Starts a load (and then the sales history) in the background.
    /// `refresh` downloads MTGJSON's catalog and every set file again.
    pub fn start_load(self: &Arc<Self>, refresh: bool) -> Result<(), StartError> {
        let tracker = self.tracker.clone().ok_or(StartError::NotConfigured)?;
        let last = lock(&self.last_end);
        if let Some(at) = *last {
            let since = at.elapsed();
            if since < self.cooldown && !self.load_job.status().is_running() {
                return Err(StartError::TooSoon {
                    wait: self.cooldown - since,
                });
            }
        }
        let Some(run) = self.load_job.start("Starting…", Utc::now()) else {
            return Err(StartError::Running);
        };
        // A sales fetch of the previous load stops at its next batch.
        self.sales_job.cancel();
        let now = Utc::now().timestamp();
        let opts = SealedLoadOptions {
            tracker,
            mtgjson: self.mtgjson.clone(),
            force_refresh: refresh,
            now_unix: now,
            today: local_date(now),
        };
        let service = self.clone();
        tokio::task::spawn_blocking(move || service.run_load(run, opts));
        Ok(())
    }

    /// The load job (blocking thread).
    fn run_load(self: Arc<Self>, run: JobRun, opts: SealedLoadOptions) {
        let progress = |event: SealedLoadEvent| match event {
            SealedLoadEvent::Stage(stage) => run.stage(&stage),
            SealedLoadEvent::SetFiles { done, total } => {
                run.progress("Downloading MTGJSON set files…", done as u64, total as u64)
            }
            SealedLoadEvent::Decks { done, total } => {
                run.progress("Loading land packs…", done as u64, total as u64)
            }
        };
        let caches = SealedCaches {
            sealed: &self.sealed_cache,
            decks: &self.deck_cache,
        };
        let loaded = load_sealed(&opts, &caches, &progress, run.cancel_flag());
        // The cooldown counts from here.
        *lock(&self.last_end) = Some(Instant::now());
        let data = match loaded {
            Ok(data) => data,
            Err(_) if run.is_cancelled() => {
                run.cancelled(Utc::now());
                return;
            }
            Err(e) => {
                log::warn!("Sealed load failed: {e}");
                run.fail(&public_message(&e), Utc::now());
                return;
            }
        };
        if run.is_cancelled() {
            run.cancelled(Utc::now());
            return;
        }
        for (code, e) in &data.set_errors {
            log::warn!("Sealed EV: set {code} unavailable: {e}");
        }
        let candidates = data.sales_candidates();
        let version = self.store(data);
        run.finish(Utc::now());
        log::info!("Sealed EV: loaded (version {version}); fetching sales history");

        let sales_run = self
            .sales_job
            .replace("Fetching sales history…", Utc::now());
        let progress = |event: LoadEvent| {
            if let LoadEvent::Sales { done, total } = event {
                sales_run.progress("Sales history", done as u64, total as u64);
            }
        };
        let result = load_sales(
            &opts.tracker,
            &self.sales_cache,
            &candidates,
            opts.today,
            &progress,
            sales_run.cancel_flag(),
        );
        match result {
            Ok(map) => {
                self.attach_sales(version, Ok(map));
                sales_run.finish(Utc::now());
            }
            Err(_) if sales_run.is_cancelled() => sales_run.cancelled(Utc::now()),
            Err(e) => {
                log::warn!("Sealed sales history failed: {e}");
                let message = public_message(&e);
                self.attach_sales(version, Err(message.clone()));
                sales_run.fail(&message, Utc::now());
            }
        }
    }

    /// Makes `data` the current data; returns its version.
    fn store(&self, data: SealedData) -> u64 {
        let mut slot = self.data.write().unwrap_or_else(PoisonError::into_inner);
        let version = slot.as_ref().map_or(0, |l| l.version) + 1;
        *slot = Some(Arc::new(SealedLoaded {
            data,
            loaded_at: Utc::now(),
            version,
        }));
        version
    }

    /// Adds the sales history to the data of `version` (unless a newer load
    /// replaced it meanwhile).
    fn attach_sales(&self, version: u64, sales: Result<SalesMap, String>) {
        let mut slot = self.data.write().unwrap_or_else(PoisonError::into_inner);
        let Some(current) = slot.as_ref().filter(|l| l.version == version) else {
            return;
        };
        let mut data = current.data.clone();
        match sales {
            Ok(map) => {
                data.sales = Some(map);
                data.sales_error = None;
            }
            Err(e) => {
                data.sales = None;
                data.sales_error = Some(e);
            }
        }
        *slot = Some(Arc::new(SealedLoaded {
            data,
            loaded_at: current.loaded_at,
            version: version + 1,
        }));
    }
}

#[cfg(test)]
#[path = "sealed_tests.rs"]
pub(crate) mod tests;
