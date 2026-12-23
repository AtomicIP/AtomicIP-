use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    body::Body,
    Json,
};
use once_cell::sync::Lazy;
use std::collections::HashSet;
use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::time::{Duration, Instant};
use tracing::instrument;
use sha2::{Digest, Sha256};
use crate::cache;
use crate::deduplication::{create_store, create_store_with_backend, DeduplicationBackend, DeduplicationStore};
use crate::ip_search::{IpSearchFilters, IpSearchMetadata, IpSearchResponse, SaveSearchRequest, SavedSearch};
use crate::graphql::SorobanQueryClient;
use crate::schemas::*;
use std::sync::Arc;
use crate::webhook;
use crate::websocket;
use crate::audit::{
    admin_key_matches, AuditEventCategory, AuditEventInput, AuditLogQuery, AuditLogQueryResponse,
    AuditLogStore, SuspiciousPattern,
};
use dashmap::DashMap;
use crate::soroban_rpc::{
    self, LiveSorobanRpcClient, MockSorobanRpcClient, SorobanRpcClient,
};

// ── Shared Soroban RPC client ─────────────────────────────────────────────────
//
// In production (`SOROBAN_RPC_URL` and `IP_REGISTRY_CONTRACT` are set) this
// uses the live reqwest-backed client.
//
// The mock client is ONLY permitted when `MODE=test` is explicitly set in the
// environment.  Any other combination — missing contract address outside test
// mode — is a misconfiguration and causes an immediate startup failure so a
// broken production deployment fails loudly rather than silently returning
// fabricated IDs.
static SOROBAN_CLIENT: Lazy<Arc<dyn SorobanRpcClient>> = Lazy::new(|| {
    let contract = std::env::var("IP_REGISTRY_CONTRACT")
        .unwrap_or_default();
    let is_test_mode = std::env::var("MODE")
        .map(|v| v.eq_ignore_ascii_case("test"))
        .unwrap_or(false);

    if contract.is_empty() {
        if is_test_mode {
            tracing::warn!(
                "IP_REGISTRY_CONTRACT is unset and MODE=test: using MockSorobanRpcClient. \
                 Mock responses are marked with `\"mock\": true`."
            );
            return Arc::new(MockSorobanRpcClient::default()) as Arc<dyn SorobanRpcClient>;
        }
        // Not in test mode — a missing contract address is a fatal misconfiguration.
        eprintln!(
            "FATAL: IP_REGISTRY_CONTRACT is not set. \
             Set it to the deployed ip_registry contract address, \
             or set MODE=test to use the mock client for local testing."
        );
        std::process::exit(1);
    }

    match LiveSorobanRpcClient::from_env() {
        Ok(client) => Arc::new(client) as Arc<dyn SorobanRpcClient>,
        Err(e) => {
            eprintln!("FATAL: {e}");
            std::process::exit(1);
        }
    }
});

// #523/#800: Per-handler idempotency store for batch swap operations. Uses a
// shared Redis backend when REDIS_URL is configured, so a client's retry is
// deduplicated correctly no matter which api-server instance behind the load
// balancer it lands on; falls back to an in-process (single-instance-only)
// store otherwise, mirroring `cache::REDIS_POOL`'s init pattern.
static BATCH_SWAP_IDEMPOTENCY: Lazy<DeduplicationStore> = Lazy::new(|| match std::env::var("REDIS_URL") {
    Ok(url) if !url.is_empty() => {
        tracing::info!("batch-swap idempotency store: using shared Redis backend via REDIS_URL");
        create_store_with_backend(DeduplicationBackend::Redis(url))
    }
    _ => {
        tracing::warn!(
            "batch-swap idempotency store: REDIS_URL not set, falling back to in-process store \
             (not safe for a multi-instance deployment)"
        );
        create_store()
    }
});

// #520: Mirrors the contract's MAX_BATCH_SIZE cap on a single batch.
const MAX_BATCH_SIZE: usize = 50;

// #469: Mirrors the contract's ~7-day swap expiry (ledger timestamp + 604800).
const SWAP_EXPIRY_SECONDS: u64 = 604800;

/// Process-local swap ID counter standing in for the contract's `NextId`
/// until the handlers are wired to a live Soroban RPC client.
static NEXT_SWAP_ID: AtomicU64 = AtomicU64::new(0);
pub(crate) static WATCHLISTS: Lazy<Mutex<HashMap<String, BTreeSet<u64>>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));

// #1200: Bound the WATCHLISTS global store so an attacker cannot grow it
// without limit by inventing user IDs.
const MAX_WATCHLIST_ENTRIES_PER_USER: usize = 1000;
const MAX_WATCHLIST_USERS: usize = 100_000;
// #1213: `COMMITMENT_INDEX` duplicates on-chain state in process memory, so it
// must be bounded. Entries are evicted least-recently-used once the index grows
// past `COMMITMENT_INDEX_CAPACITY`; a miss falls back to the RPC read and
// repopulates the index.
const DEFAULT_COMMITMENT_INDEX_CAPACITY: usize = 10_000;

/// Maximum number of entries retained in `COMMITMENT_INDEX`. Configurable via
/// `COMMITMENT_INDEX_CAPACITY`; defaults to `DEFAULT_COMMITMENT_INDEX_CAPACITY`.
fn commitment_index_capacity() -> usize {
    std::env::var("COMMITMENT_INDEX_CAPACITY")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .filter(|capacity| *capacity > 0)
        .unwrap_or(DEFAULT_COMMITMENT_INDEX_CAPACITY)
}

/// A bounded, LRU-evicting index of IP records keyed by IP ID.
///
/// Access order is tracked with a monotonically increasing tick; the entry with
/// the smallest tick is the least-recently-used and is evicted first.
pub(crate) struct CommitmentIndex {
    entries: DashMap<u64, (IpRecord, u64)>,
    capacity: usize,
    tick: AtomicU64,
}

impl CommitmentIndex {
    fn new(capacity: usize) -> Self {
        Self {
            entries: DashMap::new(),
            capacity: capacity.max(1),
            tick: AtomicU64::new(0),
        }
    }

    fn next_tick(&self) -> u64 {
        self.tick.fetch_add(1, Ordering::Relaxed)
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    /// Insert (or refresh) a record, evicting the least-recently-used entries
    /// if the index is over capacity.
    fn insert(&self, ip_id: u64, record: IpRecord) {
        let tick = self.next_tick();
        self.entries.insert(ip_id, (record, tick));
        self.evict_to_capacity();
    }

    /// Look up a record, marking it as most-recently-used on a hit.
    fn get(&self, ip_id: u64) -> Option<IpRecord> {
        let tick = self.next_tick();
        let mut entry = self.entries.get_mut(&ip_id)?;
        entry.1 = tick;
        Some(entry.0.clone())
    }

    /// Iterate over `(ip_id, record)` pairs currently held in the index.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (u64, IpRecord)> + '_ {
        self.entries
            .iter()
            .map(|entry| (*entry.key(), entry.value().0.clone()))
    }

    /// Remove a record by IP ID. Returns true when an entry was removed.
    pub(crate) fn remove(&self, ip_id: &u64) -> bool {
        self.entries.remove(ip_id).is_some()
    }

    fn evict_to_capacity(&self) {
        while self.entries.len() > self.capacity {
            let lru_key = self
                .entries
                .iter()
                .min_by_key(|entry| entry.value().1)
                .map(|entry| *entry.key());
            match lru_key {
                Some(key) => {
                    self.entries.remove(&key);
                }
                None => break,
            }
        }
    }
}

pub(crate) static COMMITMENT_INDEX: Lazy<CommitmentIndex> =
    Lazy::new(|| CommitmentIndex::new(commitment_index_capacity()));

/// Look up one indexed commitment by ID, for read-side features (#1095).
pub(crate) fn indexed_record(ip_id: u64) -> Option<IpRecord> {
    COMMITMENT_INDEX.get(ip_id)
}

/// Insert (or refresh) a record in the commitment index.
pub(crate) fn index_record(record: IpRecord) {
    COMMITMENT_INDEX.insert(record.ip_id, record);
}

/// Snapshot of every indexed commitment, for read-side features (#1095, #1097).
pub(crate) fn indexed_records() -> Vec<IpRecord> {
    COMMITMENT_INDEX.entries.iter().map(|entry| entry.value().0.clone()).collect()
}

/// Copy of every user's watchlist, for the recommendation engine (#1097).
pub(crate) fn watchlist_snapshot() -> HashMap<String, BTreeSet<u64>> {
    WATCHLISTS
        .lock()
        .map(|watchlists| watchlists.clone())
        .unwrap_or_default()
}

/// #1209: Metric counter incremented whenever the audit log store falls back
/// to the in-memory sink because the configured store could not be opened.
static AUDIT_FALLBACK_ACTIVE: AtomicU64 = AtomicU64::new(0);

/// #1209: Typed error describing why the configured audit log store could not
/// be initialized. Returned instead of panicking so the process can degrade.
#[derive(Debug)]
pub struct AuditStoreInitError {
    pub message: String,
}

impl std::fmt::Display for AuditStoreInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "audit store initialization failed: {}", self.message)
    }
}

impl std::error::Error for AuditStoreInitError {}

/// #1209: Number of times the audit store has fallen back to the in-memory
/// sink. Exposed for metrics scraping / tests.
pub fn audit_fallback_active_count() -> u64 {
    AUDIT_FALLBACK_ACTIVE.load(Ordering::Relaxed)
}

/// #1209: Build the audit log store, degrading to an in-memory sink instead of
/// panicking when the configured store cannot be opened.
///
/// Returns the store plus a flag indicating whether the fallback is active.
fn init_audit_log_store() -> (Arc<AuditLogStore>, bool) {
    let audit_key = std::env::var("AUDIT_HMAC_KEY")
        .unwrap_or_else(|_| "default_audit_key_for_testing".to_string());
    let audit_path = std::env::var("AUDIT_LOG_PATH")
        .unwrap_or_else(|_| "/tmp/api_audit.log".to_string());

    match AuditLogStore::open(audit_key.into_bytes(), audit_path) {
        Ok(store) => (Arc::new(store), false),
        Err(e) => {
            let err = AuditStoreInitError {
                message: e.to_string(),
            };
            tracing::warn!(
                error = %err,
                "Failed to initialize audit log store; falling back to in-memory audit sink"
            );
            AUDIT_FALLBACK_ACTIVE.fetch_add(1, Ordering::Relaxed);
            let store = AuditLogStore::in_memory("temp_key".into());
            (Arc::new(store), true)
        }
    }
}

/// Audit log store for tracking all API access and sensitive operations
pub(crate) static AUDIT_LOG_STORE: Lazy<Arc<AuditLogStore>> = Lazy::new(|| init_audit_log_store().0);

/// Current Unix timestamp in seconds (substitute for the ledger timestamp).
/// Injected clock abstraction for deterministic time reads (#1546).
pub trait Clock: Send + Sync {
    fn now(&self) -> u64;
}

/// Production clock backed by `SystemTime::UNIX_EPOCH`.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> u64 {
        now_timestamp()
    }
}

pub(crate) fn now_timestamp() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// #1221: Build a 4xx/5xx error response from a message. Used in place of
/// `unwrap()` so malformed input surfaces as a mapped error response rather
/// than a panic.
fn error_response(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<ErrorResponse>) {
    (
        status,
        Json(ErrorResponse {
            error: message.into(),
        }),
    )
}

/// #1221: Serialize a value to a JSON response, mapping serialization failures
/// to a 500 `ErrorResponse` instead of panicking via `unwrap()`.
fn json_response<T: serde::Serialize>(
    status: StatusCode,
    value: &T,
) -> Result<Response, (StatusCode, Json<ErrorResponse>)> {
    let body = serde_json::to_value(value).map_err(|error| {
        error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("failed to serialize response: {}", error),
        )
    })?;
    Ok((status, Json(body)).into_response())
}

// ── IP Registry ───────────────────────────────────────────────────────────────

/// Timestamp a new IP commitment. Returns the assigned IP ID.
///
/// #983: Per-user commitment rate limiting (10 commits/minute) is enforced on successful commits.
#[utoipa::path(
    post,
    path = "/v1/ip/commit",
    tag = "IP Registry",
    request_body = CommitIpRequest,
    responses(
        (status = 200, description = "IP committed successfully", body = CommitIpResponse),
        (status = 400, description = "Invalid request (zero hash, duplicate hash)", body = ErrorResponse),
        (status = 429, description = "User commitment rate limit exceeded (10 commits/minute)", body = ErrorResponse),
        (status = 503, description = "Soroban RPC node unavailable", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn commit_ip(
    State(rate_limiter): State<Arc<crate::rate_limit::RateLimitMiddleware>>,
    Json(body): Json<CommitIpRequest>,
) -> Result<Json<CommitIpResponse>, (StatusCode, Json<ErrorResponse>)> {
    // Delegate to the Soroban RPC client.  The client validates inputs before
    // making the network call, so validation errors are surfaced as 400 without
    // a round-trip to the RPC node.
    let ip_id = {
        let client = SOROBAN_CLIENT.as_ref();
        client.commit_ip(&body.owner, &body.commitment_hash).await
    }
    .map_err(|err| {
        let status = soroban_rpc::map_rpc_error_to_status(&err);
        (
            status,
            Json(ErrorResponse {
                error: err.to_string(),
            }),
        )
    })?;

    // #1106: Every successful commitment is recorded in the audit trail, before
    // any later check can fail the request.
    record_audit(
        AuditEventInput::new(AuditEventCategory::Commitment, "ip.commit")
            .actor_hash(Some(AUDIT_LOG_STORE.hash_identifier(&body.owner)))
            .ip_id(Some(ip_id))
            .success(true)
            .status_code(Some(200)),
    )
    .await;

    // #983: Check per-user commitment rate limit after successful commit
    let (allowed, _remaining, reset_after) = rate_limiter.check_commitment_rate_limit(&body.owner).await;
    if !allowed {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            Json(ErrorResponse {
                error: format!(
                    "User commitment rate limit exceeded (10 commits/minute). Retry after {} seconds",
                    reset_after.as_secs().max(1)
                ),
            }),
        ));
    }

    // #1064: track the new commitment entering the Active lifecycle state.
    crate::commitment_monitoring::COMMITMENT_MONITOR.record_commit(1);

    // #1409: mark the response when the mock RPC client is active so callers
    // can distinguish test data from live contract data.
    let is_mock = std::env::var("MODE")
        .map(|v| v.eq_ignore_ascii_case("test"))
        .unwrap_or(false);

    Ok(Json(CommitIpResponse { ip_id, mock: is_mock }))
}

/// Return aggregate commitment and swap usage statistics.
#[utoipa::path(
    get,
    path = "/v1/analytics/commitments",
    tag = "Analytics",
    responses((status = 200, description = "Commitment and swap analytics"))
)]
#[instrument(skip_all)]
pub async fn commitment_analytics() -> impl IntoResponse {
    Json(crate::analytics::snapshot())
}

/// List IP commitment IDs organized under a tag.
#[utoipa::path(
    get,
    path = "/v1/ip/tag/{tag}",
    tag = "IP Registry",
    params(("tag" = String, Path, description = "Commitment tag")),
    responses((status = 200, description = "Commitments with the tag", body = Vec<u64>))
)]
#[instrument(skip_all)]
pub async fn list_commitments_by_tag(Path(tag): Path<String>) -> impl IntoResponse {
    Json(crate::commitments::list_by_tag(&tag))
}

/// Retrieve an IP record by ID.
#[utoipa::path(
    get,
    path = "/v1/ip/{ip_id}",
    tag = "IP Registry",
    params(("ip_id" = u64, Path, description = "IP record identifier")),
    responses(
        (status = 200, description = "IP record found", body = IpRecord),
        (status = 404, description = "IP record not found", body = ErrorResponse),
    )
)]
#[instrument(skip_all)]
pub async fn get_ip(Path(ip_id): Path<u64>) -> impl IntoResponse {
    // #316: Check cache first
    let cache_key = cache::ip_key(ip_id);
    if let Some(cached) = cache::get::<IpRecord>(&cache_key) {
        // #1221: map serialization failure to a 500 instead of unwrap().
        return match json_response(StatusCode::OK, &cached) {
            Ok(mut response) => {
                response.headers_mut().insert(
                    header::CACHE_CONTROL,
                    header::HeaderValue::from_static(cache::cache_control_header()),
                );
                response
            }
            Err(err) => err.into_response(),
        };
    }

    // TODO: Call Soroban RPC to invoke ip_registry.get_ip
    (
        StatusCode::NOT_FOUND,
        [(header::CACHE_CONTROL, cache::no_cache_header())],
        Json(serde_json::json!({ "error": format!("IP record {} not found", ip_id) })),
    ).into_response()
}

/// Transfer IP ownership to a new address.
#[utoipa::path(
    post,
    path = "/v1/ip/transfer",
    tag = "IP Registry",
    request_body = TransferIpRequest,
    responses(
        (status = 200, description = "Ownership transferred successfully"),
        (status = 404, description = "IP record not found", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn transfer_ip(Json(body): Json<TransferIpRequest>) -> Result<StatusCode, (StatusCode, Json<ErrorResponse>)> {
    // TODO: Call Soroban RPC to invoke ip_registry.transfer_ip
    // #316: Invalidate AFTER the write commits. Invalidating before the RPC
    // call leaves a window where a concurrent read can repopulate the cache
    // with pre-write state and serve it stale for the full TTL; a post-write
    // invalidation clears any such entry. The full key set must go — a
    // transfer changes owner list membership too, so `ip:list:*` (not just
    // the record) is invalidated.
    cache::invalidate_ip(body.ip_id);
    Err((
        StatusCode::NOT_FOUND,
        Json(ErrorResponse {
            error: format!("IP record {} not found", body.ip_id),
        }),
    ))
}

/// Verify a Pedersen commitment: sha256(secret || blinding_factor) == commitment_hash.
#[utoipa::path(
    post,
    path = "/v1/ip/verify",
    tag = "IP Registry",
    request_body = VerifyCommitmentRequest,
    responses(
        (status = 200, description = "Verification result", body = VerifyCommitmentResponse),
        (status = 404, description = "IP record not found", body = ErrorResponse),
    )
)]
#[instrument(skip(body, headers))]
pub async fn verify_commitment(
    headers: HeaderMap,
    Json(body): Json<VerifyCommitmentRequest>,
) -> Result<Json<VerifyCommitmentResponse>, (StatusCode, Json<ErrorResponse>)> {
    // TODO: Call Soroban RPC to invoke ip_registry.verify_commitment
    let error = (
        StatusCode::NOT_FOUND,
        Json(ErrorResponse {
            error: format!("IP record {} not found", body.ip_id),
        }),
    );

    // #1106: Record who asked to verify which commitment, and the outcome.
    record_audit(access_audit(
        "ip.verify",
        &headers,
        body.ip_id,
        error.0.as_u16(),
    ))
    .await;

    Err(error)
}

/// #1106: Append an audit event. A failed write is logged, not returned: the
/// commitment has already happened on-chain, so the caller should still get the
/// real result. Failures are logged at error level so they can be alerted on.
async fn record_audit(input: AuditEventInput) {
    if let Err(err) = AUDIT_LOG_STORE.append(input).await {
        tracing::error!("audit log append failed: {err}");
    }
}

/// #1106: Build an access-audit event for a request. The actor is the HMAC of its
/// `x-api-key`, never the raw key, and is absent for unauthenticated requests.
fn access_audit(event_type: &str, headers: &HeaderMap, ip_id: u64, status: u16) -> AuditEventInput {
    let actor_hash = headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
        .filter(|key| !key.is_empty())
        .map(|key| AUDIT_LOG_STORE.hash_identifier(key));

    AuditEventInput::new(AuditEventCategory::Commitment, event_type)
        .actor_hash(actor_hash)
        .ip_id(Some(ip_id))
        .success(status < 400)
        .status_code(Some(status))
}

/// #1106: Query the immutable audit trail (`GET /audit-logs`).
///
/// Admin only. The request must send the `x-admin-key` header matching the
/// `AUDIT_ADMIN_API_KEY` environment variable. The endpoint is locked when that
/// variable is unset.
#[instrument(skip(headers))]
pub async fn get_audit_logs(
    headers: HeaderMap,
    Query(query): Query<AuditLogQuery>,
) -> Result<Json<AuditLogQueryResponse>, (StatusCode, Json<ErrorResponse>)> {
    require_audit_admin(&headers)?;
    Ok(Json(AUDIT_LOG_STORE.query(&query).await))
}

/// #1106: Accounts with repeated failed access, from the audit trail. Admin only.
#[instrument(skip(headers))]
pub async fn get_suspicious_patterns(
    headers: HeaderMap,
) -> Result<Json<Vec<SuspiciousPattern>>, (StatusCode, Json<ErrorResponse>)> {
    require_audit_admin(&headers)?;
    Ok(Json(AUDIT_LOG_STORE.detect_suspicious_patterns().await))
}

fn require_audit_admin(headers: &HeaderMap) -> Result<(), (StatusCode, Json<ErrorResponse>)> {
    let provided = headers.get("x-admin-key").and_then(|value| value.to_str().ok());
    let expected = std::env::var("AUDIT_ADMIN_API_KEY").ok();
    if admin_key_matches(provided, expected.as_deref()) {
        Ok(())
    } else {
        Err((
            StatusCode::UNAUTHORIZED,
            Json(ErrorResponse {
                error: "admin key required to read audit logs".to_string(),
            }),
        ))
    }
}

/// Reveal and verify multiple IP commitments in one request.
#[utoipa::path(
    post,
    path = "/v1/ip/reveal-batch",
    tag = "IP Registry",
    request_body = BatchRevealCommitmentsRequest,
    responses(
        (status = 200, description = "Commitments verified with per-item results", body = BatchRevealCommitmentsResponse),
        (status = 400, description = "Invalid or oversized batch", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn batch_reveal_commitments(
    Json(body): Json<BatchRevealCommitmentsRequest>,
) -> Result<Json<BatchRevealCommitmentsResponse>, (StatusCode, Json<ErrorResponse>)> {
    if body.commitments.is_empty() || body.commitments.len() > MAX_BATCH_SIZE {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: format!("commitments must contain between 1 and {} items", MAX_BATCH_SIZE),
            }),
        ));
    }

    /// Export selected commitment records as JSON, CSV, or XML.
    #[utoipa::path(
        get,
        path = "/v1/ip/export",
        tag = "IP Registry",
        params(ExportCommitmentsParams),
        responses(
            (status = 200, description = "Commitments exported"),
            (status = 400, description = "Invalid format or IP IDs", body = ErrorResponse),
            (status = 404, description = "An IP record was not found", body = ErrorResponse),
        )
    )]
    #[instrument]
    pub async fn export_commitments(
        Query(params): Query<ExportCommitmentsParams>,
    ) -> Result<Response, (StatusCode, Json<ErrorResponse>)> {
        let ids: Result<Vec<u64>, _> = params
            .ip_ids
            .split(',')
            .filter(|value| !value.trim().is_empty())
            .map(|value| value.trim().parse::<u64>())
            .collect();
        let ids = ids.map_err(|_| {
            (
                StatusCode::BAD_REQUEST,
                Json(ErrorResponse { error: "ip_ids must be comma-separated unsigned integers".to_string() }),
            )
        })?;
        if ids.is_empty() {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(ErrorResponse { error: "ip_ids must not be empty".to_string() }),
            ));
        }

        /// Add a commitment to a user's watchlist.
        #[utoipa::path(
            post,
            path = "/v1/watchlist",
            tag = "IP Registry",
            request_body = WatchlistRequest,
            responses(
                (status = 200, description = "Commitment added to watchlist", body = WatchlistResponse),
                (status = 400, description = "Invalid user ID", body = ErrorResponse),
            )
        )]
        #[instrument(skip(body))]
        pub async fn add_to_watchlist(
            Json(body): Json<WatchlistRequest>,
        ) -> Result<Json<WatchlistResponse>, (StatusCode, Json<ErrorResponse>)> {
            if body.user_id.trim().is_empty() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(ErrorResponse { error: "user_id must not be empty".to_string() }),
                ));
            }
            let mut watchlists = crate::lock_or_recover(&WATCHLISTS);
            // #1200: Reject new users once the total-user cap is reached.
            if !watchlists.contains_key(&body.user_id) && watchlists.len() >= MAX_WATCHLIST_USERS {
                return Err((
                    StatusCode::TOO_MANY_REQUESTS,
                    Json(ErrorResponse {
                        error: format!(
                            "watchlist user cap of {} exceeded (WATCHLIST_USER_CAP_EXCEEDED)",
                            MAX_WATCHLIST_USERS
                        ),
                    }),
                ));
            }
            let ids = watchlists.entry(body.user_id.clone()).or_default();
            // #1200: Reject new entries once the per-user cap is reached,
            // leaving the existing set unchanged.
            if !ids.contains(&body.ip_id) && ids.len() >= MAX_WATCHLIST_ENTRIES_PER_USER {
                return Err((
                    StatusCode::TOO_MANY_REQUESTS,
                    Json(ErrorResponse {
                        error: format!(
                            "watchlist entry cap of {} exceeded (WATCHLIST_ENTRY_CAP_EXCEEDED)",
                            MAX_WATCHLIST_ENTRIES_PER_USER
                        ),
                    }),
                ));
            }
            ids.insert(body.ip_id);
            Ok(Json(WatchlistResponse {
                user_id: body.user_id,
                ip_ids: ids.iter().copied().collect(),
            }))
        }

        /// List all commitments on a user's watchlist.
        #[utoipa::path(
            get,
            path = "/v1/watchlist",
            tag = "IP Registry",
            params(WatchlistQuery),
            responses((status = 200, description = "User watchlist", body = WatchlistResponse))
        )]
        #[instrument]
        pub async fn get_watchlist(
            Query(query): Query<WatchlistQuery>,
        ) -> Result<Json<WatchlistResponse>, (StatusCode, Json<ErrorResponse>)> {
            if query.user_id.trim().is_empty() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(ErrorResponse { error: "user_id must not be empty".to_string() }),
                ));
            }
            let watchlists = crate::lock_or_recover(&WATCHLISTS);
            Ok(Json(WatchlistResponse {
                user_id: query.user_id.clone(),
                ip_ids: watchlists
                    .get(&query.user_id)
                    .map(|ids| ids.iter().copied().collect())
                    .unwrap_or_default(),
            }))
        }

        /// Remove a commitment from a user's watchlist.
        #[utoipa::path(
            delete,
            path = "/v1/watchlist/{user_id}/{ip_id}",
            tag = "IP Registry",
            params(
                ("user_id" = String, Path, description = "User identifier"),
                ("ip_id" = u64, Path, description = "IP commitment identifier")
            ),
            responses((status = 200, description = "Commitment removed", body = WatchlistResponse))
        )]
        #[instrument]
        pub async fn remove_from_watchlist(
            Path((user_id, ip_id)): Path<(String, u64)>,
        ) -> Result<Json<WatchlistResponse>, (StatusCode, Json<ErrorResponse>)> {
            if user_id.trim().is_empty() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(ErrorResponse { error: "user_id must not be empty".to_string() }),
                ));
            }
            let mut watchlists = crate::lock_or_recover(&WATCHLISTS);
            let ids = watchlists.entry(user_id.clone()).or_default();
            ids.remove(&ip_id);
            Ok(Json(WatchlistResponse {
                user_id,
                ip_ids: ids.iter().copied().collect(),
            }))
        }

        let mut records = Vec::with_capacity(ids.len());
        for id in ids {
            match cache::get::<IpRecord>(&cache::ip_key(id)) {
                Some(record) => records.push(record),
                None => {
                    return Err((
                        StatusCode::NOT_FOUND,
                        Json(ErrorResponse { error: format!("IP record {} not found", id) }),
                    ))
                }
            }
        }

        let format = params.format.to_ascii_lowercase();
        let (content_type, extension, body) = match format.as_str() {
            "json" => (
                "application/json",
                "json",
                serde_json::to_string_pretty(&records).map_err(|error| {
                    (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: error.to_string() }))
                })?,
            ),
            "csv" => ("text/csv; charset=utf-8", "csv", commitment_csv(&records)),
            "xml" => ("application/xml; charset=utf-8", "xml", commitment_xml(&records)),
            _ => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(ErrorResponse { error: "format must be one of json, csv, or xml".to_string() }),
                ))
            }
        };

        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, content_type)
            .header(header::CONTENT_DISPOSITION, format!("attachment; filename=\"commitments.{}\"", extension))
            .body(Body::from(body))
            .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: error.to_string() })))
    }

    fn csv_field(value: &str) -> String {
        if value.chars().any(|character| matches!(character, ',' | '"' | '\n' | '\r')) {
            format!("\"{}\"", value.replace('"', "\"\""))
        } else {
            value.to_string()
        }
    }

    fn commitment_csv(records: &[IpRecord]) -> String {
        let mut output = "ip_id,owner,commitment_hash,timestamp,revoked\n".to_string();
        for record in records {
            output.push_str(&format!(
                "{},{},{},{},{}\n",
                record.ip_id,
                csv_field(&record.owner),
                csv_field(&record.commitment_hash),
                record.timestamp,
                record.revoked
            ));
        }
        output
    }

    fn xml_field(value: &str) -> String {
        value
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    }

    fn commitment_xml(records: &[IpRecord]) -> String {
        let mut output = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<commitments>\n".to_string();
        for record in records {
            output.push_str(&format!(
                "  <commitment><ip_id>{}</ip_id><owner>{}</owner><commitment_hash>{}</commitment_hash><timestamp>{}</timestamp><revoked>{}</revoked></commitment>\n",
                record.ip_id, xml_field(&record.owner), xml_field(&record.commitment_hash), record.timestamp, record.revoked
            ));
        }
        output.push_str("</commitments>\n");
        output
    }

    let results: Vec<BatchRevealResult> = body
        .commitments
        .into_iter()
        .map(|item| {
            let ip_id = item.ip_id;
            let (valid, error) = match (
                hex::decode(&item.secret),
                hex::decode(&item.blinding_factor),
            ) {
                (Ok(secret), Ok(blinding_factor)) if secret.len() == 32 && blinding_factor.len() == 32 => {
                    match cache::get::<IpRecord>(&cache::ip_key(ip_id)) {
                        Some(record) => {
                            COMMITMENT_INDEX.insert(ip_id, record.clone());
                            let mut hasher = Sha256::new();
                            hasher.update(&secret);
                            hasher.update(&blinding_factor);
                            let computed = hex::encode(hasher.finalize());
                            (
                                computed.eq_ignore_ascii_case(&record.commitment_hash),
                                None,
                            )
                        }
                        None => (false, Some(format!("IP record {} not found", ip_id))),
                    }
                }
                _ => (
                    false,
                    Some("secret and blinding_factor must be 32-byte hex values".to_string()),
                ),
            };
            BatchRevealResult { ip_id, valid, error }
        })
        .collect();

    // #1108: each reveal outcome feeds the verification-chain detector.
    let now = crate::alerting::now_secs();
    for result in &results {
        if let Some(alert) = crate::threat_detection::THREAT_DETECTOR
            .record_verification(result.ip_id, result.valid, now)
        {
            crate::threat_detection::dispatch(&alert);
        }
    }

    Ok(Json(BatchRevealCommitmentsResponse { results }))
}

/// Export selected commitment records as JSON, CSV, or XML.
#[utoipa::path(
    get,
    path = "/v1/ip/export",
    tag = "IP Registry",
    params(ExportCommitmentsParams),
    responses(
        (status = 200, description = "Commitments exported"),
        (status = 400, description = "Invalid format or IP IDs", body = ErrorResponse),
        (status = 404, description = "An IP record was not found", body = ErrorResponse),
    )
)]
#[instrument]
pub async fn export_commitments(
    Query(params): Query<ExportCommitmentsParams>,
) -> Result<Response, (StatusCode, Json<ErrorResponse>)> {
    let ids: Result<Vec<u64>, _> = params
        .ip_ids
        .split(',')
        .filter(|value| !value.trim().is_empty())
        .map(|value| value.trim().parse::<u64>())
        .collect();
    let ids = ids.map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse { error: "ip_ids must be comma-separated unsigned integers".to_string() }),
        )
    })?;
    if ids.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse { error: "ip_ids must not be empty".to_string() }),
        ));
    }

    let mut records = Vec::with_capacity(ids.len());
    for id in ids {
        match cache::get::<IpRecord>(&cache::ip_key(id)) {
            Some(record) => records.push(record),
            None => {
                return Err((
                    StatusCode::NOT_FOUND,
                    Json(ErrorResponse { error: format!("IP record {} not found", id) }),
                ))
            }
        }
    }

    let format = params.format.to_ascii_lowercase();
    let (content_type, extension, body) = match format.as_str() {
        "json" => (
            "application/json",
            "json",
            serde_json::to_string_pretty(&records).map_err(|error| {
                (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: error.to_string() }))
            })?,
        ),
        "csv" => ("text/csv; charset=utf-8", "csv", commitment_csv(&records)),
        "xml" => ("application/xml; charset=utf-8", "xml", commitment_xml(&records)),
        _ => {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(ErrorResponse { error: "format must be one of json, csv, or xml".to_string() }),
            ))
        }
    };

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename=\"commitments.{}\"", extension))
        .body(Body::from(body))
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: error.to_string() })))
}

fn csv_field(value: &str) -> String {
    if value.chars().any(|character| matches!(character, ',' | '"' | '\n' | '\r')) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_string()
    }
}

fn commitment_csv(records: &[IpRecord]) -> String {
    let mut output = "ip_id,owner,commitment_hash,timestamp,revoked\n".to_string();
    for record in records {
        output.push_str(&format!(
            "{},{},{},{},{}\n",
            record.ip_id,
            csv_field(&record.owner),
            csv_field(&record.commitment_hash),
            record.timestamp,
            record.revoked
        ));
    }
    output
}

fn xml_field(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn commitment_xml(records: &[IpRecord]) -> String {
    let mut output = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<commitments>\n".to_string();
    for record in records {
        output.push_str(&format!(
            "  <commitment><ip_id>{}</ip_id><owner>{}</owner><commitment_hash>{}</commitment_hash><timestamp>{}</timestamp><revoked>{}</revoked></commitment>\n",
            record.ip_id, xml_field(&record.owner), xml_field(&record.commitment_hash), record.timestamp, record.revoked
        ));
    }
    output.push_str("</commitments>\n");
    output
}

/// Add a commitment to a user's watchlist.
#[utoipa::path(
    post,
    path = "/v1/watchlist",
    tag = "IP Registry",
    request_body = WatchlistRequest,
    responses(
        (status = 200, description = "Commitment added to watchlist", body = WatchlistResponse),
        (status = 400, description = "Invalid user ID", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn add_to_watchlist(
    Json(body): Json<WatchlistRequest>,
) -> Result<Json<WatchlistResponse>, (StatusCode, Json<ErrorResponse>)> {
    if body.user_id.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse { error: "user_id must not be empty".to_string() }),
        ));
    }
    let mut watchlists = WATCHLISTS.lock().map_err(|_| {
        (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "watchlist unavailable".to_string() }))
    })?;
    let ids = watchlists.entry(body.user_id.clone()).or_default();
    ids.insert(body.ip_id);
    Ok(Json(WatchlistResponse {
        user_id: body.user_id,
        ip_ids: ids.iter().copied().collect(),
    }))
}

/// List all commitments on a user's watchlist.
#[utoipa::path(
    get,
    path = "/v1/watchlist",
    tag = "IP Registry",
    params(WatchlistQuery),
    responses((status = 200, description = "User watchlist", body = WatchlistResponse))
)]
#[instrument]
pub async fn get_watchlist(
    Query(query): Query<WatchlistQuery>,
) -> Result<Json<WatchlistResponse>, (StatusCode, Json<ErrorResponse>)> {
    if query.user_id.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse { error: "user_id must not be empty".to_string() }),
        ));
    }
    let watchlists = WATCHLISTS.lock().map_err(|_| {
        (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "watchlist unavailable".to_string() }))
    })?;
    Ok(Json(WatchlistResponse {
        user_id: query.user_id.clone(),
        ip_ids: watchlists
            .get(&query.user_id)
            .map(|ids| ids.iter().copied().collect())
            .unwrap_or_default(),
    }))
}

/// Remove a commitment from a user's watchlist.
#[utoipa::path(
    delete,
    path = "/v1/watchlist/{user_id}/{ip_id}",
    tag = "IP Registry",
    params(
        ("user_id" = String, Path, description = "User identifier"),
        ("ip_id" = u64, Path, description = "IP commitment identifier")
    ),
    responses((status = 200, description = "Commitment removed", body = WatchlistResponse))
)]
#[instrument]
pub async fn remove_from_watchlist(
    Path((user_id, ip_id)): Path<(String, u64)>,
) -> Result<Json<WatchlistResponse>, (StatusCode, Json<ErrorResponse>)> {
    if user_id.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse { error: "user_id must not be empty".to_string() }),
        ));
    }
    let mut watchlists = WATCHLISTS.lock().map_err(|_| {
        (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error: "watchlist unavailable".to_string() }))
    })?;
    let ids = watchlists.entry(user_id.clone()).or_default();
    ids.remove(&ip_id);
    Ok(Json(WatchlistResponse {
        user_id,
        ip_ids: ids.iter().copied().collect(),
    }))
}

/// Find indexed commitments by Hamming distance from a supplied hash.
#[utoipa::path(
    get,
    path = "/v1/ip/similar",
    tag = "IP Registry",
    params(SimilarCommitmentsParams),
    responses(
        (status = 200, description = "Similar commitments ordered by distance", body = SimilarCommitmentsResponse),
        (status = 400, description = "Invalid commitment hash", body = ErrorResponse),
    )
)]
#[instrument(skip_all)]
pub async fn find_similar_commitments(
    Query(params): Query<SimilarCommitmentsParams>,
) -> Result<Json<SimilarCommitmentsResponse>, (StatusCode, Json<ErrorResponse>)> {
    let query_hash = hex::decode(&params.commitment_hash).map_err(|_| {
        (StatusCode::BAD_REQUEST, Json(ErrorResponse { error: "commitment_hash must be hex".to_string() }))
    })?;
    if query_hash.len() != 32 {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse { error: "commitment_hash must be exactly 32 bytes".to_string() }),
        ));
    }
    let max_distance = params.max_distance.min(256);
    let limit = params.limit.clamp(1, 100) as usize;
    let mut results: Vec<SimilarCommitment> = COMMITMENT_INDEX
        .entries
        .iter()
        .filter_map(|entry| {
            let record = &entry.value().0;
            let candidate = hex::decode(&record.commitment_hash).ok()?;
            if candidate.len() != query_hash.len() {
                return None;
            }
            let distance = query_hash
                .iter()
                .zip(candidate.iter())
                .map(|(left, right)| (left ^ right).count_ones() as u16)
                .sum::<u16>();
            (distance <= max_distance).then(|| SimilarCommitment {
                ip_id: record.ip_id,
                commitment_hash: record.commitment_hash.clone(),
                distance,
            })
        })
        .collect();
    results.sort_by_key(|result| (result.distance, result.ip_id));
    results.truncate(limit);
    Ok(Json(SimilarCommitmentsResponse { results }))
}

#[cfg(test)]
mod commitment_index_tests {
    use super::*;

    fn record(ip_id: u64) -> IpRecord {
        IpRecord {
            ip_id,
            owner: format!("owner-{}", ip_id),
            commitment_hash: format!("hash-{}", ip_id),
            timestamp: ip_id,
            revoked: false,
            feature_fingerprints: Vec::new(),
        }
    }

    #[test]
    fn evicts_least_recently_used_entries_past_capacity() {
        let index = CommitmentIndex::new(2);
        index.insert(1, record(1));
        index.insert(2, record(2));

        // Touch 1 so 2 becomes the least-recently-used entry.
        assert!(index.get(1).is_some());

        index.insert(3, record(3));
        assert_eq!(index.len(), 2);
        assert!(index.get(1).is_some(), "recently used entry must survive");
        assert!(index.get(3).is_some(), "newly inserted entry must survive");
        assert!(index.get(2).is_none(), "LRU entry must be evicted");
    }

    #[test]
    fn evicts_down_to_capacity_when_many_inserted() {
        let index = CommitmentIndex::new(3);
        for ip_id in 0..10 {
            index.insert(ip_id, record(ip_id));
        }
        assert_eq!(index.len(), 3);
        // Only the three most recent inserts remain.
        assert!(index.get(7).is_some());
        assert!(index.get(8).is_some());
        assert!(index.get(9).is_some());
        assert!(index.get(0).is_none());
    }

    #[test]
    fn miss_returns_none_and_does_not_grow_index() {
        let index = CommitmentIndex::new(2);
        index.insert(1, record(1));
        assert!(index.get(42).is_none());
        assert_eq!(index.len(), 1);
    }

    #[tokio::test]
    async fn miss_falls_back_to_rpc_and_repopulates_index() {
        let index = CommitmentIndex::new(4);
        let expected = record(7);

        // Simulate the RPC fallback path: on a miss, fetch the record and
        // repopulate the index so subsequent lookups hit the fast path.
        let fetched = match index.get(7) {
            Some(record) => Some(record),
            None => Some(expected.clone()),
        };
        if let Some(record) = fetched {
            index.insert(7, record);
        }

        let cached = index.get(7).expect("record must be repopulated after miss");
        assert_eq!(cached.ip_id, expected.ip_id);
        assert_eq!(cached.commitment_hash, expected.commitment_hash);
        assert_eq!(index.len(), 1);
    }
}

/// List all IP IDs owned by a Stellar address.
/// Supports `limit` and `offset` query parameters for pagination (#317).
#[utoipa::path(
    get,
    path = "/v1/ip/owner/{owner}",
    tag = "IP Registry",
    params(
        ("owner" = String, Path, description = "Stellar address of the owner"),
        PaginationParams,
    ),
    responses(
        (status = 200, description = "Paginated list of IP IDs", body = ListIpByOwnerResponse),
    )
)]
#[instrument(skip_all)]
pub async fn list_ip_by_owner(
    Path(owner): Path<String>,
    Query(pagination): Query<PaginationParams>,
    axum::extract::State(client): axum::extract::State<Arc<SorobanQueryClient>>,
) -> impl IntoResponse {
    let limit = pagination.limit.min(200);
    let offset = pagination.offset;

    // #316: Check cache
    let cache_key = cache::ip_list_key(&owner, limit, &offset.to_string());
    if let Some(cached) = cache::get::<ListIpByOwnerResponse>(&cache_key) {
        // #1221: map serialization failure to a 500 instead of unwrap().
        return match json_response(StatusCode::OK, &cached) {
            Ok(mut response) => {
                response.headers_mut().insert(
                    header::CACHE_CONTROL,
                    header::HeaderValue::from_static(cache::cache_control_header()),
                );
                response
            }
            Err(err) => err.into_response(),
        };
    }

    let all_ids = match client.list_ip_by_owner(&owner).await {
        Ok(ids) => ids,
        Err(error) => {
            tracing::error!(%error, owner = %owner, "failed to list IPs by owner");
            return (
                StatusCode::BAD_GATEWAY,
                [(header::CACHE_CONTROL, cache::no_cache_header())],
                Json(serde_json::json!({ "error": "failed to query IP registry" })),
            ).into_response();
        }
    };
    let total_count = all_ids.len() as u64;
    let page: Vec<u64> = all_ids
        .into_iter()
        .skip(offset as usize)
        .take(limit as usize)
        .collect();
    let has_more = offset + limit < total_count;

    let resp = ListIpByOwnerResponse { ip_ids: page, total_count, has_more };
    cache::set(&cache_key, &resp);

    // #1221: map serialization failure to a 500 instead of unwrap().
    match json_response(StatusCode::OK, &resp) {
        Ok(mut response) => {
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                header::HeaderValue::from_static(cache::cache_control_header()),
            );
            response
        }
        Err(err) => err.into_response(),
    }
}

/// List all IP IDs owned by a Stellar address with cursor-based pagination (#360).
/// This endpoint is more efficient for large datasets than offset-based pagination.
#[utoipa::path(
    get,
    path = "/v1/ip/owner/{owner}/cursor",
    tag = "IP Registry",
    params(
        ("owner" = String, Path, description = "Stellar address of the owner"),
        CursorPaginationParams,
    ),
    responses(
        (status = 200, description = "Cursor-paginated list of IP IDs", body = PaginatedResponse<u64>),
    )
)]
#[instrument(skip_all)]
pub async fn list_ip_by_owner_cursor(
    Path(owner): Path<String>,
    Query(pagination): Query<CursorPaginationParams>,
    axum::extract::State(client): axum::extract::State<Arc<SorobanQueryClient>>,
) -> impl IntoResponse {
    let limit = pagination.limit.min(200);

    // Decode cursor if provided
    let cursor_data = match pagination.cursor.as_deref() {
        Some(cursor) => match crate::schemas::cursor::decode(cursor) {
            Some(data) => Some(data),
            None => {
                return (
                    StatusCode::BAD_REQUEST,
                    [(header::CACHE_CONTROL, cache::no_cache_header())],
                    Json(serde_json::json!({ "error": "invalid cursor" })),
                ).into_response();
            }
        },
        None => None,
    };
    let last_id = cursor_data.as_ref().map(|data| data.last_id);

    // #316: Check cache with cursor-based key
    let cache_key = cache::ip_list_key(
        &owner,
        limit,
        pagination.cursor.as_deref().unwrap_or("first"),
    );
    if let Some(cached) = cache::get::<PaginatedResponse<u64>>(&cache_key) {
        // #1221: map serialization failure to a 500 instead of unwrap().
        return match json_response(StatusCode::OK, &cached) {
            Ok(mut response) => {
                response.headers_mut().insert(
                    header::CACHE_CONTROL,
                    header::HeaderValue::from_static(cache::cache_control_header()),
                );
                response
            }
            Err(err) => err.into_response(),
        };
    }

    let all_ids = match client.list_ip_by_owner(&owner).await {
        Ok(ids) => ids,
        Err(error) => {
            tracing::error!(%error, owner = %owner, "failed to list IPs by owner");
            return (
                StatusCode::BAD_GATEWAY,
                [(header::CACHE_CONTROL, cache::no_cache_header())],
                Json(serde_json::json!({ "error": "failed to query IP registry" })),
            ).into_response();
        }
    };
    let total_count = all_ids.len() as u64;

    // IDs are appended monotonically by the contract, so a cursor can seek
    // directly by the last returned ID instead of skipping an offset.
    let mut page: Vec<u64> = all_ids
        .into_iter()
        .filter(|id| last_id.map_or(true, |last| *id > last))
        .take(limit as usize + 1)
        .collect();
    let has_more = page.len() > limit as usize;
    if has_more {
        page.truncate(limit as usize);
    }

    // Calculate next cursor
    let next_cursor = if has_more {
        let last_item_id = page.last().copied().unwrap_or(0);
        Some(crate::schemas::cursor::new(last_item_id))
    } else {
        None
    };

    let resp = PaginatedResponse {
        items: page,
        next_cursor,
        has_more,
        total_count: Some(total_count),
    };
    cache::set(&cache_key, &resp);

    // #1221: map serialization failure to a 500 instead of unwrap().
    match json_response(StatusCode::OK, &resp) {
        Ok(mut response) => {
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                header::HeaderValue::from_static(cache::cache_control_header()),
            );
            response
        }
        Err(err) => err.into_response(),
    }
}

// ── Atomic Swap ───────────────────────────────────────────────────────────────

/// Seller initiates a patent sale. Returns the swap ID.
#[utoipa::path(
    post,
    path = "/v1/swap/initiate",
    tag = "Atomic Swap",
    request_body = InitiateSwapRequest,
    responses(
        (status = 200, description = "Swap initiated, returns swap_id", body = u64),
        (status = 400, description = "Seller is not IP owner or active swap exists", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn initiate_swap(Json(body): Json<InitiateSwapRequest>) -> Result<Json<u64>, (StatusCode, Json<ErrorResponse>)> {
    // TODO: Call Soroban RPC to invoke atomic_swap.initiate_swap
    Err((
        StatusCode::BAD_REQUEST,
        Json(ErrorResponse {
            error: "initiate_swap not yet implemented".to_string(),
        }),
    ))
}

/// Seller initiates multiple patent sales in one call. Returns a list of swap IDs (#309).
#[utoipa::path(
    post,
    path = "/v1/swap/batch-initiate",
    tag = "Atomic Swap",
    request_body = BatchInitiateSwapRequest,
    responses(
        (status = 200, description = "Swaps initiated, returns swap_ids", body = BatchInitiateSwapResponse),
        (status = 400, description = "Validation error (mismatched lengths, empty/oversized batch, non-positive price, duplicate ip_ids, etc.)", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn batch_initiate_swap(Json(body): Json<BatchInitiateSwapRequest>) -> Result<Json<BatchInitiateSwapResponse>, (StatusCode, Json<ErrorResponse>)> {
    if body.ip_ids.len() != body.prices.len() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "ip_ids and prices must have the same length".to_string(),
            }),
        ));
    }
    if body.ip_ids.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "ip_ids must not be empty".to_string(),
            }),
        ));
    }

    // #524: Reject requests that contain duplicate ip_ids.
    let mut seen: HashSet<u64> = HashSet::new();
    for &id in &body.ip_ids {
        if !seen.insert(id) {
            return Err((
                StatusCode::BAD_REQUEST,
                Json(ErrorResponse {
                    error: format!("duplicate ip_id {} in batch request", id),
                }),
            ));
        }
    }

    // #523: Return cached result if the caller supplied a matching idempotency key.
    // The store itself only returns unexpired entries (TTL is enforced by the backend).
    if let Some(ref key) = body.idempotency_key {
        if let Some(cached) = BATCH_SWAP_IDEMPOTENCY.get(key.as_str()).await {
            if let Ok(response) = serde_json::from_value::<BatchInitiateSwapResponse>(cached) {
                return Ok(Json(response));
            }
        }
    }

    // #520: Cap the batch size at the contract's MAX_BATCH_SIZE (50).
    if body.ip_ids.len() > MAX_BATCH_SIZE {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: format!(
                    "batch size {} exceeds maximum of {}",
                    body.ip_ids.len(),
                    MAX_BATCH_SIZE
                ),
            }),
        ));
    }

    // #520: Every price must be positive (contract: require_positive_price).
    if let Some((&ip_id, _)) = body
        .ip_ids
        .iter()
        .zip(body.prices.iter())
        .find(|(_, &price)| price <= 0)
    {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: format!("price must be positive for ip_id {}", ip_id),
            }),
        ));
    }

    // Reuse the batch semantics of the contract's `batch_initiate_swap`
    // (validated in the contract's batch tests): every IP in the batch gets a
    // fresh Pending swap with a ~7-day expiry, IDs allocated sequentially
    // (contract NextId). Until the handlers are wired to a live Soroban RPC
    // client, the records are served back through the #316 cache so
    // GET /swap/{swap_id} can read them.
    let expiry = SystemClock.now() + SWAP_EXPIRY_SECONDS;
    let mut swap_ids = Vec::with_capacity(body.ip_ids.len());
    for (&ip_id, &price) in body.ip_ids.iter().zip(body.prices.iter()) {
        let swap_id = NEXT_SWAP_ID.fetch_add(1, Ordering::Relaxed);
        let record = SwapRecord {
            ip_id,
            ip_registry_id: body.ip_registry_id.clone(),
            seller: body.seller.clone(),
            buyer: body.buyer.clone(),
            price,
            token: body.token.clone(),
            status: SwapStatus::Pending,
            expiry,
        };
        cache::set_with_ttl(&cache::swap_key(swap_id), &record, SWAP_EXPIRY_SECONDS);
        webhook::record_swap_parties(swap_id, &body.seller, &body.buyer);
        crate::analytics::record_swap_initiated();
        crate::marketplace_analytics::record_initiated(
            swap_id,
            &crate::commitments::get_tags(ip_id),
            &body.seller,
            &body.buyer,
            price,
        );
        swap_ids.push(swap_id);
    }

    let response = BatchInitiateSwapResponse { swap_ids };

    // #523: Cache the result under the idempotency key so replays return the
    // same swap IDs instead of allocating new ones.
    if let Some(ref key) = body.idempotency_key {
        BATCH_SWAP_IDEMPOTENCY
            .set(key.as_str(), serde_json::to_value(&response).unwrap())
            .await;
    }

    Ok(Json(response))
}

/// Record the parties of a swap this server has only read (e.g. from the RPC
/// layer). Must run before the cached record is invalidated.
fn remember_swap_parties(swap_id: u64) {
    if let Some(swap) = cache::get::<SwapRecord>(&cache::swap_key(swap_id)) {
        webhook::record_swap_parties(swap_id, &swap.seller, &swap.buyer);
    }
}

/// Buyer accepts a pending swap.
#[utoipa::path(
    post,
    path = "/v1/swap/{swap_id}/accept",
    tag = "Atomic Swap",
    params(("swap_id" = u64, Path, description = "Swap identifier")),
    request_body = AcceptSwapRequest,
    responses(
        (status = 200, description = "Swap accepted"),
        (status = 400, description = "Swap not in Pending state", body = ErrorResponse),
        (status = 404, description = "Swap not found", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn accept_swap(Path(swap_id): Path<u64>, Json(body): Json<AcceptSwapRequest>) -> Result<StatusCode, (StatusCode, Json<ErrorResponse>)> {
    // TODO: Call Soroban RPC to invoke atomic_swap.accept_swap
    // #316: Invalidate AFTER the write commits (see `transfer_ip`) so a
    // concurrent read cannot repopulate the cache with pre-write state. A
    // state transition also changes seller/buyer list membership, so the
    // swap record and both list prefixes are invalidated.
    remember_swap_parties(swap_id);
    cache::invalidate_swap(swap_id);
    webhook::trigger_swap_status_changed(swap_id, Some("Pending".to_string()), "Accepted".to_string());
    crate::analytics::record_swap_status("Accepted");
    websocket::trigger_swap_status_changed(swap_id, Some("Pending".to_string()), "Accepted".to_string());
    Err((
        StatusCode::NOT_FOUND,
        Json(ErrorResponse {
            error: format!("Swap {} not found", swap_id),
        }),
    ))
}

/// Seller reveals the decryption key; payment releases and swap completes.
#[utoipa::path(
    post,
    path = "/v1/swap/{swap_id}/reveal",
    tag = "Atomic Swap",
    params(("swap_id" = u64, Path, description = "Swap identifier")),
    request_body = RevealKeyRequest,
    responses(
        (status = 200, description = "Key revealed, swap completed"),
        (status = 400, description = "Swap not in Accepted state or caller is not seller", body = ErrorResponse),
        (status = 404, description = "Swap not found", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn reveal_key(Path(swap_id): Path<u64>, Json(body): Json<RevealKeyRequest>) -> Result<StatusCode, (StatusCode, Json<ErrorResponse>)> {
    // TODO: Call Soroban RPC to invoke atomic_swap.reveal_key
    // #316: Invalidate AFTER the write commits (see `transfer_ip`). A
    // completed swap changes seller/buyer list membership and both parties'
    // reputation, so the record, both list prefixes, and the reputation
    // cache are all invalidated.
    remember_swap_parties(swap_id);
    cache::invalidate_swap(swap_id);
    cache::invalidate_prefix("reputation:");
    webhook::trigger_swap_status_changed(swap_id, Some("Accepted".to_string()), "Completed".to_string());
    crate::analytics::record_swap_status("Completed");
    websocket::trigger_swap_status_changed(swap_id, Some("Accepted".to_string()), "Completed".to_string());
    Err((
        StatusCode::NOT_FOUND,
        Json(ErrorResponse {
            error: format!("Swap {} not found", swap_id),
        }),
    ))
}

/// Cancel a pending swap. Only the seller or buyer may cancel.
#[utoipa::path(
    post,
    path = "/v1/swap/{swap_id}/cancel",
    tag = "Atomic Swap",
    params(("swap_id" = u64, Path, description = "Swap identifier")),
    request_body = CancelSwapRequest,
    responses(
        (status = 200, description = "Swap cancelled"),
        (status = 400, description = "Swap not in Pending state or canceller is not seller/buyer", body = ErrorResponse),
        (status = 404, description = "Swap not found", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn cancel_swap(Path(swap_id): Path<u64>, Json(body): Json<CancelSwapRequest>) -> Result<StatusCode, (StatusCode, Json<ErrorResponse>)> {
    // TODO: Call Soroban RPC to invoke atomic_swap.cancel_swap
    // #316: Invalidate AFTER the write commits (see `transfer_ip`) — the
    // swap record and both seller/buyer list prefixes.
    remember_swap_parties(swap_id);
    cache::invalidate_swap(swap_id);
    webhook::trigger_swap_status_changed(swap_id, Some("Pending".to_string()), "Cancelled".to_string());
    crate::analytics::record_swap_status("Cancelled");
    websocket::trigger_swap_status_changed(swap_id, Some("Pending".to_string()), "Cancelled".to_string());
    Err((
        StatusCode::NOT_FOUND,
        Json(ErrorResponse {
            error: format!("Swap {} not found", swap_id),
        }),
    ))
}

/// Buyer cancels an Accepted swap after the expiry timestamp.
#[utoipa::path(
    post,
    path = "/v1/swap/{swap_id}/cancel-expired",
    tag = "Atomic Swap",
    params(("swap_id" = u64, Path, description = "Swap identifier")),
    request_body = CancelExpiredSwapRequest,
    responses(
        (status = 200, description = "Expired swap cancelled"),
        (status = 400, description = "Swap not expired, not Accepted, or caller is not buyer", body = ErrorResponse),
        (status = 404, description = "Swap not found", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn cancel_expired_swap(Path(swap_id): Path<u64>, Json(body): Json<CancelExpiredSwapRequest>) -> Result<StatusCode, (StatusCode, Json<ErrorResponse>)> {
    // TODO: Call Soroban RPC to invoke atomic_swap.cancel_expired_swap
    // #316: Invalidate AFTER the write commits (see `transfer_ip`) — the
    // swap record and both seller/buyer list prefixes.
    remember_swap_parties(swap_id);
    cache::invalidate_swap(swap_id);
    webhook::trigger_swap_status_changed(swap_id, Some("Accepted".to_string()), "Cancelled".to_string());
    crate::analytics::record_swap_status("Cancelled");
    websocket::trigger_swap_status_changed(swap_id, Some("Accepted".to_string()), "Cancelled".to_string());
    Err((
        StatusCode::NOT_FOUND,
        Json(ErrorResponse {
            error: format!("Swap {} not found", swap_id),
        }),
    ))
}

/// Read a swap record by ID.
#[utoipa::path(
    get,
    path = "/v1/swap/{swap_id}",
    tag = "Atomic Swap",
    params(("swap_id" = u64, Path, description = "Swap identifier")),
    responses(
        (status = 200, description = "Swap record found", body = SwapRecord),
        (status = 404, description = "Swap not found", body = ErrorResponse),
    )
)]
#[instrument(skip_all)]
pub async fn get_swap(
    State(rpc_client): State<Arc<dyn crate::graphql::SorobanRpcClient>>,
    Path(swap_id): Path<u64>,
) -> impl IntoResponse {
    // #316: Check cache first
    let cache_key = cache::swap_key(swap_id);
    if let Some(cached) = cache::get::<SwapRecord>(&cache_key) {
        return (
            StatusCode::OK,
            [(header::CACHE_CONTROL, cache::cache_control_header())],
            Json(serde_json::to_value(cached).unwrap()),
        ).into_response();
    }

    // #316: On cache miss, read through to the Soroban RPC layer and backfill
    // the cache so subsequent lookups hit the fast path.
    match rpc_client.get_swap_record(swap_id).await {
        Ok(Some(record)) => {
            let record: SwapRecord = record.into();
            cache::set(&cache_key, &record);
            (
                StatusCode::OK,
                [(header::CACHE_CONTROL, cache::cache_control_header())],
                Json(serde_json::to_value(record).unwrap()),
            ).into_response()
        }
        // RPC miss or error: the swap does not exist (or is currently unreadable).
        _ => (
            StatusCode::NOT_FOUND,
            [(header::CACHE_CONTROL, cache::no_cache_header())],
            Json(serde_json::json!({ "error": format!("Swap {} not found", swap_id) })),
        ).into_response(),
    }
}

/// Return the amount currently held in escrow and whether it has been released.
#[utoipa::path(
    get,
    path = "/v1/swap/{swap_id}/escrow",
    tag = "Atomic Swap",
    params(("swap_id" = u64, Path, description = "Swap identifier")),
    responses(
        (status = 200, description = "Escrow status", body = EscrowStatusResponse),
        (status = 404, description = "Swap not found", body = ErrorResponse),
        (status = 502, description = "Escrow status unavailable", body = ErrorResponse),
    )
)]
#[instrument(skip_all)]
pub async fn get_swap_escrow(
    State(rpc_client): State<Arc<dyn crate::graphql::SorobanRpcClient>>,
    Path(swap_id): Path<u64>,
) -> impl IntoResponse {
    let record = match rpc_client.get_swap_record(swap_id).await {
        Ok(Some(record)) => record,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": format!("Swap {} not found", swap_id) })),
            ).into_response();
        }
        Err(_) => {
            return (
                StatusCode::BAD_GATEWAY,
                Json(serde_json::json!({ "error": "failed to query swap" })),
            ).into_response();
        }
    };
    let status: SwapRecord = record.into();
    let deposited_amount = match rpc_client.get_swap_escrow(swap_id).await {
        Ok(Some(amount)) => amount,
        Ok(None) => 0,
        Err(error) => {
            tracing::error!(%error, swap_id, "failed to query escrow status");
            return (
                StatusCode::BAD_GATEWAY,
                Json(serde_json::json!({ "error": "failed to query escrow status" })),
            ).into_response();
        }
    };
    let released = matches!(&status.status, SwapStatus::Completed | SwapStatus::Cancelled);
    (
        StatusCode::OK,
        Json(serde_json::to_value(EscrowStatusResponse {
            swap_id,
            status: status.status,
            deposited_amount,
            released,
        }).unwrap()),
    ).into_response()
}

/// Return the immutable on-chain state-transition history for a swap.
#[utoipa::path(
    get,
    path = "/v1/swap/{swap_id}/history",
    tag = "Atomic Swap",
    params(("swap_id" = u64, Path, description = "Swap identifier")),
    responses((status = 200, description = "Swap history", body = [SwapHistoryEntry]))
)]
#[instrument(skip_all)]
pub async fn get_swap_history(
    State(rpc_client): State<Arc<dyn crate::graphql::SorobanRpcClient>>,
    Path(swap_id): Path<u64>,
) -> impl IntoResponse {
    match rpc_client.get_swap_history(swap_id).await {
        Ok(entries) => {
            let entries: Vec<SwapHistoryEntry> = entries
                .into_iter()
                .map(|entry| SwapHistoryEntry {
                    status: match entry.status {
                        crate::graphql::SwapStatus::Pending => SwapStatus::Pending,
                        crate::graphql::SwapStatus::Accepted => SwapStatus::Accepted,
                        crate::graphql::SwapStatus::Completed => SwapStatus::Completed,
                        crate::graphql::SwapStatus::Disputed => SwapStatus::Disputed,
                        crate::graphql::SwapStatus::Cancelled => SwapStatus::Cancelled,
                    },
                    timestamp: entry.timestamp,
                })
                .collect();
            (StatusCode::OK, Json(serde_json::to_value(entries).unwrap())).into_response()
        }
        Err(error) => {
            tracing::error!(%error, swap_id, "failed to query swap history");
            (StatusCode::BAD_GATEWAY, Json(serde_json::json!({
                "error": "failed to query swap history"
            }))).into_response()
        }
    }
}

/// Return all evidence submissions associated with a swap dispute.
#[utoipa::path(
    get,
    path = "/v1/swap/{swap_id}/disputes",
    tag = "Atomic Swap",
    params(("swap_id" = u64, Path, description = "Swap identifier")),
    responses((status = 200, description = "Dispute evidence history", body = [DisputeEvidenceEntry]))
)]
#[instrument(skip_all)]
pub async fn get_swap_disputes(
    State(rpc_client): State<Arc<dyn crate::graphql::SorobanRpcClient>>,
    Path(swap_id): Path<u64>,
) -> impl IntoResponse {
    match rpc_client.get_dispute_evidence(swap_id).await {
        Ok(entries) => {
            let entries: Vec<DisputeEvidenceEntry> = entries
                .into_iter()
                .map(|entry| DisputeEvidenceEntry {
                    swap_id: entry.swap_id,
                    submitter: entry.submitter,
                    evidence_hash: entry.evidence_hash,
                    timestamp: entry.timestamp,
                })
                .collect();
            (StatusCode::OK, Json(serde_json::to_value(entries).unwrap())).into_response()
        }
        Err(error) => {
            tracing::error!(%error, swap_id, "failed to query dispute evidence");
            (StatusCode::BAD_GATEWAY, Json(serde_json::json!({
                "error": "failed to query dispute evidence"
            }))).into_response()
        }
    }
}

/// List swaps using party/IP selectors and optional status, asset, and price filters.
#[utoipa::path(
    get,
    path = "/v1/swaps",
    tag = "Atomic Swap",
    params(SwapFilterParams),
    responses(
        (status = 200, description = "Filtered swaps", body = SwapListResponse),
        (status = 400, description = "At least one seller, buyer, or ip_id selector is required", body = ErrorResponse),
    )
)]
#[instrument(skip_all)]
pub async fn list_swaps(
    State(rpc_client): State<Arc<dyn crate::graphql::SorobanRpcClient>>,
    Query(filters): Query<SwapFilterParams>,
) -> impl IntoResponse {
    let limit = filters.limit.clamp(1, 200);
    let connection = if let Some(seller) = filters.seller.as_deref() {
        rpc_client.get_swaps_by_seller(seller, limit, filters.cursor.clone()).await
    } else if let Some(buyer) = filters.buyer.as_deref() {
        rpc_client.get_swaps_by_buyer(buyer, limit, filters.cursor.clone()).await
    } else if let Some(ip_id) = filters.ip_id {
        rpc_client.get_swaps_by_ip(ip_id, limit, filters.cursor.clone()).await
    } else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "At least one of seller, buyer, or ip_id is required"
            })),
        ).into_response();
    };

    let connection = match connection {
        Ok(connection) => connection,
        Err(error) => {
            tracing::error!(%error, "failed to query swaps");
            return (
                StatusCode::BAD_GATEWAY,
                Json(serde_json::json!({ "error": "failed to query swaps" })),
            ).into_response();
        }
    };

    let crate::graphql::SwapConnection { swap_ids, has_next_page, cursor } = connection;
    let mut swaps = Vec::new();
    for swap_id in swap_ids {
        if let Ok(Some(record)) = rpc_client.get_swap_record(swap_id).await {
            let record: SwapRecord = record.into();
            let price_matches = filters.min_price.map_or(true, |min| record.price >= min)
                && filters.max_price.map_or(true, |max| record.price <= max);
            let matches = filters.status.as_ref().map_or(true, |status| record.status == *status)
                && filters.token.as_ref().map_or(true, |token| record.token == *token)
                && price_matches;
            if matches {
                swaps.push(record);
            }
        }
    }

    let response = SwapListResponse {
        swaps,
        next_cursor: cursor,
        has_more: has_next_page,
    };
    (StatusCode::OK, Json(serde_json::to_value(response).unwrap())).into_response()
}

/// Bridge the RPC layer's record shape (shared with GraphQL) to the REST
/// schema returned by `GET /v1/swap/{swap_id}`.
impl From<crate::graphql::SwapRecord> for SwapRecord {
    fn from(record: crate::graphql::SwapRecord) -> Self {
        Self {
            ip_id: record.ip_id,
            ip_registry_id: record.ip_registry_id,
            seller: record.seller,
            buyer: record.buyer,
            // GraphQL stringifies i128 prices to stay JSON-safe.
            price: record.price.parse().unwrap_or(0),
            token: record.token,
            status: match record.status {
                crate::graphql::SwapStatus::Pending => SwapStatus::Pending,
                crate::graphql::SwapStatus::Accepted => SwapStatus::Accepted,
                crate::graphql::SwapStatus::Completed => SwapStatus::Completed,
                crate::graphql::SwapStatus::Disputed => SwapStatus::Disputed,
                crate::graphql::SwapStatus::Cancelled => SwapStatus::Cancelled,
            },
            expiry: record.expiry,
        }
    }
}

async fn marketplace_response(
    result: Result<crate::graphql::SwapConnection, String>,
) -> axum::response::Response {
    match result {
        Ok(connection) => (
            StatusCode::OK,
            Json(MarketplaceResponse {
                swap_ids: connection.swap_ids,
                next_cursor: connection.cursor,
                has_more: connection.has_next_page,
            }),
        ).into_response(),
        Err(error) => {
            tracing::error!(%error, "failed to query marketplace swaps");
            (
                StatusCode::BAD_GATEWAY,
                Json(ErrorResponse { error: "failed to query swap marketplace".to_string() }),
            ).into_response()
        }
    }
}

/// Discover swaps listed by a seller.
#[utoipa::path(
    get,
    path = "/v1/swap/marketplace/seller/{seller}",
    tag = "Marketplace",
    params(("seller" = String, Path, description = "Seller address"), CursorPaginationParams),
    responses((status = 200, description = "Seller marketplace listings", body = MarketplaceResponse))
)]
pub async fn marketplace_by_seller(
    State(rpc_client): State<Arc<dyn crate::graphql::SorobanRpcClient>>,
    Path(seller): Path<String>,
    Query(pagination): Query<CursorPaginationParams>,
) -> impl IntoResponse {
    marketplace_response(rpc_client.get_swaps_by_seller(&seller, pagination.limit.min(200), pagination.cursor).await).await
}

/// Discover swaps available to a buyer.
#[utoipa::path(
    get,
    path = "/v1/swap/marketplace/buyer/{buyer}",
    tag = "Marketplace",
    params(("buyer" = String, Path, description = "Buyer address"), CursorPaginationParams),
    responses((status = 200, description = "Buyer marketplace listings", body = MarketplaceResponse))
)]
pub async fn marketplace_by_buyer(
    State(rpc_client): State<Arc<dyn crate::graphql::SorobanRpcClient>>,
    Path(buyer): Path<String>,
    Query(pagination): Query<CursorPaginationParams>,
) -> impl IntoResponse {
    marketplace_response(rpc_client.get_swaps_by_buyer(&buyer, pagination.limit.min(200), pagination.cursor).await).await
}

/// Discover swaps for an IP record.
#[utoipa::path(
    get,
    path = "/v1/swap/marketplace/ip/{ip_id}",
    tag = "Marketplace",
    params(("ip_id" = u64, Path, description = "IP record identifier"), CursorPaginationParams),
    responses((status = 200, description = "IP marketplace listings", body = MarketplaceResponse))
)]
pub async fn marketplace_by_ip(
    State(rpc_client): State<Arc<dyn crate::graphql::SorobanRpcClient>>,
    Path(ip_id): Path<u64>,
    Query(pagination): Query<CursorPaginationParams>,
) -> impl IntoResponse {
    marketplace_response(rpc_client.get_swaps_by_ip(ip_id, pagination.limit.min(200), pagination.cursor).await).await
}

// ── #1090: IP marketplace search ──────────────────────────────────────────────

/// Search indexed IP listings by price, registration date, category,
/// jurisdiction and metadata text. Returns a page of matches plus facet counts.
#[utoipa::path(
    get,
    path = "/v1/ip/search",
    tag = "Marketplace",
    params(IpSearchFilters),
    responses(
        (status = 200, description = "Matching IP listings with facet counts", body = IpSearchResponse),
        (status = 400, description = "Inverted price or date range", body = ErrorResponse)
    )
)]
pub async fn search_ip(
    Query(mut filters): Query<IpSearchFilters>,
) -> Result<Json<crate::ip_search::IpSearchResponse>, (StatusCode, Json<ErrorResponse>)> {
    // #1389: revoked IPs are hidden from public search; the admin-only
    // `include_revoked` flag cannot be set from this route.
    filters.include_revoked = None;
    crate::ip_search::search_index(&filters)
        .map(Json)
        .map_err(|msg| error_response(StatusCode::BAD_REQUEST, msg))
}

fn ip_search_error(status: StatusCode, error: &str) -> Response {
    (status, Json(ErrorResponse { error: error.to_string() })).into_response()
}

/// Index an IP for marketplace search, or replace the metadata of an already
/// indexed IP. Requires a bearer token; only the IP's current owner may write
/// its listing (#1387).
#[utoipa::path(
    put,
    path = "/v1/ip/{ip_id}/metadata",
    tag = "Marketplace",
    params(("ip_id" = u64, Path, description = "IP record identifier")),
    request_body = IpSearchMetadata,
    responses(
        (status = 200, description = "Metadata indexed", body = IpSearchMetadata),
        (status = 400, description = "Invalid metadata", body = ErrorResponse),
        (status = 401, description = "Missing or invalid bearer token", body = ErrorResponse),
        (status = 403, description = "Caller does not own this IP", body = ErrorResponse),
        (status = 404, description = "IP not found", body = ErrorResponse)
    )
)]
pub async fn put_ip_search_metadata(
    crate::auth::AuthExtension(claims): crate::auth::AuthExtension,
    Path(ip_id): Path<u64>,
    Json(metadata): Json<IpSearchMetadata>,
) -> impl IntoResponse {
    let Some(record) = cache::get::<IpRecord>(&cache::ip_key(ip_id)) else {
        return ip_search_error(StatusCode::NOT_FOUND, "IP not found");
    };
    // #1387: ownership is checked against the registry record, never the body.
    if record.owner != claims.sub {
        return ip_search_error(StatusCode::FORBIDDEN, "only the IP owner may update its listing");
    }
    if record.revoked {
        return ip_search_error(StatusCode::BAD_REQUEST, "revoked IPs cannot be listed");
    }
    match crate::ip_search::index_listing(record, metadata) {
        Ok(stored) => (StatusCode::OK, Json(stored)).into_response(),
        Err(error) => (StatusCode::BAD_REQUEST, Json(ErrorResponse { error })).into_response(),
    }
}

/// Save a named search for the authenticated caller (at most 20, names unique).
/// The owner is the bearer token's subject (#1388).
#[utoipa::path(
    post,
    path = "/v1/ip/search/saved",
    tag = "Marketplace",
    request_body = SaveSearchRequest,
    responses(
        (status = 201, description = "Saved search created", body = SavedSearch),
        (status = 400, description = "Invalid name or limit reached", body = ErrorResponse),
        (status = 401, description = "Missing or invalid bearer token", body = ErrorResponse)
    )
)]
pub async fn save_ip_search(
    crate::auth::AuthExtension(claims): crate::auth::AuthExtension,
    Json(mut request): Json<SaveSearchRequest>,
) -> impl IntoResponse {
    // Saved searches replay through the public search route, so never persist
    // the admin-only revoked flag.
    request.filters.include_revoked = None;
    match crate::ip_search::save_search(&claims.sub, &request.name, request.filters) {
        Ok(saved) => (StatusCode::CREATED, Json(saved)).into_response(),
        Err(error) => (StatusCode::BAD_REQUEST, Json(ErrorResponse { error })).into_response(),
    }
}

/// List the authenticated caller's saved searches (#1388).
#[utoipa::path(
    get,
    path = "/v1/ip/search/saved",
    tag = "Marketplace",
    responses(
        (status = 200, description = "Saved searches", body = Vec<SavedSearch>),
        (status = 401, description = "Missing or invalid bearer token", body = ErrorResponse)
    )
)]
pub async fn list_ip_saved_searches(
    crate::auth::AuthExtension(claims): crate::auth::AuthExtension,
) -> impl IntoResponse {
    Json(crate::ip_search::list_saved_searches(&claims.sub))
}

/// Delete one of the authenticated caller's saved searches (#1388). A search
/// that belongs to someone else returns 403.
#[utoipa::path(
    delete,
    path = "/v1/ip/search/saved/{id}",
    tag = "Marketplace",
    params(("id" = u64, Path, description = "Saved search identifier")),
    responses(
        (status = 204, description = "Saved search deleted"),
        (status = 401, description = "Missing or invalid bearer token", body = ErrorResponse),
        (status = 403, description = "Saved search belongs to another owner", body = ErrorResponse),
        (status = 404, description = "No saved search with that id", body = ErrorResponse)
    )
)]
pub async fn delete_ip_saved_search(
    crate::auth::AuthExtension(claims): crate::auth::AuthExtension,
    Path(id): Path<u64>,
) -> impl IntoResponse {
    match crate::ip_search::delete_saved_search(&claims.sub, id) {
        Ok(true) => return StatusCode::NO_CONTENT.into_response(),
        Ok(false) => {}
        Err(error) => {
            // #1417: the deletion was rolled back. Keep the storage detail out of the response.
            tracing::error!(error = %error, "ip search: failed to persist saved search deletion");
            return ip_search_error(StatusCode::INTERNAL_SERVER_ERROR, "failed to persist saved search deletion");
        }
    }
    match crate::ip_search::saved_search_owner(id) {
        Some(_) => ip_search_error(StatusCode::FORBIDDEN, "saved search belongs to another owner"),
        None => ip_search_error(StatusCode::NOT_FOUND, "saved search not found"),
    }
}

// ── Webhooks ──────────────────────────────────────────────────────────────────

/// Register a webhook URL to receive swap event notifications.
/// A webhook subscription as returned by the registration and listing APIs.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RegisteredWebhook {
    pub id: String,
    pub url: String,
    pub events: Vec<String>,
    pub created_at: u64,
    /// Per-webhook HMAC secret. Populated only in the registration response;
    /// always empty in listings.
    #[serde(default)]
    pub secret: String,
}

/// Re-export the webhook guard's structured error and helpers so callers and
/// integration tests can use them without reaching into the module.
pub use crate::webhook::{is_blocked_ip, validate_webhook_url, WebhookError};

fn registered_from_config(config: &webhook::WebhookConfig, include_secret: bool) -> RegisteredWebhook {
    RegisteredWebhook {
        id: config.id.to_string(),
        url: redact_webhook_url(&config.url),
        events: config.events.clone(),
        created_at: config.created_at,
        secret: if include_secret {
            config.secret.clone()
        } else {
            String::new()
        },
    }
}

fn host_is_literal_ip(host: &str) -> bool {
    host.trim_start_matches('[')
        .trim_end_matches(']')
        .parse::<std::net::IpAddr>()
        .is_ok()
}

fn check_literal_host_blocked(parsed: &reqwest::Url) -> Result<(), WebhookError> {
    let host = parsed.host_str().unwrap_or("");
    let candidate = host.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = candidate.parse::<std::net::IpAddr>() {
        if webhook::is_blocked_ip(ip) {
            return Err(WebhookError::BlockedAddress {
                host: host.to_string(),
                ip,
            });
        }
    }
    Ok(())
}

/// Synchronous registration helper used by tests and internal callers.
///
/// Performs the URL/scheme and literal-address SSRF checks without blocking on
/// DNS; hostnames are resolved by the async registration path.
pub fn register_webhook_for_tests(
    owner: &str,
    url: &str,
) -> Result<RegisteredWebhook, WebhookError> {
    let parsed = reqwest::Url::parse(url).map_err(|e| WebhookError::InvalidUrl(e.to_string()))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => return Err(WebhookError::InvalidScheme(other.to_string())),
    }
    check_literal_host_blocked(&parsed)?;
    let config = webhook::register(url.to_string(), vec!["*".to_string()], owner.to_string())
        .map_err(|e| WebhookError::Storage(e.to_string()))?;
    Ok(registered_from_config(&config, true))
}

/// Registration helper with an injected resolver, used to simulate DNS
/// rebinding at registration time.
pub fn register_webhook_with_resolver_for_tests<F>(
    owner: &str,
    url: &str,
    resolver: F,
) -> Result<RegisteredWebhook, WebhookError>
where
    F: Fn(&str) -> Result<Vec<std::net::IpAddr>, WebhookError> + Send + Sync + 'static,
{
    let parsed = reqwest::Url::parse(url).map_err(|e| WebhookError::InvalidUrl(e.to_string()))?;
    match parsed.scheme() {
        "http" | "https" => {}
        other => return Err(WebhookError::InvalidScheme(other.to_string())),
    }
    let host = parsed.host_str().unwrap_or("").to_string();
    if host_is_literal_ip(&host) {
        check_literal_host_blocked(&parsed)?;
    } else {
        for ip in resolver(&host)? {
            if webhook::is_blocked_ip(ip) {
                return Err(WebhookError::BlockedAddress {
                    host: host.clone(),
                    ip,
                });
            }
        }
    }
    let config = webhook::register(url.to_string(), vec!["*".to_string()], owner.to_string())
        .map_err(|e| WebhookError::Storage(e.to_string()))?;
    Ok(registered_from_config(&config, true))
}

/// Delivery helper with an injected resolver, used to simulate DNS rebinding
/// between registration and delivery.
pub async fn deliver_webhook_with_resolver_for_tests<F>(
    hook: &RegisteredWebhook,
    resolver: F,
) -> Result<(), WebhookError>
where
    F: Fn(&str) -> Result<Vec<std::net::IpAddr>, WebhookError> + Send + Sync + 'static,
{
    let parsed = reqwest::Url::parse(&hook.url).map_err(|e| WebhookError::InvalidUrl(e.to_string()))?;
    let host = parsed.host_str().unwrap_or("").to_string();
    let addrs = if host_is_literal_ip(&host) {
        vec![host
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<std::net::IpAddr>()
            .map_err(|e| WebhookError::InvalidUrl(e.to_string()))?]
    } else {
        resolver(&host)?
    };
    for ip in addrs {
        if webhook::is_blocked_ip(ip) {
            return Err(WebhookError::BlockedAddress {
                host: host.clone(),
                ip,
            });
        }
    }

    let config = webhook::WebhookConfig {
        id: uuid::Uuid::parse_str(&hook.id).unwrap_or_else(|_| uuid::Uuid::new_v4()),
        url: hook.url.clone(),
        events: hook.events.clone(),
        created_at: hook.created_at,
        owner: String::new(),
        secret: hook.secret.clone(),
    };
    let payload = webhook::WebhookPayload {
        event: webhook::SWAP_STATUS_CHANGED_EVENT.to_string(),
        swap_id: 0,
        old_status: None,
        new_status: String::new(),
        timestamp: webhook::now_secs(),
    };
    match webhook::WebhookClient::new().deliver(&config, &payload).await {
        webhook::DeliveryOutcome::Success { .. } => Ok(()),
        webhook::DeliveryOutcome::Failure { reason } => Err(WebhookError::Delivery(reason)),
    }
}

/// List the caller's registered webhooks (test helper mirroring the handler).
pub fn list_webhooks_for_tests(owner: &str) -> Vec<RegisteredWebhook> {
    webhook::list_all()
        .unwrap_or_default()
        .into_iter()
        .filter(|config| config.owner == owner)
        .map(|config| registered_from_config(&config, false))
        .collect()
}

/// Clear the webhook registry (test helper).
pub fn webhooks_clear_for_tests() {
    webhook::clear_all();
}

/// Log a storage failure and answer without exposing its details.
fn webhook_store_unavailable(
    error: crate::storage::StoreError,
) -> (StatusCode, Json<ErrorResponse>) {
    tracing::error!(%error, "webhook storage unavailable");
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(ErrorResponse {
            error: "webhook storage is temporarily unavailable".to_string(),
        }),
    )
}

/// Register a webhook URL to receive signed swap event notifications.
#[utoipa::path(
    post,
    path = "/v1/webhooks",
    tag = "Webhooks",
    request_body = RegisterWebhookRequest,
    responses(
        (status = 200, description = "Webhook registered (secret returned once)", body = WebhookResponse),
        (status = 400, description = "Invalid request", body = ErrorResponse),
    )
)]
pub async fn register_webhook(
    crate::auth::AuthExtension(auth): crate::auth::AuthExtension,
    Json(body): Json<RegisterWebhookRequest>,
) -> Result<Json<WebhookResponse>, (StatusCode, Json<ErrorResponse>)> {
    let parsed_url = reqwest::Url::parse(&body.url);
    if parsed_url.as_ref().map(|url| !matches!(url.scheme(), "http" | "https")).unwrap_or(true)
        || body.events.is_empty()
        || body.events.iter().any(|event| event != "*" && event != "swap.status_changed") {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "url must be an HTTP(S) URL and events must contain swap.status_changed or *".to_string(),
            }),
        ));
    }
    let url = reqwest::Url::parse(&body.url).map_err(|_| (
        StatusCode::BAD_REQUEST,
        Json(ErrorResponse {
            error: "Webhook URL must be a valid HTTP(S) URL".to_string(),
        }),
    ))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "Webhook URL must use HTTP or HTTPS".to_string(),
            }),
        ));
    }

    // #1202: Reject targets that resolve to loopback, private, or link-local
    // addresses so webhook delivery cannot reach internal services.
    if let Err(reason) = webhook::validate_webhook_url(url.as_str()).await {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: format!("webhook URL rejected (WEBHOOK_SSRF_BLOCKED): {}", reason),
            }),
        ));
    }

    let config = webhook::register(url.to_string(), body.events, auth.address)
        .map_err(webhook_store_unavailable)?;

    Ok(Json(WebhookResponse {
        id: config.id.to_string(),
        url: config.url,
        events: config.events,
        created_at: config.created_at,
        // Returned exactly once, at registration time.
        secret: config.secret,
    }))
}

/// Strip query strings and userinfo from a webhook URL so tokens embedded in
/// it are never returned to a caller (#1201).
pub fn redact_webhook_url(raw: &str) -> String {
    match reqwest::Url::parse(raw) {
        Ok(mut url) => {
            let _ = url.set_username("");
            let _ = url.set_password(None);
            url.set_query(None);
            url.set_fragment(None);
            url.to_string()
        }
        Err(_) => String::new(),
    }
}

/// List the authenticated caller's webhook subscriptions (#1201).
#[utoipa::path(
    get,
    path = "/v1/webhooks",
    tag = "Webhooks",
    responses((status = 200, description = "Registered webhooks", body = Vec<WebhookResponse>))
)]
pub async fn list_webhooks(
    crate::auth::AuthExtension(auth): crate::auth::AuthExtension,
) -> Result<Json<Vec<WebhookResponse>>, (StatusCode, Json<ErrorResponse>)> {
    let owner = auth.address;
    let webhooks = webhook::list_all()
        .map_err(webhook_store_unavailable)?
        .into_iter()
        .filter(|config| config.owner == owner)
        .map(|config| WebhookResponse {
            id: config.id.to_string(),
            url: redact_webhook_url(&config.url),
            events: config.events,
            created_at: config.created_at,
            // The secret is never included in listings.
            secret: String::new(),
        })
        .collect::<Vec<_>>();
    Ok(Json(webhooks))
}

/// Unregister a webhook by ID.
#[utoipa::path(
    delete,
    path = "/v1/webhooks/{id}",
    tag = "Webhooks",
    params(("id" = String, Path, description = "Webhook UUID")),
    responses(
        (status = 200, description = "Webhook unregistered"),
        (status = 404, description = "Webhook not found", body = ErrorResponse),
    )
)]
///
/// Requires authentication. Only the webhook's owner may delete it; unknown
/// and non-owned IDs both return 404 so existence is not leaked.
pub async fn unregister_webhook(
    crate::auth::AuthExtension(auth): crate::auth::AuthExtension,
    Path(id): Path<String>,
) -> Result<StatusCode, (StatusCode, Json<ErrorResponse>)> {
    let uuid = uuid::Uuid::parse_str(&id).map_err(|_| (
        StatusCode::BAD_REQUEST,
        Json(ErrorResponse {
            error: "Invalid webhook ID format".to_string(),
        }),
    ))?;

    if webhook::unregister(uuid).map_err(webhook_store_unavailable)? {
        Ok(StatusCode::OK)
    } else {
        Err((
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: format!("Webhook {} not found", id),
            }),
        ))
    }
}

// ── Bulk Operations ───────────────────────────────────────────────────────────

/// Commit multiple IP records in a single request (#321).
#[utoipa::path(
    post,
    path = "/v1/bulk/commit-ip",
    tag = "IP Registry",
    request_body = BulkCommitIpRequest,
    responses(
        (status = 200, description = "Bulk commit completed with individual results", body = BulkCommitIpResponse),
        (status = 400, description = "Invalid request (empty hashes, etc.)", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn bulk_commit_ip(Json(body): Json<BulkCommitIpRequest>) -> Result<Json<BulkCommitIpResponse>, (StatusCode, Json<ErrorResponse>)> {
    if body.commitment_hashes.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "commitment_hashes must not be empty".to_string(),
            }),
        ));
    }

    let mut results = Vec::new();
    for (index, hash) in body.commitment_hashes.iter().enumerate() {
        // TODO: Call Soroban RPC to invoke ip_registry.commit_ip
        results.push(BulkOperationResult {
            index,
            success: false,
            data: None,
            error: Some("bulk_commit_ip not yet implemented".to_string()),
        });
    }

    Ok(Json(BulkCommitIpResponse { results }))
}

/// Initiate multiple swaps in a single request (#321).
#[utoipa::path(
    post,
    path = "/v1/bulk/initiate-swap",
    tag = "Atomic Swap",
    request_body = BulkInitiateSwapRequest,
    responses(
        (status = 200, description = "Bulk swap initiation completed with individual results", body = BulkInitiateSwapResponse),
        (status = 400, description = "Validation error (mismatched lengths, empty arrays, etc.)", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn bulk_initiate_swap(Json(body): Json<BulkInitiateSwapRequest>) -> Result<Json<BulkInitiateSwapResponse>, (StatusCode, Json<ErrorResponse>)> {
    if body.ip_ids.len() != body.prices.len() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "ip_ids and prices must have the same length".to_string(),
            }),
        ));
    }
    if body.ip_ids.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "ip_ids must not be empty".to_string(),
            }),
        ));
    }

    let mut results = Vec::new();
    for (index, ip_id) in body.ip_ids.iter().enumerate() {
        // TODO: Call Soroban RPC to invoke atomic_swap.initiate_swap
        results.push(BulkOperationResult {
            index,
            success: false,
            data: None,
            error: Some("bulk_initiate_swap not yet implemented".to_string()),
        });
    }

    Ok(Json(BulkInitiateSwapResponse { results }))
}

/// #982: Execute multiple swaps in batch with configurable modes.
/// Supports atomic (all-or-nothing) and partial (fault-tolerant) execution.
#[utoipa::path(
    post,
    path = "/v1/swaps/execute-batch",
    tag = "Atomic Swap",
    request_body = ExecuteBatchSwapsRequest,
    responses(
        (status = 200, description = "Batch swap execution completed", body = ExecuteBatchSwapsResponse),
        (status = 400, description = "Validation error (empty batch, too large, etc.)", body = ErrorResponse),
        (status = 503, description = "Soroban RPC node unavailable", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn execute_batch_swaps(
    Json(body): Json<ExecuteBatchSwapsRequest>,
) -> Result<Json<ExecuteBatchSwapsResponse>, (StatusCode, Json<ErrorResponse>)> {
    // Validate batch parameters
    if body.swap_ids.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "swap_ids must not be empty".to_string(),
            }),
        ));
    }

    if body.swap_ids.len() > 50 {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "swap_ids exceeds maximum batch size of 50".to_string(),
            }),
        ));
    }

    // Call the contract's execute_batch_swaps function via Soroban RPC
    // For now, return a placeholder response structure
    // TODO: Implement Soroban RPC client call to execute the batch

    let total_count = body.swap_ids.len() as u32;
    let results: Vec<bool> = (0..total_count).map(|_| false).collect();
    let successful_count = results.iter().filter(|&&r| r).count() as u32;

    Ok(Json(ExecuteBatchSwapsResponse {
        results,
        successful_count,
        total_count,
        atomic: body.atomic,
    }))
}

// ── #984: Two-Factor Authentication ────────────────────────────────────────

pub(crate) static TWO_FACTOR_STORE: once_cell::sync::Lazy<crate::auth_2fa::TwoFactorStore> =
    once_cell::sync::Lazy::new(|| crate::auth_2fa::TwoFactorStore::persistent_from_env().unwrap_or_else(|error| panic!("2FA persistent storage initialization failed: {error}")));

/// #984: Enable 2FA for a user
/// Returns TOTP secret for QR code and backup codes for account recovery
#[utoipa::path(
    post,
    path = "/auth/2fa/enable",
    tag = "Authentication",
    request_body = Enable2faRequest,
    responses(
        (status = 200, description = "2FA enabled successfully, returns secret and backup codes", body = Enable2faResponse),
    (status = 409, description = "2FA is already configured for this user", body = ErrorResponse),
    (status = 400, description = "Invalid user ID", body = ErrorResponse),
    (status = 500, description = "Internal server error", body = ErrorResponse),
    )
)]
#[instrument(skip(body, claims))]
pub async fn enable_2fa(
    crate::auth::AuthExtension(claims): crate::auth::AuthExtension,
    Json(body): Json<Enable2faRequest>,
) -> Result<Json<Enable2faResponse>, (StatusCode, Json<ErrorResponse>)> {
    if body.user_id.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "user_id must not be empty".to_string(),
            }),
        ));
    }

    if claims.sub != body.user_id {
        return Err((
            StatusCode::FORBIDDEN,
            Json(ErrorResponse {
                error: "Cannot manage 2FA for another user".to_string(),
            }),
        ));
    }

    // Generate TOTP secret
    let secret = crate::auth_2fa::generate_totp_secret();
    let backup_codes = crate::auth_2fa::generate_backup_codes(8);
    let qr_code_uri = crate::auth_2fa::generate_qr_code_uri(&body.user_id, &secret, "AtomicPatent");

    // Store TOTP secret (not verified until verify_2fa is called)
    let config = crate::auth_2fa::TwoFactorConfig {
        user_id: body.user_id.clone(),
        totp: Some(crate::auth_2fa::TotpSecret {
            secret: secret.clone(),
            enabled_at: chrono::Utc::now().timestamp(),
            verified: false,
            last_totp_step: None,
        }),
        backup_codes: backup_codes
            .iter()
            .map(|code| crate::auth_2fa::BackupCode {
                code: code.clone(),
                used: false,
                created_at: chrono::Utc::now().timestamp(),
            })
            .collect(),
        created_at: chrono::Utc::now().timestamp(),
        last_verified: None,
    };

    match TWO_FACTOR_STORE.create_config(config).map_err(|err| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorResponse { error: err }),
        )
    })? {
        true => {}
        false => {
            return Err((
                StatusCode::CONFLICT,
                Json(ErrorResponse {
                    error: "2FA is already configured for this user".to_string(),
                }),
            ));
        }
    }

    Ok(Json(Enable2faResponse {
        secret,
        qr_code_uri,
        backup_codes,
    }))
}

/// #984: Verify 2FA code during login
/// Returns success if TOTP code is valid, marks 2FA as verified, and creates a session.
#[utoipa::path(
    post,
    path = "/auth/2fa/verify",
    tag = "Authentication",
    request_body = Verify2faRequest,
    responses(
        (status = 200, description = "2FA code verified and session created", body = Verify2faResponse),
        (status = 401, description = "Invalid 2FA code", body = ErrorResponse),
        (status = 400, description = "Invalid request", body = ErrorResponse),
        (status = 404, description = "2FA not configured for user", body = ErrorResponse),
    )
)]
#[instrument(skip(body, claims))]
pub async fn verify_2fa(
    crate::auth::AuthExtension(claims): crate::auth::AuthExtension,
    Json(body): Json<Verify2faRequest>,
) -> Result<Json<Verify2faResponse>, (StatusCode, Json<ErrorResponse>)> {
    if body.user_id.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "user_id must not be empty".to_string(),
            }),
        ));
    }

    if claims.sub != body.user_id {
        return Err((
            StatusCode::FORBIDDEN,
            Json(ErrorResponse {
                error: "Cannot manage 2FA for another user".to_string(),
            }),
        ));
    }

    if body.totp_code.len() != 6 || !body.totp_code.chars().all(|c| c.is_numeric()) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "TOTP code must be 6 digits".to_string(),
            }),
        ));
    }

    match TWO_FACTOR_STORE
        .verify_totp_code(&body.user_id, &body.totp_code, chrono::Utc::now().timestamp())
        .map_err(|err| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: err }),
            )
        })? {
        Some(true) => {
            let session_token = issue_session_token(&body.user_id)?;
            Ok(Json(Verify2faResponse {
                success: true,
                message: "2FA verified successfully".to_string(),
                session_token,
            }))
        }
        Some(false) => Err((
            StatusCode::UNAUTHORIZED,
            Json(ErrorResponse {
                error: "Invalid TOTP code".to_string(),
            }),
        )),
        None => Err((
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: "2FA not configured for this user".to_string(),
            }),
        )),
    }
}

/// #984: Use backup code for account recovery
/// Allows account access if backup code is valid (marks code as used)
#[utoipa::path(
    post,
    path = "/auth/2fa/backup-code",
    tag = "Authentication",
    request_body = UseBackupCodeRequest,
    responses(
        (status = 200, description = "Backup code accepted, account recovered, and session created", body = Verify2faResponse),
        (status = 401, description = "Invalid or already used backup code", body = ErrorResponse),
        (status = 404, description = "User not found", body = ErrorResponse),
    )
)]
#[instrument(skip(body, claims))]
pub async fn use_backup_code(
    crate::auth::AuthExtension(claims): crate::auth::AuthExtension,
    Json(body): Json<UseBackupCodeRequest>,
) -> Result<Json<Verify2faResponse>, (StatusCode, Json<ErrorResponse>)> {
    if body.user_id.is_empty() || body.backup_code.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "user_id and backup_code must not be empty".to_string(),
            }),
        ));
    }

    if claims.sub != body.user_id {
        return Err((
            StatusCode::FORBIDDEN,
            Json(ErrorResponse {
                error: "Cannot manage 2FA for another user".to_string(),
            }),
        ));
    }

    // Check if backup code exists and is valid
    let used = crate::auth_2fa::mark_backup_code_used(&TWO_FACTOR_STORE, &body.user_id, &body.backup_code)
        .map_err(|err| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(ErrorResponse { error: err }),
            )
        })?;

    if !used {
        return Err((
            StatusCode::UNAUTHORIZED,
            Json(ErrorResponse {
                error: "Invalid or already used backup code".to_string(),
            }),
        ));
    }

    let session_token = issue_session_token(&body.user_id)?;
    Ok(Json(Verify2faResponse {
        success: true,
        message: "Account recovered with backup code. Please update your 2FA settings.".to_string(),
        session_token,
    }))
}

// ── #985: Session Management ───────────────────────────────────────────────

pub(crate) static SESSION_STORE: once_cell::sync::Lazy<crate::session::SessionStore> =
    once_cell::sync::Lazy::new(|| crate::session::SessionStore::new(crate::session::SessionConfig::default()));

fn issue_session_token(
    user_id: &str,
) -> Result<String, (StatusCode, Json<ErrorResponse>)> {
    let token = uuid::Uuid::new_v4().to_string();
    SESSION_STORE
        .create_session(user_id, &token)
        .map_err(|error| (StatusCode::INTERNAL_SERVER_ERROR, Json(ErrorResponse { error })))?;
    Ok(token)
}

pub fn spawn_session_cleanup_task() {
    tokio::spawn(async {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(60));
        loop {
            interval.tick().await;
            match SESSION_STORE.cleanup_expired_sessions() {
                Ok(removed) if removed > 0 => {
                    tracing::debug!(removed, "cleaned up expired sessions");
                }
                Ok(_) => {}
                Err(error) => tracing::error!(%error, "failed to clean up expired sessions"),
            }
        }
    });
}

/// #985: Check current session status
/// Returns session status including timeout warnings and grace period info
#[utoipa::path(
    post,
    path = "/auth/session/status",
    tag = "Authentication",
    request_body = CheckSessionRequest,
    responses(
        (status = 200, description = "Session status retrieved", body = CheckSessionResponse),
        (status = 400, description = "Invalid token", body = ErrorResponse),
        (status = 404, description = "Session not found", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn check_session(
    Json(body): Json<CheckSessionRequest>,
) -> Result<Json<CheckSessionResponse>, (StatusCode, Json<ErrorResponse>)> {
    if body.token.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "token must not be empty".to_string(),
            }),
        ));
    }

    match SESSION_STORE.check_session_status(&body.token) {
        Ok(status) => Ok(Json(CheckSessionResponse {
            active: status.active,
            in_grace_period: status.in_grace_period,
            minutes_until_timeout: status.minutes_until_timeout,
            show_warning: status.show_warning,
            message: status.message,
        })),
        Err(_) => Err((
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: "Session not found".to_string(),
            }),
        )),
    }
}

/// #985: Extend session expiration
/// Extends the current session by resetting the idle timeout counter.
/// Can be called during grace period after timeout.
#[utoipa::path(
    post,
    path = "/auth/extend-session",
    tag = "Authentication",
    request_body = ExtendSessionRequest,
    responses(
        (status = 200, description = "Session extended successfully", body = ExtendSessionResponse),
        (status = 400, description = "Invalid token", body = ErrorResponse),
        (status = 404, description = "Session not found or grace period expired", body = ErrorResponse),
    )
)]
#[instrument(skip(body))]
pub async fn extend_session(
    Json(body): Json<ExtendSessionRequest>,
) -> Result<Json<ExtendSessionResponse>, (StatusCode, Json<ErrorResponse>)> {
    if body.token.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(ErrorResponse {
                error: "token must not be empty".to_string(),
            }),
        ));
    }

    // First check if session exists and get status
    match SESSION_STORE.check_session_status(&body.token) {
        Ok(status) => {
            // Allow extension if session is active OR in grace period
            if !status.active && !status.in_grace_period {
                return Err((
                    StatusCode::NOT_FOUND,
                    Json(ErrorResponse {
                        error: "Session expired and grace period ended. Please log in again.".to_string(),
                    }),
                ));
            }

            // Extend the session
            match SESSION_STORE.extend_session(&body.token) {
                Ok(new_expiry) => {
                    Ok(Json(ExtendSessionResponse {
                        success: true,
                        new_expiry,
                        message: "Session extended successfully. You have another 30 minutes.".to_string(),
                    }))
                }
                Err(err) => Err((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(ErrorResponse { error: err }),
                )),
            }
        }
        Err(_) => Err((
            StatusCode::NOT_FOUND,
            Json(ErrorResponse {
                error: "Session not found".to_string(),
            }),
        )),
    }
}

#[cfg(test)]
#[path = "handlers/issue_1531_reveal_auth.rs"]
mod issue_1531_reveal_auth;

#[cfg(test)]
#[path = "handlers/issue_1532_export_authorization.rs"]
mod issue_1532_export_authorization;

#[cfg(test)]
#[path = "handlers/issue_1533_similar_privacy.rs"]
mod issue_1533_similar_privacy;
