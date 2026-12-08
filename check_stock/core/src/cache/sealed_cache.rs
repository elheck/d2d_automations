//! Persistent cache of the sealed EV's MTGJSON data.
//!
//! - The sealed catalog (reduced from the 12 MB `SetList.json`) is rebuilt
//!   after [`CATALOG_MAX_AGE_SECS`] or on a forced refresh.
//! - Set files (booster configurations and cards, reduced from one
//!   `{SET}.json` each) are re-downloaded after [`SET_MAX_AGE_SECS`], after
//!   [`INCOMPLETE_SET_MAX_AGE_SECS`] while some of their cards that packs or
//!   products need lack a Cardmarket id (new sets get mapped over days), or
//!   on a forced refresh (owner's decision, 2026-12-08).
//! - Prices are never cached here.
//!
//! The cache is user-writable and therefore untrusted: set codes pass
//! [`set_file_name`] before touching the filesystem, and everything read
//! back is validated again (the same bounds as a download).

use crate::api::mtgjson::{is_safe_set_code, set_file_name, SealedCatalog, SetData};
use mtg_common::FileCache;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Bump when a cached format changes; older files are fetched again.
pub const SEALED_CACHE_SCHEMA: u32 = 1;
/// The sealed catalog is rebuilt after this many seconds (7 days).
pub const CATALOG_MAX_AGE_SECS: i64 = 7 * 24 * 60 * 60;
/// A set file is re-downloaded after this many seconds (30 days).
pub const SET_MAX_AGE_SECS: i64 = 30 * 24 * 60 * 60;
/// … or after this many (1 day) while cards in it lack a Cardmarket id.
pub const INCOMPLETE_SET_MAX_AGE_SECS: i64 = 24 * 60 * 60;
/// Timestamps further in the future than this are treated as invalid.
const MAX_CLOCK_SKEW_SECS: i64 = 24 * 60 * 60;
const CATALOG_FILE: &str = "catalog.json";
const STATUS_FILE: &str = "set_status.json";

/// The cached sealed catalog.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CachedCatalog {
    pub schema: u32,
    pub fetched_at_unix: i64,
    pub catalog: SealedCatalog,
}

/// One cached set file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CachedSet {
    pub schema: u32,
    pub fetched_at_unix: i64,
    pub data: SetData,
}

#[derive(Serialize, Deserialize)]
struct SetStatus {
    schema: u32,
    /// Sets with needed cards that lack a Cardmarket id.
    incomplete: BTreeSet<String>,
}

fn age_ok(fetched_at: i64, now: i64, max_age: i64) -> bool {
    (-MAX_CLOCK_SKEW_SECS..=max_age).contains(&(now - fetched_at))
}

/// True when the cached catalog is missing, from another schema, older than
/// [`CATALOG_MAX_AGE_SECS`] or dated in the future.
pub fn needs_catalog_rebuild(cached: Option<&CachedCatalog>, now_unix: i64) -> bool {
    cached.is_none_or(|c| {
        c.schema != SEALED_CACHE_SCHEMA
            || !age_ok(c.fetched_at_unix, now_unix, CATALOG_MAX_AGE_SECS)
    })
}

/// True when a set file must be downloaded again (see the module docs).
pub fn needs_set_refresh(
    cached: Option<&CachedSet>,
    incomplete: bool,
    now_unix: i64,
    force: bool,
) -> bool {
    let max_age = if incomplete {
        INCOMPLETE_SET_MAX_AGE_SECS
    } else {
        SET_MAX_AGE_SECS
    };
    force
        || cached.is_none_or(|c| {
            c.schema != SEALED_CACHE_SCHEMA || !age_ok(c.fetched_at_unix, now_unix, max_age)
        })
}

/// Sealed catalog + set files under `<cache root>/mtgjson_sealed_v1/`.
pub struct SealedCache {
    files: FileCache,
    set_files: FileCache,
}

impl SealedCache {
    /// Folder of this cache inside the application's cache root.
    pub const DIR_NAME: &'static str = "mtgjson_sealed_v1";

    /// The cache inside the application's cache root.
    pub fn in_root(cache_root: &Path) -> Self {
        Self::with_dir(cache_root.join(Self::DIR_NAME))
    }

    /// A cache rooted at the given directory (used by tests).
    pub fn with_dir(root: PathBuf) -> Self {
        Self {
            set_files: FileCache::new(root.join("sets")),
            files: FileCache::new(root),
        }
    }

    /// The cached catalog, or `None` if missing, unreadable or invalid.
    pub fn load_catalog(&self) -> Option<CachedCatalog> {
        let bytes = self.files.read(CATALOG_FILE)?;
        match serde_json::from_slice::<CachedCatalog>(&bytes) {
            Ok(c) if c.catalog.validate().is_ok() => Some(c),
            Ok(_) | Err(_) => {
                log::warn!("Ignoring invalid sealed catalog cache");
                None
            }
        }
    }

    /// Writes the catalog (best-effort).
    pub fn store_catalog(&self, catalog: &CachedCatalog) {
        match serde_json::to_vec(catalog) {
            Ok(bytes) => self.files.write(CATALOG_FILE, &bytes),
            Err(e) => log::warn!("Failed to serialize the sealed catalog: {e}"),
        }
    }

    fn set_path(code: &str) -> Option<String> {
        Some(format!("{}.json", set_file_name(code)?))
    }

    /// A cached set file, or `None` if missing, unsafe-named, unreadable,
    /// invalid or of another set.
    pub fn load_set(&self, code: &str) -> Option<CachedSet> {
        let bytes = self.set_files.read(&Self::set_path(code)?)?;
        match serde_json::from_slice::<CachedSet>(&bytes) {
            Ok(c) if c.data.code.eq_ignore_ascii_case(code) && c.data.validate().is_ok() => Some(c),
            Ok(_) | Err(_) => {
                log::warn!("Ignoring invalid cached set file {code:?}");
                None
            }
        }
    }

    /// Writes a set file if its code is safe and its data valid. Returns
    /// whether it was written.
    pub fn store_set(&self, set: &CachedSet) -> bool {
        let Some(path) = Self::set_path(&set.data.code) else {
            return false;
        };
        if set.data.validate().is_err() {
            return false;
        }
        match serde_json::to_vec(set) {
            Ok(bytes) => {
                self.set_files.write(&path, &bytes);
                true
            }
            Err(e) => {
                log::warn!("Failed to serialize set file {:?}: {e}", set.data.code);
                false
            }
        }
    }

    /// Sets marked incomplete by the last load (unsafe codes dropped).
    pub fn load_incomplete(&self) -> BTreeSet<String> {
        self.files
            .read(STATUS_FILE)
            .and_then(|bytes| serde_json::from_slice::<SetStatus>(&bytes).ok())
            .filter(|s| s.schema == SEALED_CACHE_SCHEMA)
            .map(|s| {
                s.incomplete
                    .into_iter()
                    .filter(|c| is_safe_set_code(c))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Remembers which sets are incomplete (best-effort).
    pub fn store_incomplete(&self, incomplete: &BTreeSet<String>) {
        let status = SetStatus {
            schema: SEALED_CACHE_SCHEMA,
            incomplete: incomplete.clone(),
        };
        match serde_json::to_vec(&status) {
            Ok(bytes) => self.files.write(STATUS_FILE, &bytes),
            Err(e) => log::warn!("Failed to serialize the set status: {e}"),
        }
    }
}

#[cfg(test)]
#[path = "sealed_cache_tests.rs"]
mod tests;
