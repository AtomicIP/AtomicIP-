//! #1090: IP marketplace search with filters, full-text metadata matching,
//! faceted results and saved searches.
//!
//! Matching and faceting are pure functions over `(IpRecord, metadata)` pairs so
//! they can be tested without the HTTP layer.
//!
//! #1417: listings and saved searches live in an [`IpSearchStore`]. When the
//! server is started with `IP_SEARCH_STORE_PATH`, the store is loaded from a JSON
//! snapshot at that path and every mutation rewrites the snapshot before it
//! succeeds, so the index and saved searches survive a restart. Without the
//! variable the store is in memory only, as before.

use dashmap::DashMap;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};
use utoipa::{IntoParams, ToSchema};

use crate::schemas::IpRecord;

const MAX_PAGE_SIZE: usize = 100;
const DEFAULT_PAGE_SIZE: usize = 20;
const MAX_SAVED_SEARCHES_PER_OWNER: usize = 20;
const MAX_SEARCH_NAME_LENGTH: usize = 64;
const MAX_FIELD_LENGTH: usize = 256;

/// Environment variable naming the JSON snapshot file for the search index (#1417).
pub const STORE_PATH_ENV: &str = "IP_SEARCH_STORE_PATH";

/// Marketplace-facing metadata attached to an IP record. Only the fields
/// search can filter on are stored here; the commitment itself stays on-chain.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct IpSearchMetadata {
    pub title: String,
    #[serde(default)]
    pub description: String,
    pub category: String,
    pub jurisdiction: String,
    /// Asking price in the smallest token unit, if the IP is listed for sale.
    #[serde(default)]
    pub price: Option<u64>,
}

/// Filters accepted by `GET /v1/ip/search` and stored in saved searches.
/// Every field is optional; unset fields do not constrain the result.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema, IntoParams)]
pub struct IpSearchFilters {
    /// Whitespace-separated terms; every term must appear in the metadata.
    pub q: Option<String>,
    pub min_price: Option<u64>,
    pub max_price: Option<u64>,
    /// Inclusive lower bound on the registration timestamp (unix seconds).
    pub registered_after: Option<u64>,
    /// Inclusive upper bound on the registration timestamp (unix seconds).
    pub registered_before: Option<u64>,
    pub category: Option<String>,
    pub jurisdiction: Option<String>,
    /// Page size, capped at 100 (default 20).
    pub limit: Option<usize>,
    /// Number of matches to skip.
    pub offset: Option<usize>,
    /// Include revoked IPs in results and facets (#1389). Admin-only: the
    /// public search route always clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_revoked: Option<bool>,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq)]
pub struct FacetCount {
    pub value: String,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, ToSchema, PartialEq, Default)]
pub struct SearchFacets {
    pub categories: Vec<FacetCount>,
    pub jurisdictions: Vec<FacetCount>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct IpSearchResponse {
    /// Total matches before pagination.
    pub total: usize,
    pub items: Vec<IpRecord>,
    /// Counts over all matches (not just the current page).
    pub facets: SearchFacets,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct SavedSearch {
    pub id: u64,
    pub owner: String,
    pub name: String,
    pub filters: IpSearchFilters,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SaveSearchRequest {
    pub name: String,
    pub filters: IpSearchFilters,
}

/// Durable form of the store: every listing and saved search, plus the next
/// saved-search id, so ids are not reused after a restart (#1417).
#[derive(Debug, Default, Serialize, Deserialize)]
struct Snapshot {
    listings: Vec<(IpRecord, IpSearchMetadata)>,
    saved_searches: Vec<SavedSearch>,
    next_saved_search_id: u64,
}

/// Searchable listings and saved searches, optionally backed by a JSON snapshot (#1417).
///
/// Mutations are serialized by `write_lock`. Each one is written to the snapshot
/// before it is reported as successful, and it is rolled back if the write fails,
/// so a success response always survives a restart.
pub struct IpSearchStore {
    /// Searchable listings keyed by ip_id: the record snapshot plus its metadata.
    listings: DashMap<u64, (IpRecord, IpSearchMetadata)>,
    saved_searches: DashMap<String, Vec<SavedSearch>>,
    next_saved_search_id: AtomicU64,
    write_lock: Mutex<()>,
    path: Option<PathBuf>,
}

impl IpSearchStore {
    /// A store that keeps everything in process memory only.
    pub fn in_memory() -> Self {
        Self {
            listings: DashMap::new(),
            saved_searches: DashMap::new(),
            next_saved_search_id: AtomicU64::new(1),
            write_lock: Mutex::new(()),
            path: None,
        }
    }

    /// Opens the store backed by the snapshot at `path`, loading whatever it holds.
    /// A missing file is an empty store; an unreadable or invalid one is an error,
    /// so the server does not start with an index that silently lost data.
    pub fn open(path: PathBuf) -> Result<Self, String> {
        let mut store = Self::in_memory();
        match std::fs::read(&path) {
            Ok(bytes) => {
                let snapshot: Snapshot = serde_json::from_slice(&bytes)
                    .map_err(|e| format!("invalid IP search snapshot {}: {e}", path.display()))?;
                let mut highest_id = 0;
                for (record, metadata) in snapshot.listings {
                    store.listings.insert(record.ip_id, (record, metadata));
                }
                for saved in snapshot.saved_searches {
                    highest_id = highest_id.max(saved.id);
                    store.saved_searches.entry(saved.owner.clone()).or_default().push(saved);
                }
                let next = snapshot.next_saved_search_id.max(highest_id + 1).max(1);
                store.next_saved_search_id = AtomicU64::new(next);
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(format!("failed reading IP search snapshot: {error}")),
        }
        store.path = Some(path);
        Ok(store)
    }

    fn lock_writes(&self) -> std::sync::MutexGuard<'_, ()> {
        self.write_lock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes the full snapshot to disk. A no-op for in-memory stores.
    fn persist(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut listings: Vec<(IpRecord, IpSearchMetadata)> =
            self.listings.iter().map(|entry| entry.value().clone()).collect();
        listings.sort_by_key(|(record, _)| record.ip_id);
        let mut saved_searches: Vec<SavedSearch> =
            self.saved_searches.iter().flat_map(|entry| entry.value().clone()).collect();
        saved_searches.sort_by_key(|saved| saved.id);
        let snapshot = Snapshot {
            listings,
            saved_searches,
            next_saved_search_id: self.next_saved_search_id.load(Ordering::Relaxed),
        };
        let bytes = serde_json::to_vec(&snapshot)
            .map_err(|e| format!("failed serializing IP search snapshot: {e}"))?;
        write_atomically(path, &bytes)
    }

    /// Indexes (or re-indexes) an IP for search. The record snapshot is stored with
    /// the metadata so search does not depend on any other store. Category and
    /// jurisdiction are normalized to lowercase so facets and filters are
    /// case-insensitive.
    pub fn index_listing(
        &self,
        record: IpRecord,
        mut metadata: IpSearchMetadata,
    ) -> Result<IpSearchMetadata, String> {
        metadata.title = metadata.title.trim().to_string();
        metadata.description = metadata.description.trim().to_string();
        metadata.category = metadata.category.trim().to_ascii_lowercase();
        metadata.jurisdiction = metadata.jurisdiction.trim().to_ascii_lowercase();

        if metadata.title.is_empty() {
            return Err("title must not be empty".to_string());
        }
        if metadata.category.is_empty() || metadata.jurisdiction.is_empty() {
            return Err("category and jurisdiction must not be empty".to_string());
        }
        for field in [&metadata.title, &metadata.description, &metadata.category, &metadata.jurisdiction] {
            if field.len() > MAX_FIELD_LENGTH {
                return Err(format!("metadata fields must be at most {MAX_FIELD_LENGTH} bytes"));
            }
        }

        let _writes = self.lock_writes();
        let ip_id = record.ip_id;
        let previous = self.listings.insert(ip_id, (record, metadata.clone()));
        if let Err(error) = self.persist() {
            match previous {
                Some(previous) => {
                    self.listings.insert(ip_id, previous);
                }
                None => {
                    self.listings.remove(&ip_id);
                }
            }
            return Err(error);
        }
        Ok(metadata)
    }

    /// Every indexed listing, in no particular order. Feed this to [`search`].
    ///
    /// #1390: the stored record snapshot is refreshed from the IP record cache
    /// (the server's view of the on-chain registry) on every read, so owner,
    /// revocation state and timestamp follow transfers and revocations instead of
    /// freezing at index time. When the cache has no entry the last known snapshot
    /// is used.
    pub fn listings(&self) -> Vec<(IpRecord, Option<IpSearchMetadata>)> {
        let ids: Vec<u64> = self.listings.iter().map(|entry| *entry.key()).collect();
        ids.into_iter()
            .filter_map(|ip_id| {
                if let Some(fresh) = crate::cache::get::<IpRecord>(&crate::cache::ip_key(ip_id)) {
                    self.refresh_record(fresh);
                }
                self.listings.get(&ip_id).map(|entry| {
                    let (record, metadata) = entry.value().clone();
                    (record, Some(metadata))
                })
            })
            .collect()
    }

    /// Replaces the record snapshot of an indexed listing with `record` (#1390).
    /// Call this whenever the registry reports a new owner, a revocation or any
    /// other change to an IP. Does nothing if the IP is not indexed. Refreshes are
    /// not written to the snapshot: they come from the registry cache and are
    /// refreshed again on the next read.
    pub fn refresh_record(&self, record: IpRecord) {
        if let Some(mut entry) = self.listings.get_mut(&record.ip_id) {
            entry.value_mut().0 = record;
        }
    }

    /// Search indexed IP listings directly, without cloning the whole index upfront.
    /// Unlike calling `search(&listings(), filters)`, this streams over the
    /// DashMap shard-by-shard and only clones matching records.
    pub fn search_index(&self, filters: &IpSearchFilters) -> Result<IpSearchResponse, String> {
        // #1389: revoked IPs are withdrawn on-chain and stay hidden unless explicitly requested.
        let include_revoked = filters.include_revoked.unwrap_or(false);
        let terms: Vec<String> = filters
            .q
            .as_deref()
            .unwrap_or("")
            .split_whitespace()
            .map(|t| t.to_lowercase())
            .collect();
        let category = filters.category.as_ref().map(|c| c.trim().to_ascii_lowercase());
        let jurisdiction = filters.jurisdiction.as_ref().map(|j| j.trim().to_ascii_lowercase());

        if let (Some(min), Some(max)) = (filters.min_price, filters.max_price) {
            if min > max {
                return Err("min_price must not exceed max_price".to_string());
            }
        }
        if let (Some(after), Some(before)) = (filters.registered_after, filters.registered_before) {
            if after > before {
                return Err("registered_after must not exceed registered_before".to_string());
            }
        }

        let mut matches: Vec<(IpRecord, IpSearchMetadata)> = self
            .listings
            .iter()
            .filter_map(|entry| {
                let (record, meta) = entry.value();

                if record.revoked && !include_revoked {
                    return None;
                }
                if let Some(after) = filters.registered_after {
                    if record.timestamp < after {
                        return None;
                    }
                }
                if let Some(before) = filters.registered_before {
                    if record.timestamp > before {
                        return None;
                    }
                }
                if let Some(min) = filters.min_price {
                    if meta.price.map_or(true, |p| p < min) {
                        return None;
                    }
                }
                if let Some(max) = filters.max_price {
                    if meta.price.map_or(true, |p| p > max) {
                        return None;
                    }
                }
                if let Some(cat) = &category {
                    if &meta.category != cat {
                        return None;
                    }
                }
                if let Some(jur) = &jurisdiction {
                    if &meta.jurisdiction != jur {
                        return None;
                    }
                }
                if !terms.is_empty() {
                    let haystack = format!(
                        "{} {} {} {}",
                        meta.title.to_lowercase(),
                        meta.description.to_lowercase(),
                        meta.category,
                        meta.jurisdiction
                    );
                    if !terms.iter().all(|term| {
                        haystack.split(|c: char| !c.is_alphanumeric()).any(|word| word == term.as_str())
                    }) {
                        return None;
                    }
                }
                Some((record.clone(), meta.clone()))
            })
            .collect();

        matches.sort_by_key(|(record, _)| record.ip_id);

        let facets = SearchFacets {
            categories: facet_counts(matches.iter().map(|(_, m)| m.category.clone())),
            jurisdictions: facet_counts(matches.iter().map(|(_, m)| m.jurisdiction.clone())),
        };

        let total = matches.len();
        let limit = filters.limit.unwrap_or(DEFAULT_PAGE_SIZE).clamp(1, MAX_PAGE_SIZE);
        let offset = filters.offset.unwrap_or(0);
        let items = matches
            .into_iter()
            .skip(offset)
            .take(limit)
            .map(|(record, _)| record)
            .collect();

        Ok(IpSearchResponse { total, items, facets })
    }

    pub fn get_metadata(&self, ip_id: u64) -> Option<IpSearchMetadata> {
        self.listings.get(&ip_id).map(|entry| entry.value().1.clone())
    }

    /// Saves a named search for `owner`. Names must be unique per owner.
    pub fn save_search(
        &self,
        owner: &str,
        name: &str,
        filters: IpSearchFilters,
    ) -> Result<SavedSearch, String> {
        let owner = owner.trim();
        let name = name.trim();
        if owner.is_empty() {
            return Err("owner must not be empty".to_string());
        }
        if name.is_empty() || name.len() > MAX_SEARCH_NAME_LENGTH {
            return Err(format!("name must be 1-{MAX_SEARCH_NAME_LENGTH} characters"));
        }

        let _writes = self.lock_writes();
        let saved = {
            let mut entry = self.saved_searches.entry(owner.to_string()).or_default();
            if entry.iter().any(|s| s.name == name) {
                return Err(format!("a saved search named '{name}' already exists"));
            }
            if entry.len() >= MAX_SAVED_SEARCHES_PER_OWNER {
                return Err(format!("an owner may have at most {MAX_SAVED_SEARCHES_PER_OWNER} saved searches"));
            }
            let saved = SavedSearch {
                id: self.next_saved_search_id.fetch_add(1, Ordering::Relaxed),
                owner: owner.to_string(),
                name: name.to_string(),
                filters,
            };
            entry.push(saved.clone());
            saved
        };
        if let Err(error) = self.persist() {
            if let Some(mut entry) = self.saved_searches.get_mut(owner) {
                entry.retain(|s| s.id != saved.id);
            }
            return Err(error);
        }
        Ok(saved)
    }

    pub fn list_saved_searches(&self, owner: &str) -> Vec<SavedSearch> {
        self.saved_searches
            .get(owner.trim())
            .map(|entry| entry.value().clone())
            .unwrap_or_default()
    }

    /// Removes a saved search. Returns `Ok(false)` if the owner has no search with
    /// that id. If the snapshot cannot be written, the search is restored and the
    /// error is returned, so a 204 is never sent for a deletion that did not persist.
    pub fn delete_saved_search(&self, owner: &str, id: u64) -> Result<bool, String> {
        let owner = owner.trim();
        let _writes = self.lock_writes();
        let removed = {
            let Some(mut entry) = self.saved_searches.get_mut(owner) else {
                return Ok(false);
            };
            let Some(position) = entry.iter().position(|s| s.id == id) else {
                return Ok(false);
            };
            (position, entry.remove(position))
        };
        if let Err(error) = self.persist() {
            if let Some(mut entry) = self.saved_searches.get_mut(owner) {
                let (position, saved) = removed;
                let at = position.min(entry.len());
                entry.insert(at, saved);
            }
            return Err(error);
        }
        Ok(true)
    }

    /// Owner of the saved search with `id`, if it exists. Lets callers tell a
    /// missing search (404) from someone else's (403).
    pub fn saved_search_owner(&self, id: u64) -> Option<String> {
        self.saved_searches
            .iter()
            .find_map(|entry| entry.value().iter().find(|s| s.id == id).map(|s| s.owner.clone()))
    }
}

/// Process-wide store used by the HTTP handlers. Set once at startup by
/// [`init_persistence`]; until then it is an in-memory store.
static STORE: OnceLock<IpSearchStore> = OnceLock::new();

fn store() -> &'static IpSearchStore {
    STORE.get_or_init(IpSearchStore::in_memory)
}

/// Opens the process-wide store from the snapshot at `path` (#1417). Must run
/// before any search or listing is served, because the store cannot be replaced
/// once it is in use.
pub fn init_persistence(path: PathBuf) -> Result<(), String> {
    let opened = IpSearchStore::open(path)?;
    STORE
        .set(opened)
        .map_err(|_| "IP search store was already in use before persistence was configured".to_string())
}

/// Writes `bytes` to `path` through a temporary file, so a crash mid-write
/// leaves the previous snapshot intact.
fn write_atomically(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed creating IP search snapshot directory: {e}"))?;
    }
    let file_name = path
        .file_name()
        .ok_or_else(|| "IP search snapshot path must name a file".to_string())?;
    let temp_path = path.with_file_name(format!("{}.tmp", file_name.to_string_lossy()));
    let mut file = std::fs::File::create(&temp_path)
        .map_err(|e| format!("failed writing IP search snapshot: {e}"))?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|e| format!("failed writing IP search snapshot: {e}"))?;
    std::fs::rename(&temp_path, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp_path);
        format!("failed replacing IP search snapshot: {e}")
    })
}

/// Indexes (or re-indexes) an IP for search. See [`IpSearchStore::index_listing`].
pub fn index_listing(
    record: IpRecord,
    metadata: IpSearchMetadata,
) -> Result<IpSearchMetadata, String> {
    store().index_listing(record, metadata)
}

/// Every indexed listing. See [`IpSearchStore::listings`].
pub fn listings() -> Vec<(IpRecord, Option<IpSearchMetadata>)> {
    store().listings()
}

/// Replaces the record snapshot of an indexed listing. See [`IpSearchStore::refresh_record`].
pub fn refresh_record(record: IpRecord) {
    store().refresh_record(record)
}

/// Search indexed IP listings. See [`IpSearchStore::search_index`].
pub fn search_index(filters: &IpSearchFilters) -> Result<IpSearchResponse, String> {
    store().search_index(filters)
}

pub fn get_metadata(ip_id: u64) -> Option<IpSearchMetadata> {
    store().get_metadata(ip_id)
}

/// Runs `filters` against `records`, returning a page of matches and facet counts
/// computed over every match. Results are ordered by `ip_id` so pagination is stable.
pub fn search(
    records: &[(IpRecord, Option<IpSearchMetadata>)],
    filters: &IpSearchFilters,
) -> IpSearchResponse {
    let terms: Vec<String> = filters
        .q
        .as_deref()
        .unwrap_or("")
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .collect();
    let category = filters.category.as_ref().map(|c| c.trim().to_ascii_lowercase());
    let jurisdiction = filters.jurisdiction.as_ref().map(|j| j.trim().to_ascii_lowercase());

    let include_revoked = filters.include_revoked.unwrap_or(false);

    let mut matches: Vec<&(IpRecord, Option<IpSearchMetadata>)> = records
        .iter()
        .filter(|(record, metadata)| {
            // #1389: revoked IPs are withdrawn on-chain and must not show up
            // in results, totals or facets unless explicitly requested.
            if record.revoked && !include_revoked {
                return false;
            }
            if let Some(after) = filters.registered_after {
                if record.timestamp < after {
                    return false;
                }
            }
            if let Some(before) = filters.registered_before {
                if record.timestamp > before {
                    return false;
                }
            }
            // Anything that depends on metadata excludes records without it.
            let needs_metadata = filters.min_price.is_some()
                || filters.max_price.is_some()
                || category.is_some()
                || jurisdiction.is_some()
                || !terms.is_empty();
            let Some(meta) = metadata else {
                return !needs_metadata;
            };
            if let Some(min) = filters.min_price {
                if meta.price.map_or(true, |p| p < min) {
                    return false;
                }
            }
            if let Some(max) = filters.max_price {
                if meta.price.map_or(true, |p| p > max) {
                    return false;
                }
            }
            if let Some(cat) = &category {
                if &meta.category != cat {
                    return false;
                }
            }
            if let Some(jur) = &jurisdiction {
                if &meta.jurisdiction != jur {
                    return false;
                }
            }
            let haystack = format!(
                "{} {} {} {}",
                meta.title.to_lowercase(),
                meta.description.to_lowercase(),
                meta.category,
                meta.jurisdiction
            );
            terms.iter().all(|term| haystack.split(|c: char| !c.is_alphanumeric()).any(|word| word == term.as_str()))
        })
        .collect();

    matches.sort_by_key(|(record, _)| record.ip_id);

    let facets = SearchFacets {
        categories: facet_counts(matches.iter().filter_map(|(_, m)| m.as_ref().map(|m| m.category.clone()))),
        jurisdictions: facet_counts(matches.iter().filter_map(|(_, m)| m.as_ref().map(|m| m.jurisdiction.clone()))),
    };

    let total = matches.len();
    let limit = filters.limit.unwrap_or(DEFAULT_PAGE_SIZE).clamp(1, MAX_PAGE_SIZE);
    let offset = filters.offset.unwrap_or(0);
    let items = matches
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(record, _)| record.clone())
        .collect();

    IpSearchResponse { total, items, facets }
}

fn facet_counts(values: impl Iterator<Item = String>) -> Vec<FacetCount> {
    let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for value in values {
        *counts.entry(value).or_insert(0) += 1;
    }
    let mut facets: Vec<FacetCount> = counts
        .into_iter()
        .map(|(value, count)| FacetCount { value, count })
        .collect();
    // Most common first; ties keep alphabetical order from the BTreeMap.
    facets.sort_by(|a, b| b.count.cmp(&a.count));
    facets
}

/// Saves a named search for `owner`. See [`IpSearchStore::save_search`].
pub fn save_search(owner: &str, name: &str, filters: IpSearchFilters) -> Result<SavedSearch, String> {
    store().save_search(owner, name, filters)
}

pub fn list_saved_searches(owner: &str) -> Vec<SavedSearch> {
    store().list_saved_searches(owner)
}

/// Removes a saved search. See [`IpSearchStore::delete_saved_search`].
pub fn delete_saved_search(owner: &str, id: u64) -> Result<bool, String> {
    store().delete_saved_search(owner, id)
}

/// Owner of the saved search with `id`, if it exists. See [`IpSearchStore::saved_search_owner`].
pub fn saved_search_owner(id: u64) -> Option<String> {
    store().saved_search_owner(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(ip_id: u64, timestamp: u64) -> IpRecord {
        IpRecord {
            ip_id,
            owner: "GOWNER".to_string(),
            commitment_hash: format!("hash-{ip_id}"),
            timestamp,
            revoked: false,
            feature_fingerprints: Vec::new(),
        }
    }

    fn meta(title: &str, description: &str, category: &str, jurisdiction: &str, price: Option<u64>) -> IpSearchMetadata {
        IpSearchMetadata {
            title: title.to_string(),
            description: description.to_string(),
            category: category.to_string(),
            jurisdiction: jurisdiction.to_string(),
            price,
        }
    }

    fn dataset() -> Vec<(IpRecord, Option<IpSearchMetadata>)> {
        vec![
            (record(1, 100), Some(meta("Solar Cell", "thin film photovoltaic", "energy", "us", Some(500)))),
            (record(2, 200), Some(meta("Battery Pack", "lithium solar storage", "energy", "ng", Some(1500)))),
            (record(3, 300), Some(meta("Gear Train", "precision gearbox", "mechanical", "us", None))),
            (record(4, 400), None),
        ]
    }

    fn ids(resp: &IpSearchResponse) -> Vec<u64> {
        resp.items.iter().map(|r| r.ip_id).collect()
    }

    fn temp_snapshot(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("ip-search-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn inverted_price_range_is_rejected() {
        let f = IpSearchFilters { min_price: Some(1000), max_price: Some(500), ..Default::default() };
        assert!(search_index(&f).is_err());
        let err = search_index(&f).unwrap_err();
        assert!(err.contains("min_price"), "expected min_price in error: {err}");
    }

    #[test]
    fn inverted_date_range_is_rejected() {
        let f = IpSearchFilters { registered_after: Some(300), registered_before: Some(100), ..Default::default() };
        assert!(search_index(&f).is_err());
        let err = search_index(&f).unwrap_err();
        assert!(err.contains("registered_after"), "expected registered_after in error: {err}");
    }

    #[test]
    fn empty_filters_return_everything_including_unindexed_records() {
        let resp = search(&dataset(), &IpSearchFilters::default());
        assert_eq!(resp.total, 4);
        assert_eq!(ids(&resp), vec![1, 2, 3, 4]);
    }

    #[test]
    fn price_range_excludes_records_without_price() {
        let f = IpSearchFilters { min_price: Some(400), max_price: Some(1000), ..Default::default() };
        assert_eq!(ids(&search(&dataset(), &f)), vec![1]);
    }

    #[test]
    fn registration_date_bounds_are_inclusive() {
        let f = IpSearchFilters { registered_after: Some(200), registered_before: Some(300), ..Default::default() };
        assert_eq!(ids(&search(&dataset(), &f)), vec![2, 3]);
    }

    #[test]
    fn category_and_jurisdiction_are_case_insensitive() {
        let f = IpSearchFilters { category: Some("ENERGY".into()), jurisdiction: Some("Us".into()), ..Default::default() };
        assert_eq!(ids(&search(&dataset(), &f)), vec![1]);
    }

    #[test]
    fn full_text_requires_every_term_in_metadata() {
        let f = IpSearchFilters { q: Some("solar storage".into()), ..Default::default() };
        assert_eq!(ids(&search(&dataset(), &f)), vec![2]);
        let f = IpSearchFilters { q: Some("solar".into()), ..Default::default() };
        assert_eq!(ids(&search(&dataset(), &f)), vec![1, 2]);
    }

    #[test]
    fn facets_count_all_matches_not_just_the_page() {
        let f = IpSearchFilters { limit: Some(1), ..Default::default() };
        let resp = search(&dataset(), &f);
        assert_eq!(resp.items.len(), 1);
        assert_eq!(resp.total, 4);
        assert_eq!(
            resp.facets.categories,
            vec![
                FacetCount { value: "energy".into(), count: 2 },
                FacetCount { value: "mechanical".into(), count: 1 },
            ]
        );
        assert_eq!(resp.facets.jurisdictions.iter().map(|f| f.count).sum::<usize>(), 3);
    }

    #[test]
    fn pagination_is_stable_and_capped() {
        let f = IpSearchFilters { limit: Some(2), offset: Some(2), ..Default::default() };
        assert_eq!(ids(&search(&dataset(), &f)), vec![3, 4]);

        let f = IpSearchFilters { limit: Some(10_000), ..Default::default() };
        assert_eq!(search(&dataset(), &f).items.len(), 4);
    }

    #[test]
    fn metadata_validation_normalizes_and_rejects_blanks() {
        let stored = index_listing(record(9001, 1), meta("  Widget ", "", " Tools ", "US", Some(10))).unwrap();
        assert_eq!(stored.title, "Widget");
        assert_eq!(stored.category, "tools");
        assert_eq!(stored.jurisdiction, "us");
        assert_eq!(get_metadata(9001), Some(stored));
        assert!(index_listing(record(9002, 1), meta("  ", "", "tools", "us", None)).is_err());
        assert!(index_listing(record(9003, 1), meta("x", "", "", "us", None)).is_err());
    }

    #[test]
    fn saved_searches_are_per_owner_unique_and_deletable() {
        let owner = "GSAVER-TEST-1090";
        let f = IpSearchFilters { q: Some("solar".into()), ..Default::default() };
        let saved = save_search(owner, "solar deals", f.clone()).unwrap();
        assert!(save_search(owner, "solar deals", f.clone()).is_err());
        assert!(save_search("GOTHER-TEST-1090", "solar deals", f.clone()).is_ok());

        assert_eq!(list_saved_searches(owner), vec![saved.clone()]);
        assert_eq!(delete_saved_search(owner, saved.id), Ok(true));
        assert_eq!(delete_saved_search(owner, saved.id), Ok(false));
        assert!(list_saved_searches(owner).is_empty());
    }

    #[test]
    fn saved_search_name_length_is_enforced() {
        let long = "n".repeat(MAX_SEARCH_NAME_LENGTH + 1);
        assert!(save_search("GLEN-TEST-1090", &long, IpSearchFilters::default()).is_err());
        assert!(save_search("", "ok", IpSearchFilters::default()).is_err());
    }

    // ── Durability across restarts (#1417) ────────────────────────────────────

    #[test]
    fn listings_and_saved_searches_survive_a_restart() {
        let path = temp_snapshot("restart");
        let filters = IpSearchFilters { q: Some("solar".into()), ..Default::default() };
        let first_id;
        {
            let store = IpSearchStore::open(path.clone()).unwrap();
            store.index_listing(record(1, 100), meta("Solar Cell", "thin film", "energy", "us", Some(500))).unwrap();
            store.index_listing(record(2, 200), meta("Battery", "lithium storage", "energy", "ng", None)).unwrap();
            first_id = store.save_search("GRESTART", "solar", filters.clone()).unwrap().id;
            let removed = store.save_search("GRESTART", "temporary", filters.clone()).unwrap();
            assert_eq!(store.delete_saved_search("GRESTART", removed.id), Ok(true));
        }

        // A fresh store reads everything back from disk: the index is rebuilt.
        let reopened = IpSearchStore::open(path.clone()).unwrap();
        let resp = reopened
            .search_index(&IpSearchFilters { q: Some("lithium".into()), ..Default::default() })
            .unwrap();
        assert_eq!(ids(&resp), vec![2]);
        assert_eq!(reopened.get_metadata(1).unwrap().title, "Solar Cell");
        assert_eq!(reopened.list_saved_searches("GRESTART").len(), 1);
        assert_eq!(reopened.list_saved_searches("GRESTART")[0].id, first_id);
        assert_eq!(reopened.saved_search_owner(first_id).as_deref(), Some("GRESTART"));

        // Ids are never reused after a restart, even for a search deleted before it.
        let next = reopened.save_search("GRESTART", "after restart", filters).unwrap();
        assert!(next.id > first_id + 1, "id {} reused a deleted id", next.id);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn missing_snapshot_opens_as_an_empty_store() {
        let path = temp_snapshot("missing");
        let store = IpSearchStore::open(path.clone()).unwrap();
        assert!(store.search_index(&IpSearchFilters::default()).unwrap().items.is_empty());
        assert!(!path.exists(), "opening must not create the snapshot");
    }

    #[test]
    fn corrupt_snapshot_fails_to_open_instead_of_dropping_data() {
        let path = temp_snapshot("corrupt");
        std::fs::write(&path, b"{ not json").unwrap();
        let err = IpSearchStore::open(path.clone()).err().expect("corrupt snapshot must be rejected");
        assert!(err.contains("invalid IP search snapshot"), "unexpected error: {err}");
        let _ = std::fs::remove_file(&path);
    }

    /// A store whose snapshot path is a directory, so every write fails at rename.
    fn store_with_unwritable_snapshot(name: &str) -> (IpSearchStore, PathBuf) {
        let blocker = temp_snapshot(name);
        std::fs::create_dir_all(&blocker).unwrap();
        let mut store = IpSearchStore::in_memory();
        store.path = Some(blocker.clone());
        (store, blocker)
    }

    #[test]
    fn failed_snapshot_write_rolls_back_the_mutation() {
        let (store, blocker) = store_with_unwritable_snapshot("rollback");

        assert!(store.index_listing(record(7, 1), meta("Lost", "", "tools", "us", None)).is_err());
        assert!(store.get_metadata(7).is_none(), "unsaved listing must not stay visible");

        assert!(store.save_search("GROLLBACK", "unsaved", IpSearchFilters::default()).is_err());
        assert!(store.list_saved_searches("GROLLBACK").is_empty());
        let _ = std::fs::remove_dir_all(&blocker);
    }

    #[test]
    fn failed_delete_write_restores_the_saved_search() {
        let (mut store, blocker) = store_with_unwritable_snapshot("delete-rollback");
        store.path = None;
        let saved = store.save_search("GKEEP", "keep me", IpSearchFilters::default()).unwrap();
        store.path = Some(blocker.clone());

        assert!(store.delete_saved_search("GKEEP", saved.id).is_err());
        assert_eq!(store.list_saved_searches("GKEEP"), vec![saved]);
        let _ = std::fs::remove_dir_all(&blocker);
    }
}
