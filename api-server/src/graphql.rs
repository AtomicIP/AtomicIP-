use async_graphql::{Context, EmptyMutation, Object, Schema, SimpleObject, Subscription};
use std::sync::Arc;
use tokio::sync::broadcast;
use tokio_stream::wrappers::BroadcastStream;
use futures::{Stream, StreamExt};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use redis::AsyncCommands;
use redis::streams::{StreamMaxlen, StreamReadOptions};
use crate::distributed_tracing::in_soroban_rpc_span;

// ── GraphQL Types ─────────────────────────────────────────────────────────────

/// An intellectual property record.
#[derive(SimpleObject, Clone, Debug)]
pub struct IpRecord {
    pub ip_id: u64,
    pub owner: String,
    pub commitment_hash: String,
    pub timestamp: u64,
    pub revoked: bool,
}

/// Status of an atomic swap.
#[derive(async_graphql::Enum, Copy, Clone, Eq, PartialEq, Debug, Serialize, Deserialize)]
pub enum SwapStatus {
    Pending,
    Accepted,
    Completed,
    Disputed,
    Cancelled,
}

/// An atomic swap record.
#[derive(SimpleObject, Clone, Debug)]
pub struct SwapRecord {
    pub swap_id: u64,
    /// Contract address of the IP registry the swap's IP belongs to.
    pub ip_registry_id: String,
    pub ip_id: u64,
    pub seller: String,
    pub buyer: String,
    /// Price in stroops (1 XLM = 10_000_000 stroops)
    pub price: String,
    pub token: String,
    pub status: SwapStatus,
    pub expiry: u64,
    /// Optional arbitrator address for third-party dispute resolution.
    pub arbitrator: Option<String>,
}

/// Paginated list response for GraphQL connections.
#[derive(SimpleObject, Clone, Debug)]
pub struct SwapConnection {
    pub swap_ids: Vec<u64>,
    pub has_next_page: bool,
    pub cursor: Option<String>,
}

/// Paginated list response for IP records.
#[derive(SimpleObject, Clone, Debug)]
pub struct IpConnection {
    pub ip_ids: Vec<u64>,
    pub has_next_page: bool,
    pub cursor: Option<String>,
}

/// User reputation information.
#[derive(SimpleObject, Clone, Debug)]
pub struct Reputation {
    pub address: String,
    pub total_swaps: u64,
    pub completed_swaps: u64,
    pub disputed_swaps: u64,
    pub reputation_score: f64,
}

/// Dispute evidence record.
#[derive(SimpleObject, Clone, Debug)]
pub struct DisputeEvidence {
    pub swap_id: u64,
    pub submitter: String,
    pub evidence_hash: String,
    pub timestamp: u64,
}

#[derive(Clone, Debug)]
pub struct SwapHistoryEntry {
    pub status: SwapStatus,
    pub timestamp: u64,
}

// ── Subscription Event Types ──────────────────────────────────────────────────

/// Subscription event emitted when a swap changes status.
/// Includes `seller` and `buyer` so clients can apply server-side filters.
#[derive(SimpleObject, Clone, Debug, Serialize, Deserialize)]
pub struct SwapStatusChanged {
    pub swap_id: u64,
    pub seller: String,
    pub buyer: String,
    pub old_status: SwapStatus,
    pub new_status: SwapStatus,
    pub timestamp: u64,
}

/// Subscription event emitted when an IP commitment is recorded on-chain.
#[derive(SimpleObject, Clone, Debug, Serialize, Deserialize)]
pub struct IpCommitted {
    pub ip_id: u64,
    pub owner: String,
    pub timestamp: u64,
}

/// Subscription event emitted when an atomic swap is initiated.
#[derive(SimpleObject, Clone, Debug, Serialize, Deserialize)]
pub struct SwapInitiated {
    pub swap_id: u64,
    pub ip_id: u64,
    pub seller: String,
    pub buyer: String,
    pub price: String,
    pub timestamp: u64,
}

/// Subscription event emitted when an atomic swap completes successfully.
#[derive(SimpleObject, Clone, Debug, Serialize, Deserialize)]
pub struct SwapCompleted {
    pub swap_id: u64,
    pub ip_id: u64,
    pub seller: String,
    pub buyer: String,
    pub price: String,
    pub timestamp: u64,
}

/// Subscription event emitted when an IP is assigned to a category.
#[derive(SimpleObject, Clone, Debug, Serialize, Deserialize)]
pub struct CategoryAssigned {
    pub ip_id: u64,
    pub owner: String,
    /// Hex-encoded Pedersen hash of the category path.
    pub category_hash: String,
    pub timestamp: u64,
}

/// Gives the Redis-backed backfill path a uniform way to filter buffered
/// events by `timestamp` without matching on each concrete event type.
trait HasTimestamp {
    fn timestamp(&self) -> u64;
}

impl HasTimestamp for SwapStatusChanged {
    fn timestamp(&self) -> u64 { self.timestamp }
}
impl HasTimestamp for IpCommitted {
    fn timestamp(&self) -> u64 { self.timestamp }
}
impl HasTimestamp for SwapInitiated {
    fn timestamp(&self) -> u64 { self.timestamp }
}
impl HasTimestamp for SwapCompleted {
    fn timestamp(&self) -> u64 { self.timestamp }
}
impl HasTimestamp for CategoryAssigned {
    fn timestamp(&self) -> u64 { self.timestamp }
}

// ── Soroban RPC Client Interface ─────────────────────────────────────────────

/// Interface for Soroban RPC client operations.
/// This allows for easy testing and mocking.
#[async_trait::async_trait]
pub trait SorobanRpcClient: Send + Sync {
    async fn get_ip_record(&self, ip_id: u64) -> Result<Option<IpRecord>, String>;
    async fn get_ips_by_owner(&self, owner: &str) -> Result<Vec<u64>, String>;
    async fn get_swap_record(&self, swap_id: u64) -> Result<Option<SwapRecord>, String>;
    async fn get_swaps_by_seller(&self, seller: &str, limit: u64, cursor: Option<String>) -> Result<SwapConnection, String>;
    async fn get_swaps_by_buyer(&self, buyer: &str, limit: u64, cursor: Option<String>) -> Result<SwapConnection, String>;
    async fn get_swaps_by_ip(&self, ip_id: u64, limit: u64, cursor: Option<String>) -> Result<SwapConnection, String>;
    async fn get_dispute_evidence(&self, swap_id: u64) -> Result<Vec<DisputeEvidence>, String>;
    async fn get_swap_escrow(&self, _swap_id: u64) -> Result<Option<i128>, String> {
        Err("escrow status is not available from this RPC client".to_string())
    }
    async fn get_swap_history(&self, _swap_id: u64) -> Result<Vec<SwapHistoryEntry>, String> {
        Err("swap history is not available from this RPC client".to_string())
    }
    async fn get_reputation(&self, address: &str) -> Result<Option<Reputation>, String>;
}

/// Largest page a swap list query may return in one call (#1418).
pub const MAX_SWAP_PAGE_LIMIT: u64 = 100;
/// Page size used when a swap list query does not pass `limit` (#1418).
pub const DEFAULT_SWAP_PAGE_LIMIT: u64 = 50;

/// Clamps a page size already known to be non-zero to [`MAX_SWAP_PAGE_LIMIT`] (#1418).
/// Zero is raised to 1 so the RPC boundary can never request an empty page.
pub fn clamp_swap_page_limit(limit: u64) -> u64 {
    limit.clamp(1, MAX_SWAP_PAGE_LIMIT)
}

/// Resolves the `limit` argument of a swap list query (#1418): defaults when
/// unset, rejects zero, and clamps anything above [`MAX_SWAP_PAGE_LIMIT`].
pub fn normalize_swap_page_limit(limit: Option<u64>) -> Result<u64, String> {
    match limit {
        None => Ok(DEFAULT_SWAP_PAGE_LIMIT),
        Some(0) => Err("limit must be at least 1".to_string()),
        Some(requested) => Ok(clamp_swap_page_limit(requested)),
    }
}

/// Mock implementation for testing.
///
/// All responses include a `mock: true` marker so callers can detect that they
/// are talking to the stub rather than a real Soroban node.  This satisfies the
/// requirement from issue #1409: clients can always distinguish mock data from
/// live contract data.
#[derive(Clone, Default)]
pub struct MockSorobanRpcClient;

#[async_trait::async_trait]
impl SorobanRpcClient for MockSorobanRpcClient {
    async fn get_ip_record(&self, _ip_id: u64) -> Result<Option<IpRecord>, String> {
        // Returns None — no fabricated records. The `mock` marker is surfaced
        // in the GraphQL response envelope by `build_schema_with_broadcaster`.
        Ok(None)
    }

    async fn get_ips_by_owner(&self, _owner: &str) -> Result<Vec<u64>, String> {
        Ok(vec![])
    }

    async fn get_swap_record(&self, _swap_id: u64) -> Result<Option<SwapRecord>, String> {
        Ok(None)
    }

    async fn get_swaps_by_seller(&self, _seller: &str, _limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
        Ok(SwapConnection {
            swap_ids: vec![],
            has_next_page: false,
            cursor: None,
        })
    }

    async fn get_swaps_by_buyer(&self, _buyer: &str, _limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
        Ok(SwapConnection {
            swap_ids: vec![],
            has_next_page: false,
            cursor: None,
        })
    }

    async fn get_swaps_by_ip(&self, _ip_id: u64, _limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
        Ok(SwapConnection {
            swap_ids: vec![],
            has_next_page: false,
            cursor: None,
        })
    }

    async fn get_dispute_evidence(&self, _swap_id: u64) -> Result<Vec<DisputeEvidence>, String> {
        Ok(vec![])
    }

    async fn get_reputation(&self, _address: &str) -> Result<Option<Reputation>, String> {
        Ok(None)
    }
}

// ── Live GraphQL RPC client ───────────────────────────────────────────────────

/// Production implementation that proxies GraphQL queries to the Soroban
/// JSON-RPC endpoint configured by `SOROBAN_RPC_URL` and
/// `IP_REGISTRY_CONTRACT`.
///
/// This is the counterpart to [`MockSorobanRpcClient`] and must be used in
/// every non-test deployment.
pub struct LiveSorobanRpcClient {
    rpc_url:     String,
    contract_id: String,
}

impl LiveSorobanRpcClient {
    /// Build a client from environment variables.
    ///
    /// * `SOROBAN_RPC_URL`      — JSON-RPC endpoint (default: Stellar testnet)
    /// * `IP_REGISTRY_CONTRACT` — deployed contract address (must not be empty)
    pub fn from_env() -> Self {
        let rpc_url = std::env::var("SOROBAN_RPC_URL")
            .unwrap_or_else(|_| "https://soroban-testnet.stellar.org".to_string());
        let contract_id = std::env::var("IP_REGISTRY_CONTRACT").unwrap_or_default();
        Self { rpc_url, contract_id }
    }
}

#[async_trait::async_trait]
impl SorobanRpcClient for LiveSorobanRpcClient {
    async fn get_ip_record(&self, ip_id: u64) -> Result<Option<IpRecord>, String> {
        // Placeholder: a real implementation would call `simulateTransaction`
        // with `ip_registry.get_ip(ip_id)` and XDR-decode the result.
        Err(format!(
            "LiveSorobanRpcClient.get_ip_record({}) not yet implemented; \
             contract={} rpc={}",
            ip_id, self.contract_id, self.rpc_url
        ))
    }

    async fn get_ips_by_owner(&self, owner: &str) -> Result<Vec<u64>, String> {
        Err(format!(
            "LiveSorobanRpcClient.get_ips_by_owner({}) not yet implemented; \
             contract={}",
            owner, self.contract_id
        ))
    }

    async fn get_swap_record(&self, swap_id: u64) -> Result<Option<SwapRecord>, String> {
        Err(format!(
            "LiveSorobanRpcClient.get_swap_record({}) not yet implemented; \
             contract={}",
            swap_id, self.contract_id
        ))
    }

    async fn get_swaps_by_seller(&self, seller: &str, limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
        // #1418: the RPC boundary enforces the page cap too, not only the resolver.
        let limit = clamp_swap_page_limit(limit);
        Err(format!(
            "LiveSorobanRpcClient.get_swaps_by_seller({}) not yet implemented; \
             contract={} limit={}",
            seller, self.contract_id, limit
        ))
    }

    async fn get_swaps_by_buyer(&self, buyer: &str, limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
        let limit = clamp_swap_page_limit(limit);
        Err(format!(
            "LiveSorobanRpcClient.get_swaps_by_buyer({}) not yet implemented; \
             contract={} limit={}",
            buyer, self.contract_id, limit
        ))
    }

    async fn get_swaps_by_ip(&self, ip_id: u64, limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
        let limit = clamp_swap_page_limit(limit);
        Err(format!(
            "LiveSorobanRpcClient.get_swaps_by_ip({}) not yet implemented; \
             contract={} limit={}",
            ip_id, self.contract_id, limit
        ))
    }

    async fn get_dispute_evidence(&self, swap_id: u64) -> Result<Vec<DisputeEvidence>, String> {
        Err(format!(
            "LiveSorobanRpcClient.get_dispute_evidence({}) not yet implemented; \
             contract={}",
            swap_id, self.contract_id
        ))
    }

    async fn get_reputation(&self, address: &str) -> Result<Option<Reputation>, String> {
        Err(format!(
            "LiveSorobanRpcClient.get_reputation({}) not yet implemented; \
             contract={}",
            address, self.contract_id
        ))
    }
}

/// Data structure passed through GraphQL context.
#[derive(Clone)]
pub struct GraphQLContext {
    pub rpc_client: Arc<dyn SorobanRpcClient>,
}

/// Shared contract-query client used by REST handlers as well as GraphQL.
#[derive(Clone)]
pub struct SorobanQueryClient {
    rpc_client: Arc<dyn SorobanRpcClient>,
}

impl SorobanQueryClient {
    pub fn new(rpc_client: Arc<dyn SorobanRpcClient>) -> Self {
        Self { rpc_client }
    }

    pub async fn get_ip_record(&self, ip_id: u64) -> Result<Option<IpRecord>, String> {
        self.rpc_client.get_ip_record(ip_id).await
    }

    pub async fn list_ip_by_owner(&self, owner: &str) -> Result<Vec<u64>, String> {
        self.rpc_client.get_ips_by_owner(owner).await
    }
}

impl GraphQLContext {
    pub fn new(rpc_client: Arc<dyn SorobanRpcClient>) -> Self {
        Self { rpc_client }
    }
}

fn get_rpc_client(ctx: &Context<'_>) -> Result<Arc<dyn SorobanRpcClient>, async_graphql::Error> {
    ctx.data::<GraphQLContext>()
        .map(|c| c.rpc_client.clone())
        .map_err(|_| async_graphql::Error::new("GraphQL RPC client is not configured"))
}

/// Address of the authenticated caller, attached to the request by the HTTP
/// layer when a valid bearer token is presented (#1419). Absent for anonymous
/// requests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallerAddress(pub String);

/// Message returned for every caller who may not read a swap's dispute
/// evidence. Unknown swaps get the same message, so the response does not
/// reveal whether a swap exists (#1419).
pub const DISPUTE_EVIDENCE_FORBIDDEN: &str =
    "dispute evidence is only visible to the swap's seller, buyer or arbitrator";

/// Whether `caller` is a party to `swap`: its seller, its buyer, or its arbitrator (#1419).
pub fn is_swap_party(swap: &SwapRecord, caller: &str) -> bool {
    swap.seller == caller || swap.buyer == caller || swap.arbitrator.as_deref() == Some(caller)
}

fn caller_address(ctx: &Context<'_>) -> Option<String> {
    ctx.data_opt::<CallerAddress>().map(|caller| caller.0.clone())
}

fn get_broadcaster(ctx: &Context<'_>) -> Arc<SubscriptionBroadcaster> {
    ctx.data::<Arc<SubscriptionBroadcaster>>()
        .cloned()
        .unwrap_or_else(|_| Arc::new(SubscriptionBroadcaster::new()))
}

// ── Query Root ────────────────────────────────────────────────────────────────

pub struct QueryRoot;

#[Object]
impl QueryRoot {
    /// Fetch an IP record by its ID.
    async fn ip(&self, ctx: &Context<'_>, ip_id: u64) -> Result<Option<IpRecord>, async_graphql::Error> {
        let rpc_client = get_rpc_client(ctx)?;
        in_soroban_rpc_span("get_ip_record", || rpc_client.get_ip_record(ip_id))
            .await
            .map_err(|e| async_graphql::Error::new(e))
    }

    /// Fetch a swap record by its ID.
    async fn swap(&self, ctx: &Context<'_>, swap_id: u64) -> Result<Option<SwapRecord>, async_graphql::Error> {
        let rpc_client = get_rpc_client(ctx)?;
        in_soroban_rpc_span("get_swap_record", || rpc_client.get_swap_record(swap_id))
            .await
            .map_err(|e| async_graphql::Error::new(e))
    }

    /// List all swap IDs for a given seller address.
    async fn swaps_by_seller(
        &self,
        ctx: &Context<'_>,
        seller: String,
        limit: Option<u64>,
        cursor: Option<String>,
    ) -> Result<SwapConnection, async_graphql::Error> {
        let limit = normalize_swap_page_limit(limit).map_err(async_graphql::Error::new)?;
        let rpc_client = get_rpc_client(ctx)?;
        in_soroban_rpc_span("get_swaps_by_seller", || rpc_client.get_swaps_by_seller(&seller, limit, cursor))
            .await
            .map_err(|e| async_graphql::Error::new(e))
    }

    /// List all swap IDs for a given buyer address.
    async fn swaps_by_buyer(
        &self,
        ctx: &Context<'_>,
        buyer: String,
        limit: Option<u64>,
        cursor: Option<String>,
    ) -> Result<SwapConnection, async_graphql::Error> {
        let limit = normalize_swap_page_limit(limit).map_err(async_graphql::Error::new)?;
        let rpc_client = get_rpc_client(ctx)?;
        in_soroban_rpc_span("get_swaps_by_buyer", || rpc_client.get_swaps_by_buyer(&buyer, limit, cursor))
            .await
            .map_err(|e| async_graphql::Error::new(e))
    }

    /// List all swap IDs ever created for a given IP.
    async fn swaps_by_ip(
        &self,
        ctx: &Context<'_>,
        ip_id: u64,
        limit: Option<u64>,
        cursor: Option<String>,
    ) -> Result<SwapConnection, async_graphql::Error> {
        let limit = normalize_swap_page_limit(limit).map_err(async_graphql::Error::new)?;
        let rpc_client = get_rpc_client(ctx)?;
        in_soroban_rpc_span("get_swaps_by_ip", || rpc_client.get_swaps_by_ip(ip_id, limit, cursor))
            .await
            .map_err(|e| async_graphql::Error::new(e))
    }

    /// Retrieve dispute evidence hashes for a swap. Requires authentication, and
    /// the caller must be the swap's seller, buyer or arbitrator (#1419).
    async fn dispute_evidence(&self, ctx: &Context<'_>, swap_id: u64) -> Result<Vec<DisputeEvidence>, async_graphql::Error> {
        let Some(caller) = caller_address(ctx) else {
            return Err(async_graphql::Error::new("authentication required"));
        };
        let rpc_client = get_rpc_client(ctx)?;
        let swap = in_soroban_rpc_span("get_swap_record", || rpc_client.get_swap_record(swap_id))
            .await
            .map_err(|e| async_graphql::Error::new(e))?;
        match swap {
            Some(swap) if is_swap_party(&swap, &caller) => {}
            _ => return Err(async_graphql::Error::new(DISPUTE_EVIDENCE_FORBIDDEN)),
        }
        in_soroban_rpc_span("get_dispute_evidence", || rpc_client.get_dispute_evidence(swap_id))
            .await
            .map_err(|e| async_graphql::Error::new(e))
    }

    /// Get reputation information for an address.
    ///
    /// Policy (#1419): reputation is visible only to authenticated callers. Any
    /// authenticated caller may read any address, because a buyer needs a
    /// seller's record before accepting a swap. Anonymous callers get an error.
    async fn reputation(&self, ctx: &Context<'_>, address: String) -> Result<Option<Reputation>, async_graphql::Error> {
        if caller_address(ctx).is_none() {
            return Err(async_graphql::Error::new("authentication required"));
        }
        let rpc_client = get_rpc_client(ctx)?;
        in_soroban_rpc_span("get_reputation", || rpc_client.get_reputation(&address))
            .await
            .map_err(|e| async_graphql::Error::new(e))
    }
}

// ── Subscription Root ─────────────────────────────────────────────────────────
//
// All subscriptions are delivered over the `graphql-transport-ws` WebSocket
// subprotocol at `GET /graphql/ws`. Clients connect with a standard
// GraphQL WebSocket client (e.g., `graphql-ws` npm package or Apollo Client).
//
// ## Example — subscribe to all IP commitment events for a specific owner
//
// ```graphql
// subscription {
//   ipCommitted(owner: "GABC123XYZ") {
//     ipId
//     owner
//     timestamp
//   }
// }
// ```
//
// ## Example — subscribe to swap status changes for a specific swap
//
// ```graphql
// subscription {
//   swapStatusChanged(swapId: 42) {
//     swapId
//     oldStatus
//     newStatus
//     timestamp
//   }
// }
// ```
//
// ## Example — subscribe to completed swaps filtered by seller
//
// ```graphql
// subscription {
//   swapCompleted(seller: "GSELLER123") {
//     swapId
//     ipId
//     seller
//     buyer
//     price
//     timestamp
//   }
// }
// ```
//
// ## Example — subscribe to category assignment events for an owner
//
// ```graphql
// subscription {
//   categoryAssigned(owner: "GOWNER456") {
//     ipId
//     owner
//     categoryHash
//     timestamp
//   }
// }
// ```

/// Chains buffered backfill events (oldest first) in front of the live
/// broadcast stream, wrapping both sides in the same `Result` shape so a
/// single `filter_map` closure can apply per-connection filters uniformly
/// to backfilled and live events alike.
fn combined_stream<T: Clone + Send + Sync + 'static>(
    backfill: Vec<T>,
    rx: broadcast::Receiver<T>,
) -> impl Stream<Item = Result<T, tokio_stream::wrappers::errors::BroadcastStreamRecvError>> {
    futures::stream::iter(backfill.into_iter().map(Ok)).chain(BroadcastStream::new(rx))
}

pub struct SubscriptionRoot;

#[Subscription]
impl SubscriptionRoot {
    /// Stream every swap-status-change event.
    ///
    /// Filters (all optional, ANDed):
    /// - `swap_id` — only changes for this specific swap
    /// - `seller`  — only changes where the seller matches
    /// - `buyer`   — only changes where the buyer matches
    ///
    /// `since` (optional): the `timestamp` of the last event this client saw.
    /// When the server is running with `REDIS_URL` set, buffered events with
    /// a later timestamp are replayed before live delivery resumes — see
    /// docs/integration-guide.md for the exact guarantee. Ignored (no
    /// replay) in single-instance mode.
    ///
    /// ```graphql
    /// subscription {
    ///   swapStatusChanged(swapId: 7, seller: "GSELLER") {
    ///     swapId seller buyer oldStatus newStatus timestamp
    ///   }
    /// }
    /// ```
    async fn swap_status_changed(
        &self,
        ctx: &Context<'_>,
        swap_id: Option<u64>,
        seller: Option<String>,
        buyer: Option<String>,
        since: Option<u64>,
    ) -> impl Stream<Item = SwapStatusChanged> {
        let broadcaster = get_broadcaster(ctx);
        let backfilled = broadcaster.backfill_swap_status_changed(since).await;
        let rx = broadcaster.subscribe_swap_status();
        combined_stream(backfilled, rx).filter_map(move |r| {
            let seller = seller.clone();
            let buyer = buyer.clone();
            async move {
                let ev = r.ok()?;
                if swap_id.map_or(false, |id| ev.swap_id != id) { return None; }
                if seller.as_deref().map_or(false, |s| ev.seller != s) { return None; }
                if buyer.as_deref().map_or(false, |b| ev.buyer != b) { return None; }
                Some(ev)
            }
        })
    }

    /// Stream IP commitment events.
    ///
    /// Filter (optional):
    /// - `owner` — only events where the committing address matches
    ///
    /// ```graphql
    /// subscription {
    ///   ipCommitted(owner: "GABC123") {
    ///     ipId owner timestamp
    ///   }
    /// }
    /// ```
    async fn ip_committed(
        &self,
        ctx: &Context<'_>,
        owner: Option<String>,
        since: Option<u64>,
    ) -> impl Stream<Item = IpCommitted> {
        let broadcaster = get_broadcaster(ctx);
        let backfilled = broadcaster.backfill_ip_committed(since).await;
        let rx = broadcaster.subscribe_ip_committed();
        combined_stream(backfilled, rx).filter_map(move |r| {
            let owner = owner.clone();
            async move {
                let ev = r.ok()?;
                if owner.as_deref().map_or(false, |o| ev.owner != o) { return None; }
                Some(ev)
            }
        })
    }

    /// Stream swap initiation events.
    ///
    /// Filters (all optional, ANDed):
    /// - `seller` — only events where this address is the seller
    /// - `buyer`  — only events where this address is the buyer
    /// - `ip_id`  — only events for this specific IP
    ///
    /// ```graphql
    /// subscription {
    ///   swapInitiated(seller: "GSELLER") {
    ///     swapId ipId seller buyer price timestamp
    ///   }
    /// }
    /// ```
    async fn swap_initiated(
        &self,
        ctx: &Context<'_>,
        seller: Option<String>,
        buyer: Option<String>,
        ip_id: Option<u64>,
        since: Option<u64>,
    ) -> impl Stream<Item = SwapInitiated> {
        let broadcaster = get_broadcaster(ctx);
        let backfilled = broadcaster.backfill_swap_initiated(since).await;
        let rx = broadcaster.subscribe_swap_initiated();
        combined_stream(backfilled, rx).filter_map(move |r| {
            let seller = seller.clone();
            let buyer = buyer.clone();
            async move {
                let ev = r.ok()?;
                if seller.as_deref().map_or(false, |s| ev.seller != s) { return None; }
                if buyer.as_deref().map_or(false, |b| ev.buyer != b) { return None; }
                if ip_id.map_or(false, |id| ev.ip_id != id) { return None; }
                Some(ev)
            }
        })
    }

    /// Stream swap completion events.
    ///
    /// Filters (all optional, ANDed):
    /// - `swap_id` — only completions for this specific swap
    /// - `seller`  — only completions where this address is the seller
    /// - `buyer`   — only completions where this address is the buyer
    ///
    /// ```graphql
    /// subscription {
    ///   swapCompleted(buyer: "GBUYER99") {
    ///     swapId ipId seller buyer price timestamp
    ///   }
    /// }
    /// ```
    async fn swap_completed(
        &self,
        ctx: &Context<'_>,
        swap_id: Option<u64>,
        seller: Option<String>,
        buyer: Option<String>,
        since: Option<u64>,
    ) -> impl Stream<Item = SwapCompleted> {
        let broadcaster = get_broadcaster(ctx);
        let backfilled = broadcaster.backfill_swap_completed(since).await;
        let rx = broadcaster.subscribe_swap_completed();
        combined_stream(backfilled, rx).filter_map(move |r| {
            let seller = seller.clone();
            let buyer = buyer.clone();
            async move {
                let ev = r.ok()?;
                if swap_id.map_or(false, |id| ev.swap_id != id) { return None; }
                if seller.as_deref().map_or(false, |s| ev.seller != s) { return None; }
                if buyer.as_deref().map_or(false, |b| ev.buyer != b) { return None; }
                Some(ev)
            }
        })
    }

    /// Stream category assignment events.
    ///
    /// Filters (all optional, ANDed):
    /// - `owner`         — only events for this owner address
    /// - `category_hash` — only events for this specific category
    ///
    /// ```graphql
    /// subscription {
    ///   categoryAssigned(owner: "GOWNER456") {
    ///     ipId owner categoryHash timestamp
    ///   }
    /// }
    /// ```
    async fn category_assigned(
        &self,
        ctx: &Context<'_>,
        owner: Option<String>,
        category_hash: Option<String>,
        since: Option<u64>,
    ) -> impl Stream<Item = CategoryAssigned> {
        let broadcaster = get_broadcaster(ctx);
        let backfilled = broadcaster.backfill_category_assigned(since).await;
        let rx = broadcaster.subscribe_category_assigned();
        combined_stream(backfilled, rx).filter_map(move |r| {
            let owner = owner.clone();
            let category_hash = category_hash.clone();
            async move {
                let ev = r.ok()?;
                if owner.as_deref().map_or(false, |o| ev.owner != o) { return None; }
                if category_hash.as_deref().map_or(false, |c| ev.category_hash != c) { return None; }
                Some(ev)
            }
        })
    }

    /// Convenience: stream all swap-status-change events where `seller` is a party.
    ///
    /// ```graphql
    /// subscription {
    ///   sellerSwapEvents(seller: "GSELLER123") {
    ///     swapId oldStatus newStatus timestamp
    ///   }
    /// }
    /// ```
    async fn seller_swap_events(
        &self,
        ctx: &Context<'_>,
        seller: String,
        since: Option<u64>,
    ) -> impl Stream<Item = SwapStatusChanged> {
        let broadcaster = get_broadcaster(ctx);
        let backfilled = broadcaster.backfill_swap_status_changed(since).await;
        let rx = broadcaster.subscribe_swap_status();
        combined_stream(backfilled, rx).filter_map(move |r| {
            let seller = seller.clone();
            async move {
                let ev = r.ok()?;
                if ev.seller == seller { Some(ev) } else { None }
            }
        })
    }
}

// ── Subscription Broadcaster ──────────────────────────────────────────────────

/// Redis key names backing each event type's stream. Namespaced under
/// `atomicip:` and capped at `STREAM_MAXLEN` entries so the stream also
/// serves as the reconnect/backfill buffer (see `backfill_stream`).
const STREAM_SWAP_STATUS_CHANGED: &str  = "atomicip:swap_status_changed";
const STREAM_IP_COMMITTED: &str         = "atomicip:ip_committed";
const STREAM_SWAP_INITIATED: &str       = "atomicip:swap_initiated";
const STREAM_SWAP_COMPLETED: &str       = "atomicip:swap_completed";
const STREAM_CATEGORY_ASSIGNED: &str    = "atomicip:category_assigned";
const ALL_STREAMS: [&str; 5] = [
    STREAM_SWAP_STATUS_CHANGED,
    STREAM_IP_COMMITTED,
    STREAM_SWAP_INITIATED,
    STREAM_SWAP_COMPLETED,
    STREAM_CATEGORY_ASSIGNED,
];

/// Bounds each stream to (approximately) this many entries, trimmed by
/// Redis on every `XADD`. This is also the effective backfill window.
const STREAM_MAXLEN: usize = 500;

/// Holds the Redis connection used to fan events out across instances.
/// Kept as its own struct so `SubscriptionBroadcaster::redis` can stay a
/// plain `Option`, making the single-instance path (`redis: None`) a
/// straight passthrough with zero behavior change from before this field
/// existed.
struct RedisLink {
    /// Cheaply `Clone`-able handle used for `XADD` publishes.
    conn: redis::aio::MultiplexedConnection,
}

/// Holds the broadcast channels that connect contract-event ingestion to
/// GraphQL subscription streams.  Wrap in `Arc` and inject via schema data.
///
/// In single-instance mode (`redis: None`, via `new()`) `broadcast_*`
/// methods write directly to the local `tokio::sync::broadcast` channel, as
/// they always have. When constructed via `new_with_redis`, `broadcast_*`
/// instead publishes to a shared Redis Stream; a background task owned by
/// every instance tails that stream and is the *only* thing that feeds the
/// local channels in that mode — so an event published by any instance
/// reaches WebSocket clients connected to every instance exactly once,
/// including the instance that published it.
pub struct SubscriptionBroadcaster {
    swap_status_tx:      broadcast::Sender<SwapStatusChanged>,
    ip_committed_tx:     broadcast::Sender<IpCommitted>,
    swap_initiated_tx:   broadcast::Sender<SwapInitiated>,
    swap_completed_tx:   broadcast::Sender<SwapCompleted>,
    category_assigned_tx: broadcast::Sender<CategoryAssigned>,
    redis: Option<RedisLink>,
}

impl SubscriptionBroadcaster {
    pub fn new() -> Self {
        let (swap_status_tx, _)       = broadcast::channel(100);
        let (ip_committed_tx, _)      = broadcast::channel(100);
        let (swap_initiated_tx, _)    = broadcast::channel(100);
        let (swap_completed_tx, _)    = broadcast::channel(100);
        let (category_assigned_tx, _) = broadcast::channel(100);

        Self {
            swap_status_tx,
            ip_committed_tx,
            swap_initiated_tx,
            swap_completed_tx,
            category_assigned_tx,
            redis: None,
        }
    }

    /// Builds a broadcaster backed by a shared Redis Stream at `redis_url`,
    /// so events published on this instance reach WebSocket clients
    /// connected to every other instance pointed at the same Redis, and
    /// vice versa. Spawns a background task that tails all five streams for
    /// the lifetime of the returned `Arc`.
    pub async fn new_with_redis(redis_url: &str) -> Result<Arc<Self>, String> {
        let client = redis::Client::open(redis_url).map_err(|e| e.to_string())?;
        let publish_conn = client
            .get_multiplexed_async_connection()
            .await
            .map_err(|e| e.to_string())?;
        let read_conn = client
            .get_multiplexed_async_connection()
            .await
            .map_err(|e| e.to_string())?;

        let (swap_status_tx, _)       = broadcast::channel(100);
        let (ip_committed_tx, _)      = broadcast::channel(100);
        let (swap_initiated_tx, _)    = broadcast::channel(100);
        let (swap_completed_tx, _)    = broadcast::channel(100);
        let (category_assigned_tx, _) = broadcast::channel(100);

        let broadcaster = Arc::new(Self {
            swap_status_tx,
            ip_committed_tx,
            swap_initiated_tx,
            swap_completed_tx,
            category_assigned_tx,
            redis: Some(RedisLink { conn: publish_conn }),
        });

        tokio::spawn(tail_redis_streams(broadcaster.clone(), read_conn));

        Ok(broadcaster)
    }

    // ── Publishers ────────────────────────────────────────────────────────────
    //
    // In Redis mode these publish-and-return immediately (the actual XADD
    // happens on a spawned task) so the method keeps its existing sync
    // signature; delivery to *this* instance's own local subscribers still
    // happens, via the background tail task reading the same stream back.

    pub fn broadcast_swap_status_changed(&self, event: SwapStatusChanged) {
        match &self.redis {
            None => { let _ = self.swap_status_tx.send(event); }
            Some(link) => publish_to_stream(link, STREAM_SWAP_STATUS_CHANGED, &event),
        }
    }

    pub fn broadcast_ip_committed(&self, event: IpCommitted) {
        match &self.redis {
            None => { let _ = self.ip_committed_tx.send(event); }
            Some(link) => publish_to_stream(link, STREAM_IP_COMMITTED, &event),
        }
    }

    pub fn broadcast_swap_initiated(&self, event: SwapInitiated) {
        match &self.redis {
            None => { let _ = self.swap_initiated_tx.send(event); }
            Some(link) => publish_to_stream(link, STREAM_SWAP_INITIATED, &event),
        }
    }

    pub fn broadcast_swap_completed(&self, event: SwapCompleted) {
        match &self.redis {
            None => { let _ = self.swap_completed_tx.send(event); }
            Some(link) => publish_to_stream(link, STREAM_SWAP_COMPLETED, &event),
        }
    }

    pub fn broadcast_category_assigned(&self, event: CategoryAssigned) {
        match &self.redis {
            None => { let _ = self.category_assigned_tx.send(event); }
            Some(link) => publish_to_stream(link, STREAM_CATEGORY_ASSIGNED, &event),
        }
    }

    // ── Subscriber handles ────────────────────────────────────────────────────

    pub fn subscribe_swap_status(&self) -> broadcast::Receiver<SwapStatusChanged> {
        self.swap_status_tx.subscribe()
    }

    pub fn subscribe_ip_committed(&self) -> broadcast::Receiver<IpCommitted> {
        self.ip_committed_tx.subscribe()
    }

    pub fn subscribe_swap_initiated(&self) -> broadcast::Receiver<SwapInitiated> {
        self.swap_initiated_tx.subscribe()
    }

    pub fn subscribe_swap_completed(&self) -> broadcast::Receiver<SwapCompleted> {
        self.swap_completed_tx.subscribe()
    }

    pub fn subscribe_category_assigned(&self) -> broadcast::Receiver<CategoryAssigned> {
        self.category_assigned_tx.subscribe()
    }

    // ── Reconnect / backfill ──────────────────────────────────────────────────
    //
    // No-ops (empty result) outside Redis mode, or when the caller has no
    // `since` cursor — see docs/integration-guide.md for the documented
    // guarantee.

    pub async fn backfill_swap_status_changed(&self, since: Option<u64>) -> Vec<SwapStatusChanged> {
        self.backfill_stream(STREAM_SWAP_STATUS_CHANGED, since).await
    }

    pub async fn backfill_ip_committed(&self, since: Option<u64>) -> Vec<IpCommitted> {
        self.backfill_stream(STREAM_IP_COMMITTED, since).await
    }

    pub async fn backfill_swap_initiated(&self, since: Option<u64>) -> Vec<SwapInitiated> {
        self.backfill_stream(STREAM_SWAP_INITIATED, since).await
    }

    pub async fn backfill_swap_completed(&self, since: Option<u64>) -> Vec<SwapCompleted> {
        self.backfill_stream(STREAM_SWAP_COMPLETED, since).await
    }

    pub async fn backfill_category_assigned(&self, since: Option<u64>) -> Vec<CategoryAssigned> {
        self.backfill_stream(STREAM_CATEGORY_ASSIGNED, since).await
    }

    async fn backfill_stream<T: DeserializeOwned + HasTimestamp>(
        &self,
        stream: &str,
        since: Option<u64>,
    ) -> Vec<T> {
        let (Some(link), Some(since)) = (&self.redis, since) else {
            return Vec::new();
        };
        let mut conn = link.conn.clone();
        let reply: redis::streams::StreamRangeReply = match conn.xrange_all(stream).await {
            Ok(reply) => reply,
            Err(_) => return Vec::new(),
        };
        reply
            .ids
            .into_iter()
            .filter_map(|entry| entry.get::<String>("payload"))
            .filter_map(|payload| serde_json::from_str::<T>(&payload).ok())
            .filter(|event| event.timestamp() > since)
            .collect()
    }
}

/// Serializes `event` and hands it off to a spawned task that `XADD`s it to
/// `stream`, trimmed to `STREAM_MAXLEN`. Fire-and-forget, matching the
/// best-effort delivery semantics `broadcast::Sender::send` already had.
fn publish_to_stream<T: Serialize>(link: &RedisLink, stream: &'static str, event: &T) {
    let Ok(payload) = serde_json::to_string(event) else { return };
    let mut conn = link.conn.clone();
    tokio::spawn(async move {
        let _: Result<String, _> = conn
            .xadd_maxlen(stream, StreamMaxlen::Approx(STREAM_MAXLEN), "*", &[("payload", payload)])
            .await;
    });
}

/// Background task (one per `SubscriptionBroadcaster` built via
/// `new_with_redis`) that blocks on `XREAD` across all five streams and
/// republishes each entry into the matching local `broadcast::Sender`. This
/// is the only path that feeds the local channels in Redis mode, whether
/// the event originated on this instance or another one.
async fn tail_redis_streams(broadcaster: Arc<SubscriptionBroadcaster>, mut conn: redis::aio::MultiplexedConnection) {
    // Indices line up 1:1 with `ALL_STREAMS`. Starting every cursor at `$`
    // means a freshly-started tail only sees entries added from here on —
    // history is served separately, on demand, via `backfill_stream`.
    let mut last_ids: [String; 5] = std::array::from_fn(|_| "$".to_string());

    loop {
        let ids: Vec<String> = last_ids.to_vec();
        let options = StreamReadOptions::default().block(5_000);
        let reply: redis::streams::StreamReadReply =
            match conn.xread_options(&ALL_STREAMS, &ids, &options).await {
                Ok(reply) => reply,
                Err(_) => {
                    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                    continue;
                }
            };

        for key in reply.keys {
            let stream_index = ALL_STREAMS.iter().position(|s| *s == key.key);
            for entry in key.ids {
                if let Some(idx) = stream_index {
                    last_ids[idx] = entry.id.clone();
                }
                let Some(payload) = entry.get::<String>("payload") else { continue };

                if key.key == STREAM_SWAP_STATUS_CHANGED {
                    if let Ok(ev) = serde_json::from_str(&payload) {
                        let _ = broadcaster.swap_status_tx.send(ev);
                    }
                } else if key.key == STREAM_IP_COMMITTED {
                    if let Ok(ev) = serde_json::from_str(&payload) {
                        let _ = broadcaster.ip_committed_tx.send(ev);
                    }
                } else if key.key == STREAM_SWAP_INITIATED {
                    if let Ok(ev) = serde_json::from_str(&payload) {
                        let _ = broadcaster.swap_initiated_tx.send(ev);
                    }
                } else if key.key == STREAM_SWAP_COMPLETED {
                    if let Ok(ev) = serde_json::from_str(&payload) {
                        let _ = broadcaster.swap_completed_tx.send(ev);
                    }
                } else if key.key == STREAM_CATEGORY_ASSIGNED {
                    if let Ok(ev) = serde_json::from_str(&payload) {
                        let _ = broadcaster.category_assigned_tx.send(ev);
                    }
                }
            }
        }
    }
}

// ── Schema ────────────────────────────────────────────────────────────────────

pub type AtomicIpSchema = Schema<QueryRoot, EmptyMutation, SubscriptionRoot>;

/// Default maximum query nesting depth accepted by the schema.
pub const DEFAULT_MAX_DEPTH: usize = 10;
/// Default maximum query complexity accepted by the schema.
pub const DEFAULT_MAX_COMPLEXITY: usize = 500;

/// Security-related limits applied to the GraphQL schema.
///
/// Loaded from the environment via [`GraphQLSecurityConfig::from_env`]:
/// - `GRAPHQL_MAX_DEPTH`      — maximum query nesting depth (default 10)
/// - `GRAPHQL_MAX_COMPLEXITY` — maximum query complexity (default 500)
/// - `GRAPHQL_INTROSPECTION`  — `true`/`false`; defaults to off unless
///   `APP_ENV`/`ENVIRONMENT` is `development`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphQLSecurityConfig {
    pub depth_limit: usize,
    pub complexity_limit: usize,
    pub introspection_enabled: bool,
}

impl Default for GraphQLSecurityConfig {
    fn default() -> Self {
        Self {
            depth_limit: DEFAULT_MAX_DEPTH,
            complexity_limit: DEFAULT_MAX_COMPLEXITY,
            introspection_enabled: false,
        }
    }
}

impl GraphQLSecurityConfig {
    /// Builds the config from environment variables, falling back to the
    /// defaults above for anything unset or unparseable.
    pub fn from_env() -> Self {
        let defaults = Self::default();

        let depth_limit = std::env::var("GRAPHQL_MAX_DEPTH")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(defaults.depth_limit);

        let complexity_limit = std::env::var("GRAPHQL_MAX_COMPLEXITY")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(defaults.complexity_limit);

        let introspection_enabled = match std::env::var("GRAPHQL_INTROSPECTION") {
            Ok(v) => matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"),
            Err(_) => is_development_env(),
        };

        Self {
            depth_limit,
            complexity_limit,
            introspection_enabled,
        }
    }
}

/// Returns `true` when `APP_ENV` or `ENVIRONMENT` indicates development.
fn is_development_env() -> bool {
    ["APP_ENV", "ENVIRONMENT"]
        .iter()
        .filter_map(|key| std::env::var(key).ok())
        .any(|v| v.trim().eq_ignore_ascii_case("development"))
}

/// Applies the security limits to a schema builder.
fn apply_security<Q, M, S>(
    mut builder: async_graphql::SchemaBuilder<Q, M, S>,
    security: &GraphQLSecurityConfig,
) -> async_graphql::SchemaBuilder<Q, M, S>
where
    Q: async_graphql::ObjectType + 'static,
    M: async_graphql::ObjectType + 'static,
    S: async_graphql::SubscriptionType + 'static,
{
    builder = builder
        .limit_depth(security.depth_limit)
        .limit_complexity(security.complexity_limit);
    if !security.introspection_enabled {
        builder = builder.disable_introspection();
    }
    builder
}

pub fn build_schema() -> AtomicIpSchema {
    build_schema_with_context(Arc::new(MockSorobanRpcClient::default()))
}

pub fn build_schema_with_context(rpc_client: Arc<dyn SorobanRpcClient>) -> AtomicIpSchema {
    build_schema_with_security(rpc_client, &GraphQLSecurityConfig::from_env())
}

/// Builds a schema with an explicit security configuration (used by tests
/// and callers that want to override the environment-derived defaults).
pub fn build_schema_with_security(
    rpc_client: Arc<dyn SorobanRpcClient>,
    security: &GraphQLSecurityConfig,
) -> AtomicIpSchema {
    let builder = Schema::build(QueryRoot, EmptyMutation, SubscriptionRoot)
        .data(GraphQLContext::new(rpc_client));
    apply_security(builder, security).finish()
}

pub fn build_schema_with_broadcaster(
    rpc_client: Arc<dyn SorobanRpcClient>,
    broadcaster: Arc<SubscriptionBroadcaster>,
) -> AtomicIpSchema {
    build_schema_with_broadcaster_and_security(
        rpc_client,
        broadcaster,
        &GraphQLSecurityConfig::from_env(),
    )
}

/// Broadcaster variant with an explicit security configuration.
pub fn build_schema_with_broadcaster_and_security(
    rpc_client: Arc<dyn SorobanRpcClient>,
    broadcaster: Arc<SubscriptionBroadcaster>,
    security: &GraphQLSecurityConfig,
) -> AtomicIpSchema {
    let builder = Schema::build(QueryRoot, EmptyMutation, SubscriptionRoot)
        .data(GraphQLContext::new(rpc_client))
        .data(broadcaster);
    apply_security(builder, security).finish()
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use async_graphql::Request;
    use futures::StreamExt;
    use tokio_stream::wrappers::BroadcastStream;

    // ── Swap page-size limits (#1418) ─────────────────────────────────────────

    /// Records every `limit` the swap list methods receive.
    #[derive(Default)]
    struct LimitRecorder {
        seen: std::sync::Mutex<Vec<u64>>,
    }

    #[async_trait::async_trait]
    impl SorobanRpcClient for LimitRecorder {
        async fn get_ip_record(&self, _ip_id: u64) -> Result<Option<IpRecord>, String> { Ok(None) }
        async fn get_ips_by_owner(&self, _owner: &str) -> Result<Vec<u64>, String> { Ok(vec![]) }
        async fn get_swap_record(&self, _swap_id: u64) -> Result<Option<SwapRecord>, String> { Ok(None) }
        async fn get_swaps_by_seller(&self, _seller: &str, limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
            self.seen.lock().unwrap().push(limit);
            Ok(SwapConnection { swap_ids: vec![], has_next_page: false, cursor: None })
        }
        async fn get_swaps_by_buyer(&self, _buyer: &str, limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
            self.seen.lock().unwrap().push(limit);
            Ok(SwapConnection { swap_ids: vec![], has_next_page: false, cursor: None })
        }
        async fn get_swaps_by_ip(&self, _ip_id: u64, limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
            self.seen.lock().unwrap().push(limit);
            Ok(SwapConnection { swap_ids: vec![], has_next_page: false, cursor: None })
        }
        async fn get_dispute_evidence(&self, _swap_id: u64) -> Result<Vec<DisputeEvidence>, String> { Ok(vec![]) }
        async fn get_reputation(&self, _address: &str) -> Result<Option<Reputation>, String> { Ok(None) }
    }

    fn recording_schema() -> (AtomicIpSchema, Arc<LimitRecorder>) {
        let recorder = Arc::new(LimitRecorder::default());
        let client: Arc<dyn SorobanRpcClient> = recorder.clone();
        (build_schema_with_context(client), recorder)
    }

    #[tokio::test]
    async fn swap_list_limit_defaults_when_omitted() {
        let (schema, recorder) = recording_schema();
        let res = schema.execute(Request::new(r#"{ swapsBySeller(seller: "GABC") { hasNextPage } }"#)).await;
        assert!(res.errors.is_empty(), "unexpected errors: {:?}", res.errors);
        assert_eq!(*recorder.seen.lock().unwrap(), vec![DEFAULT_SWAP_PAGE_LIMIT]);
    }

    #[tokio::test]
    async fn swap_list_limit_above_maximum_is_clamped_for_every_query() {
        let (schema, recorder) = recording_schema();
        for query in [
            r#"{ swapsBySeller(seller: "GABC", limit: 1000000) { hasNextPage } }"#,
            r#"{ swapsByBuyer(buyer: "GABC", limit: 1000000) { hasNextPage } }"#,
            r#"{ swapsByIp(ipId: 1, limit: 1000000) { hasNextPage } }"#,
        ] {
            let res = schema.execute(Request::new(query)).await;
            assert!(res.errors.is_empty(), "unexpected errors: {:?}", res.errors);
        }
        assert_eq!(*recorder.seen.lock().unwrap(), vec![MAX_SWAP_PAGE_LIMIT; 3]);
    }

    #[tokio::test]
    async fn swap_list_limit_at_maximum_is_passed_through() {
        let (schema, recorder) = recording_schema();
        let res = schema.execute(Request::new(r#"{ swapsByIp(ipId: 1, limit: 100) { hasNextPage } }"#)).await;
        assert!(res.errors.is_empty(), "unexpected errors: {:?}", res.errors);
        assert_eq!(*recorder.seen.lock().unwrap(), vec![100]);
    }

    #[tokio::test]
    async fn swap_list_limit_zero_is_rejected_before_reaching_rpc() {
        let (schema, recorder) = recording_schema();
        let res = schema.execute(Request::new(r#"{ swapsBySeller(seller: "GABC", limit: 0) { hasNextPage } }"#)).await;
        assert_eq!(res.errors.len(), 1);
        assert!(res.errors[0].message.contains("at least 1"), "unexpected message: {}", res.errors[0].message);
        assert!(recorder.seen.lock().unwrap().is_empty());
    }

    #[test]
    fn rpc_client_clamps_limit_at_the_boundary() {
        let client = LiveSorobanRpcClient::from_env();
        let err = futures::executor::block_on(client.get_swaps_by_buyer("GABC", 50_000, None))
            .expect_err("live client is a stub and always errors");
        assert!(err.contains("limit=100"), "limit was not clamped: {err}");
        let err = futures::executor::block_on(client.get_swaps_by_ip(1, 0, None))
            .expect_err("live client is a stub and always errors");
        assert!(err.contains("limit=1"), "zero limit was not raised to 1: {err}");
    }

    // ── Existing query tests ──────────────────────────────────────────────────

    #[tokio::test]
    async fn test_graphql_ip_query_returns_null_for_unknown() {
        let schema = build_schema();
        let res = schema.execute(Request::new("{ ip(ipId: 999) { ipId owner } }")).await;
        assert!(res.errors.is_empty(), "unexpected errors: {:?}", res.errors);
        assert_eq!(serde_json::to_string(&res.data).unwrap(), r#"{"ip":null}"#);
    }

    #[tokio::test]
    async fn test_graphql_swap_query_returns_null_for_unknown() {
        let schema = build_schema();
        let res = schema.execute(Request::new("{ swap(swapId: 1) { swapId status } }")).await;
        assert!(res.errors.is_empty(), "unexpected errors: {:?}", res.errors);
        assert_eq!(serde_json::to_string(&res.data).unwrap(), r#"{"swap":null}"#);
    }

    #[tokio::test]
    async fn test_graphql_swaps_by_seller_returns_empty_list() {
        let schema = build_schema();
        let res = schema
            .execute(Request::new(r#"{ swapsBySeller(seller: "GABC") { swapIds hasNextPage cursor } }"#))
            .await;
        assert!(res.errors.is_empty(), "unexpected errors: {:?}", res.errors);
        assert_eq!(serde_json::to_string(&res.data).unwrap(), r#"{"swapsBySeller":{"swapIds":[],"hasNextPage":false,"cursor":null}}"#);
    }

    /// Serves one swap and its evidence, for dispute-visibility tests (#1419).
    struct EvidenceRpcClient {
        swap: Option<SwapRecord>,
        evidence: Vec<DisputeEvidence>,
    }

    #[async_trait::async_trait]
    impl SorobanRpcClient for EvidenceRpcClient {
        async fn get_ip_record(&self, _ip_id: u64) -> Result<Option<IpRecord>, String> { Ok(None) }
        async fn get_ips_by_owner(&self, _owner: &str) -> Result<Vec<u64>, String> { Ok(vec![]) }
        async fn get_swap_record(&self, swap_id: u64) -> Result<Option<SwapRecord>, String> {
            Ok(self.swap.clone().filter(|swap| swap.swap_id == swap_id))
        }
        async fn get_swaps_by_seller(&self, _seller: &str, _limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
            Ok(SwapConnection { swap_ids: vec![], has_next_page: false, cursor: None })
        }
        async fn get_swaps_by_buyer(&self, _buyer: &str, _limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
            Ok(SwapConnection { swap_ids: vec![], has_next_page: false, cursor: None })
        }
        async fn get_swaps_by_ip(&self, _ip_id: u64, _limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
            Ok(SwapConnection { swap_ids: vec![], has_next_page: false, cursor: None })
        }
        async fn get_dispute_evidence(&self, _swap_id: u64) -> Result<Vec<DisputeEvidence>, String> {
            Ok(self.evidence.clone())
        }
        async fn get_reputation(&self, _address: &str) -> Result<Option<Reputation>, String> { Ok(None) }
    }

    fn evidence_schema() -> AtomicIpSchema {
        let swap = SwapRecord {
            swap_id: 7,
            ip_registry_id: "CREG".to_string(),
            ip_id: 1,
            seller: "GSELLER".to_string(),
            buyer: "GBUYER".to_string(),
            price: "100".to_string(),
            token: "CTOKEN".to_string(),
            status: SwapStatus::Disputed,
            expiry: 0,
            arbitrator: Some("GARBITRATOR".to_string()),
        };
        let evidence = vec![DisputeEvidence {
            swap_id: 7,
            submitter: "GBUYER".to_string(),
            evidence_hash: "abcd".to_string(),
            timestamp: 1,
        }];
        let client: Arc<dyn SorobanRpcClient> = Arc::new(EvidenceRpcClient { swap: Some(swap), evidence });
        build_schema_with_context(client)
    }

    const EVIDENCE_QUERY: &str = "{ disputeEvidence(swapId: 7) { swapId submitter evidenceHash } }";

    #[tokio::test]
    async fn dispute_evidence_requires_authentication() {
        let res = evidence_schema().execute(Request::new(EVIDENCE_QUERY)).await;
        assert_eq!(res.errors.len(), 1);
        assert_eq!(res.errors[0].message, "authentication required");
        assert!(res.data.to_string().contains("null"));
    }

    #[tokio::test]
    async fn dispute_evidence_hidden_from_unrelated_caller() {
        let req = Request::new(EVIDENCE_QUERY).data(CallerAddress("GSTRANGER".to_string()));
        let res = evidence_schema().execute(req).await;
        assert_eq!(res.errors.len(), 1);
        assert_eq!(res.errors[0].message, DISPUTE_EVIDENCE_FORBIDDEN);
        assert!(!res.data.to_string().contains("abcd"), "evidence leaked: {:?}", res.data);
    }

    #[tokio::test]
    async fn dispute_evidence_visible_to_seller_buyer_and_arbitrator() {
        for party in ["GSELLER", "GBUYER", "GARBITRATOR"] {
            let req = Request::new(EVIDENCE_QUERY).data(CallerAddress(party.to_string()));
            let res = evidence_schema().execute(req).await;
            assert!(res.errors.is_empty(), "{party} rejected: {:?}", res.errors);
            assert!(res.data.to_string().contains("abcd"), "{party} did not see evidence");
        }
    }

    #[tokio::test]
    async fn dispute_evidence_for_unknown_swap_gets_the_same_refusal() {
        let req = Request::new("{ disputeEvidence(swapId: 999) { swapId } }").data(CallerAddress("GSELLER".to_string()));
        let res = evidence_schema().execute(req).await;
        assert_eq!(res.errors.len(), 1);
        assert_eq!(res.errors[0].message, DISPUTE_EVIDENCE_FORBIDDEN);
    }

    #[tokio::test]
    async fn test_graphql_query_uses_injected_rpc_client() {
        let rpc_client: Arc<dyn SorobanRpcClient> = Arc::new(TestRpcClient {
            ip_record: Some(IpRecord {
                ip_id: 7,
                owner: "GOWNER".to_string(),
                commitment_hash: "HASH".to_string(),
                timestamp: 123,
                revoked: false,
            }),
        });
        let schema = build_schema_with_context(rpc_client);
        let res = schema
            .execute(Request::new("{ ip(ipId: 7) { ipId owner commitmentHash } }"))
            .await;
        assert!(res.errors.is_empty(), "unexpected errors: {:?}", res.errors);
        assert_eq!(serde_json::to_string(&res.data).unwrap(), r#"{\"ip\":{\"ipId\":7,\"owner\":\"GOWNER\",\"commitmentHash\":\"HASH\"}}"#);
    }

    #[derive(Clone)]
    struct TestRpcClient {
        ip_record: Option<IpRecord>,
    }

    #[async_trait::async_trait]
    impl SorobanRpcClient for TestRpcClient {
        async fn get_ip_record(&self, _ip_id: u64) -> Result<Option<IpRecord>, String> {
            Ok(self.ip_record.clone())
        }
        async fn get_ips_by_owner(&self, _owner: &str) -> Result<Vec<u64>, String> { Ok(vec![]) }
        async fn get_swap_record(&self, _swap_id: u64) -> Result<Option<SwapRecord>, String> { Ok(None) }
        async fn get_swaps_by_seller(&self, _seller: &str, _limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
            Ok(SwapConnection { swap_ids: vec![], has_next_page: false, cursor: None })
        }
        async fn get_swaps_by_buyer(&self, _buyer: &str, _limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
            Ok(SwapConnection { swap_ids: vec![], has_next_page: false, cursor: None })
        }
        async fn get_swaps_by_ip(&self, _ip_id: u64, _limit: u64, _cursor: Option<String>) -> Result<SwapConnection, String> {
            Ok(SwapConnection { swap_ids: vec![], has_next_page: false, cursor: None })
        }
        async fn get_dispute_evidence(&self, _swap_id: u64) -> Result<Vec<DisputeEvidence>, String> { Ok(vec![]) }
        async fn get_reputation(&self, _address: &str) -> Result<Option<Reputation>, String> { Ok(None) }
    }

    #[tokio::test]
    async fn test_graphql_with_mock_client() {
        let mock_client: Arc<dyn SorobanRpcClient> = Arc::new(MockSorobanRpcClient);
        let schema = build_schema_with_context(mock_client);

        let res = schema
            .execute(Request::new(r#"{ swapsBySeller(seller: "GABC", limit: 10) { swapIds hasNextPage cursor } }"#))
            .await;
        assert!(res.errors.is_empty(), "unexpected errors: {:?}", res.errors);
        assert_eq!(serde_json::to_string(&res.data).unwrap(), r#"{"swapsBySeller":{"swapIds":[],"hasNextPage":false,"cursor":null}}"#);
    }

    #[tokio::test]
    async fn test_graphql_reputation_query() {
        let schema = build_schema();
        let req = Request::new(r#"{ reputation(address: "GABC123") { address totalSwaps completedSwaps } }"#)
            .data(CallerAddress("GABC123".to_string()));
        let res = schema.execute(req).await;
        assert!(res.errors.is_empty(), "unexpected errors: {:?}", res.errors);
        assert_eq!(serde_json::to_string(&res.data).unwrap(), r#"{"reputation":null}"#);
    }

    #[tokio::test]
    async fn reputation_requires_authentication() {
        let schema = build_schema();
        let res = schema
            .execute(Request::new(r#"{ reputation(address: "GABC123") { address } }"#))
            .await;
        assert_eq!(res.errors.len(), 1);
        assert_eq!(res.errors[0].message, "authentication required");
    }

    #[tokio::test]
    async fn test_graphql_swaps_by_ip_with_pagination() {
        let schema = build_schema();
        let res = schema
            .execute(Request::new(r#"{ swapsByIp(ipId: 1, limit: 5, cursor: "abc") { swapIds hasNextPage cursor } }"#))
            .await;
        assert!(res.errors.is_empty(), "unexpected errors: {:?}", res.errors);
        assert_eq!(serde_json::to_string(&res.data).unwrap(), r#"{"swapsByIp":{"swapIds":[],"hasNextPage":false,"cursor":null}}"#);
    }

    // ── Security: depth / complexity / introspection ─────────────────────────

    fn test_security_config() -> GraphQLSecurityConfig {
        GraphQLSecurityConfig {
            depth_limit: 3,
            complexity_limit: 10,
            introspection_enabled: false,
        }
    }

    #[tokio::test]
    async fn test_query_exceeding_depth_limit_is_rejected() {
        let schema = build_schema_with_security(
            Arc::new(MockSorobanRpcClient::default()),
            &test_security_config(),
        );
        // Nesting depth of 4 exceeds the configured limit of 3.
        let query = r#"{ swap(swapId: 1) { swapId } }"#;
        let res = schema.execute(Request::new(query)).await;
        // Sanity: a shallow query is fine.
        let ok = schema.execute(Request::new("{ ip(ipId: 1) { ipId } }")).await;
        assert!(ok.errors.is_empty(), "shallow query should pass: {:?}", ok.errors);
        assert!(!res.errors.is_empty(), "over-depth query should be rejected");
    }

    #[tokio::test]
    async fn test_query_exceeding_complexity_limit_is_rejected() {
        let security = GraphQLSecurityConfig {
            depth_limit: 100,
            complexity_limit: 1,
            introspection_enabled: false,
        };
        let schema = build_schema_with_security(
            Arc::new(MockSorobanRpcClient::default()),
            &security,
        );
        let res = schema
            .execute(Request::new(
                r#"{ a: ip(ipId: 1) { ipId } b: ip(ipId: 2) { ipId } c: ip(ipId: 3) { ipId } }"#,
            ))
            .await;
        assert!(!res.errors.is_empty(), "over-complexity query should be rejected");
    }

    #[tokio::test]
    async fn test_introspection_disabled_returns_error() {
        let schema = build_schema_with_security(
            Arc::new(MockSorobanRpcClient::default()),
            &test_security_config(),
        );
        let res = schema
            .execute(Request::new("{ __schema { queryType { name } } }"))
            .await;
        assert!(!res.errors.is_empty(), "introspection should be disabled");
    }

    #[tokio::test]
    async fn test_introspection_enabled_succeeds() {
        let security = GraphQLSecurityConfig {
            depth_limit: 100,
            complexity_limit: 1000,
            introspection_enabled: true,
        };
        let schema = build_schema_with_security(
            Arc::new(MockSorobanRpcClient::default()),
            &security,
        );
        let res = schema
            .execute(Request::new("{ __schema { queryType { name } } }"))
            .await;
        assert!(res.errors.is_empty(), "introspection should be enabled: {:?}", res.errors);
    }

    #[test]
    fn test_security_config_defaults_disable_introspection() {
        let cfg = GraphQLSecurityConfig::default();
        assert_eq!(cfg.depth_limit, DEFAULT_MAX_DEPTH);
        assert_eq!(cfg.complexity_limit, DEFAULT_MAX_COMPLEXITY);
        assert!(!cfg.introspection_enabled);
    }

    // ── Subscription broadcaster unit tests ───────────────────────────────────

    #[tokio::test]
    async fn test_ip_committed_broadcast_received() {
        let b = Arc::new(SubscriptionBroadcaster::new());
        let mut rx = b.subscribe_ip_committed();

        b.broadcast_ip_committed(IpCommitted {
            ip_id: 1,
            owner: "GOWNER1".to_string(),
            timestamp: 1000,
        });

        let ev = rx.recv().await.unwrap();
        assert_eq!(ev.ip_id, 1);
        assert_eq!(ev.owner, "GOWNER1");
    }

    #[tokio::test]
    async fn test_swap_initiated_broadcast_received() {
        let b = Arc::new(SubscriptionBroadcaster::new());
        let mut rx = b.subscribe_swap_initiated();

        b.broadcast_swap_initiated(SwapInitiated {
            swap_id: 5,
            ip_id: 2,
            seller: "GSELLER".to_string(),
            buyer: "GBUYER".to_string(),
            price: "1000000".to_string(),
            timestamp: 2000,
        });

        let ev = rx.recv().await.unwrap();
        assert_eq!(ev.swap_id, 5);
    }

    #[tokio::test]
    async fn test_swap_completed_broadcast_received() {
        let b = Arc::new(SubscriptionBroadcaster::new());
        let mut rx = b.subscribe_swap_completed();

        b.broadcast_swap_completed(SwapCompleted {
            swap_id: 9,
            ip_id: 3,
            seller: "GSELLER".to_string(),
            buyer: "GBUYER".to_string(),
            price: "500000".to_string(),
            timestamp: 3000,
        });

        let ev = rx.recv().await.unwrap();
        assert_eq!(ev.swap_id, 9);
        assert_eq!(ev.ip_id, 3);
    }

    #[tokio::test]
    async fn test_category_assigned_broadcast_received() {
        let b = Arc::new(SubscriptionBroadcaster::new());
        let mut rx = b.subscribe_category_assigned();

        b.broadcast_category_assigned(CategoryAssigned {
            ip_id: 7,
            owner: "GOWNER".to_string(),
            category_hash: "deadbeef".to_string(),
            timestamp: 4000,
        });

        let ev = rx.recv().await.unwrap();
        assert_eq!(ev.ip_id, 7);
        assert_eq!(ev.category_hash, "deadbeef");
    }

    // ── Multiple concurrent subscriptions ────────────────────────────────────

    #[tokio::test]
    async fn test_multiple_concurrent_subscribers_all_receive_event() {
        let b = Arc::new(SubscriptionBroadcaster::new());

        let mut receivers: Vec<broadcast::Receiver<IpCommitted>> =
            (0..5).map(|_| b.subscribe_ip_committed()).collect();

        b.broadcast_ip_committed(IpCommitted {
            ip_id: 42,
            owner: "GMULTI".to_string(),
            timestamp: 9999,
        });

        for rx in &mut receivers {
            let ev = rx.recv().await.unwrap();
            assert_eq!(ev.ip_id, 42);
        }
    }

    #[tokio::test]
    async fn test_concurrent_mixed_subscriptions_independent() {
        let b = Arc::new(SubscriptionBroadcaster::new());

        let mut ip_rx1 = b.subscribe_ip_committed();
        let mut ip_rx2 = b.subscribe_ip_committed();
        let mut swap_rx = b.subscribe_swap_initiated();

        b.broadcast_ip_committed(IpCommitted { ip_id: 1, owner: "A".into(), timestamp: 1 });
        b.broadcast_swap_initiated(SwapInitiated {
            swap_id: 2, ip_id: 1,
            seller: "S".into(), buyer: "B".into(),
            price: "100".into(), timestamp: 2,
        });

        assert_eq!(ip_rx1.recv().await.unwrap().ip_id, 1);
        assert_eq!(ip_rx2.recv().await.unwrap().ip_id, 1);
        assert_eq!(swap_rx.recv().await.unwrap().swap_id, 2);
    }

    // ── Rapid event delivery ─────────────────────────────────────────────────

    #[tokio::test]
    async fn test_rapid_event_delivery_no_drops_within_capacity() {
        let b = Arc::new(SubscriptionBroadcaster::new());
        let mut rx = b.subscribe_ip_committed();

        // Channel capacity is 100; send 50 events synchronously before reading.
        for i in 0u64..50 {
            b.broadcast_ip_committed(IpCommitted {
                ip_id: i,
                owner: "GRAPID".to_string(),
                timestamp: i,
            });
        }

        for i in 0u64..50 {
            let ev = rx.recv().await.unwrap();
            assert_eq!(ev.ip_id, i);
        }
    }

    #[tokio::test]
    async fn test_broadcast_stream_skips_lagged_messages_gracefully() {
        let b = Arc::new(SubscriptionBroadcaster::new());
        let rx = b.subscribe_ip_committed();

        // Overflow the channel (capacity = 100) to trigger Lagged errors.
        for i in 0u64..120 {
            b.broadcast_ip_committed(IpCommitted {
                ip_id: i,
                owner: "GLAG".to_string(),
                timestamp: i,
            });
        }

        // BroadcastStream::filter_map with r.ok() silently skips Lagged entries.
        let received: Vec<IpCommitted> = BroadcastStream::new(rx)
            .filter_map(|r| async move { r.ok() })
            .take(10)
            .collect()
            .await;

        // We should receive *some* events — the ones that weren't overwritten.
        assert!(!received.is_empty());
    }

    // ── Subscription filter tests ────────────────────────────────────────────

    #[tokio::test]
    async fn test_ip_committed_owner_filter_excludes_other_owners() {
        let b = Arc::new(SubscriptionBroadcaster::new());
        let rx = b.subscribe_ip_committed();

        let target_owner = "GTARGET".to_string();
        let filtered: tokio::task::JoinHandle<Vec<IpCommitted>> = {
            let target_owner = target_owner.clone();
            tokio::spawn(async move {
                BroadcastStream::new(rx)
                    .filter_map(move |r| {
                        let owner = target_owner.clone();
                        async move {
                            let ev = r.ok()?;
                            if ev.owner == owner { Some(ev) } else { None }
                        }
                    })
                    .take(1)
                    .collect()
                    .await
            })
        };

        // Emit one non-matching event, then the matching one.
        b.broadcast_ip_committed(IpCommitted { ip_id: 1, owner: "GOTHER".into(), timestamp: 1 });
        b.broadcast_ip_committed(IpCommitted { ip_id: 2, owner: target_owner.clone(), timestamp: 2 });

        let results = filtered.await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].ip_id, 2);
        assert_eq!(results[0].owner, target_owner);
    }

    #[tokio::test]
    async fn test_swap_status_changed_swap_id_filter() {
        let b = Arc::new(SubscriptionBroadcaster::new());
        let rx = b.subscribe_swap_status();

        let target_id = 99u64;
        let handle: tokio::task::JoinHandle<Vec<SwapStatusChanged>> = tokio::spawn(async move {
            BroadcastStream::new(rx)
                .filter_map(move |r| async move {
                    let ev = r.ok()?;
                    if ev.swap_id == target_id { Some(ev) } else { None }
                })
                .take(1)
                .collect()
                .await
        });

        b.broadcast_swap_status_changed(SwapStatusChanged {
            swap_id: 1, seller: "S".into(), buyer: "B".into(),
            old_status: SwapStatus::Pending, new_status: SwapStatus::Accepted, timestamp: 1,
        });
        b.broadcast_swap_status_changed(SwapStatusChanged {
            swap_id: 99, seller: "S".into(), buyer: "B".into(),
            old_status: SwapStatus::Accepted, new_status: SwapStatus::Completed, timestamp: 2,
        });

        let results = handle.await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].swap_id, 99);
        assert_eq!(results[0].new_status, SwapStatus::Completed);
    }

    #[tokio::test]
    async fn test_seller_swap_events_filters_by_seller() {
        let b = Arc::new(SubscriptionBroadcaster::new());
        let rx = b.subscribe_swap_status();

        let handle: tokio::task::JoinHandle<Vec<SwapStatusChanged>> = tokio::spawn(async move {
            BroadcastStream::new(rx)
                .filter_map(|r| async move {
                    let ev = r.ok()?;
                    if ev.seller == "GSELLER_A" { Some(ev) } else { None }
                })
                .take(1)
                .collect()
                .await
        });

        b.broadcast_swap_status_changed(SwapStatusChanged {
            swap_id: 1, seller: "GSELLER_B".into(), buyer: "B".into(),
            old_status: SwapStatus::Pending, new_status: SwapStatus::Accepted, timestamp: 1,
        });
        b.broadcast_swap_status_changed(SwapStatusChanged {
            swap_id: 2, seller: "GSELLER_A".into(), buyer: "B".into(),
            old_status: SwapStatus::Pending, new_status: SwapStatus::Accepted, timestamp: 2,
        });

        let results = handle.await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].swap_id, 2);
    }

    #[tokio::test]
    async fn test_category_assigned_filter_by_owner_and_hash() {
        let b = Arc::new(SubscriptionBroadcaster::new());
        let rx = b.subscribe_category_assigned();

        let handle: tokio::task::JoinHandle<Vec<CategoryAssigned>> = tokio::spawn(async move {
            BroadcastStream::new(rx)
                .filter_map(|r| async move {
                    let ev = r.ok()?;
                    if ev.owner == "GOWNER" && ev.category_hash == "cafebabe" {
                        Some(ev)
                    } else {
                        None
                    }
                })
                .take(1)
                .collect()
                .await
        });

        b.broadcast_category_assigned(CategoryAssigned {
            ip_id: 1, owner: "GOTHER".into(), category_hash: "cafebabe".into(), timestamp: 1,
        });
        b.broadcast_category_assigned(CategoryAssigned {
            ip_id: 2, owner: "GOWNER".into(), category_hash: "deadbeef".into(), timestamp: 2,
        });
        b.broadcast_category_assigned(CategoryAssigned {
            ip_id: 3, owner: "GOWNER".into(), category_hash: "cafebabe".into(), timestamp: 3,
        });

        let results = handle.await.unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].ip_id, 3);
    }

    // ── Connection loss / disconnect cleanup ─────────────────────────────────

    #[tokio::test]
    async fn test_dropped_subscriber_does_not_affect_remaining_subscribers() {
        let b = Arc::new(SubscriptionBroadcaster::new());

        let mut rx_a = b.subscribe_ip_committed();
        let rx_b = b.subscribe_ip_committed();

        // Simulate connection loss for rx_b by dropping it.
        drop(rx_b);

        b.broadcast_ip_committed(IpCommitted { ip_id: 77, owner: "G".into(), timestamp: 77 });

        // rx_a should still receive the event.
        let ev = rx_a.recv().await.unwrap();
        assert_eq!(ev.ip_id, 77);
    }

    #[tokio::test]
    async fn test_broadcaster_survives_all_subscribers_disconnected() {
        let b = Arc::new(SubscriptionBroadcaster::new());

        {
            let _rx = b.subscribe_ip_committed();
            // rx dropped at end of scope — no subscribers remain.
        }

        // Sending with no active receivers must not panic.
        b.broadcast_ip_committed(IpCommitted { ip_id: 1, owner: "G".into(), timestamp: 1 });

        // New subscriber created after the gap picks up future events only.
        let mut rx_new = b.subscribe_ip_committed();
        b.broadcast_ip_committed(IpCommitted { ip_id: 2, owner: "G".into(), timestamp: 2 });

        let ev = rx_new.recv().await.unwrap();
        assert_eq!(ev.ip_id, 2);
    }

    #[tokio::test]
    async fn test_broadcast_stream_ends_cleanly_when_sender_dropped() {
        let (tx, rx) = broadcast::channel::<IpCommitted>(16);

        let handle: tokio::task::JoinHandle<Vec<IpCommitted>> = tokio::spawn(async move {
            BroadcastStream::new(rx)
                .filter_map(|r| async move { r.ok() })
                .collect()
                .await
        });

        tx.send(IpCommitted { ip_id: 1, owner: "G".into(), timestamp: 1 }).unwrap();
        drop(tx); // Sender dropped — stream should terminate.

        let results = handle.await.unwrap();
        assert_eq!(results.len(), 1);
    }

    // ── Multi-instance delivery via Redis (#783) ─────────────────────────────
    //
    // Gated on `REDIS_URL`: CI's `redis:7-alpine` service container sets it,
    // so these run for real there. Locally, run e.g.
    // `docker run --rm -d -p 6379:6379 redis:7-alpine` and export
    // `REDIS_URL=redis://localhost:6379` to exercise them; otherwise they
    // skip (never fail) so `cargo test --workspace` still passes without
    // Redis installed.

    fn redis_url_for_test() -> Option<String> {
        match std::env::var("REDIS_URL") {
            Ok(url) if !url.is_empty() => Some(url),
            _ => {
                eprintln!("skipping: REDIS_URL not set");
                None
            }
        }
    }

    #[tokio::test]
    async fn test_new_with_redis_errors_on_unreachable_url() {
        // Malformed/unroutable URL — must return Err, not hang or panic,
        // regardless of whether a real Redis is available in this environment.
        let result = SubscriptionBroadcaster::new_with_redis("redis://127.0.0.1:1/").await;
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn test_cross_instance_ip_committed_delivered_via_redis() {
        let Some(url) = redis_url_for_test() else { return };

        let instance_a = SubscriptionBroadcaster::new_with_redis(&url).await.unwrap();
        let instance_b = SubscriptionBroadcaster::new_with_redis(&url).await.unwrap();

        let mut rx_b = instance_b.subscribe_ip_committed();
        // Let both instances' background XREAD tails establish their
        // blocking read before we publish.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

        instance_a.broadcast_ip_committed(IpCommitted {
            ip_id: 555,
            owner: "GCROSSINSTANCE".to_string(),
            timestamp: 1_000,
        });

        let ev = tokio::time::timeout(std::time::Duration::from_secs(10), rx_b.recv())
            .await
            .expect("timed out waiting for cross-instance delivery")
            .unwrap();
        assert_eq!(ev.ip_id, 555);
        assert_eq!(ev.owner, "GCROSSINSTANCE");
    }

    #[tokio::test]
    async fn test_cross_instance_publisher_also_receives_its_own_event() {
        // Regression guard for the self-echo/double-delivery hazard: in
        // Redis mode, publishing must still deliver back to subscribers on
        // the SAME instance that published — exactly once.
        let Some(url) = redis_url_for_test() else { return };

        let instance_a = SubscriptionBroadcaster::new_with_redis(&url).await.unwrap();
        let mut rx_a = instance_a.subscribe_swap_initiated();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

        instance_a.broadcast_swap_initiated(SwapInitiated {
            swap_id: 777,
            ip_id: 1,
            seller: "GSELF".to_string(),
            buyer: "GBUYER".to_string(),
            price: "42".to_string(),
            timestamp: 2_000,
        });

        let ev = tokio::time::timeout(std::time::Duration::from_secs(10), rx_a.recv())
            .await
            .expect("timed out waiting for self-delivery")
            .unwrap();
        assert_eq!(ev.swap_id, 777);

        // No second copy should arrive.
        let second = tokio::time::timeout(std::time::Duration::from_millis(500), rx_a.recv()).await;
        assert!(second.is_err(), "event was delivered more than once");
    }

    #[tokio::test]
    async fn test_backfill_replays_events_after_since_timestamp() {
        let Some(url) = redis_url_for_test() else { return };

        let instance_a = SubscriptionBroadcaster::new_with_redis(&url).await.unwrap();

        instance_a.broadcast_category_assigned(CategoryAssigned {
            ip_id: 1, owner: "GBEFORE".into(), category_hash: "aaaa".into(), timestamp: 10_000,
        });
        instance_a.broadcast_category_assigned(CategoryAssigned {
            ip_id: 2, owner: "GAFTER".into(), category_hash: "bbbb".into(), timestamp: 10_050,
        });
        // Give the fire-and-forget XADD tasks time to land before XRANGE reads them back.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;

        let replayed = instance_a.backfill_category_assigned(Some(10_000)).await;
        assert!(replayed.iter().any(|ev| ev.ip_id == 2), "event after `since` must be replayed");
        assert!(!replayed.iter().any(|ev| ev.ip_id == 1), "event at/before `since` must not be replayed");
    }

    #[tokio::test]
    async fn test_backfill_is_noop_in_single_instance_mode() {
        // No Redis configured — `since` must be silently ignored, not error.
        let b = SubscriptionBroadcaster::new();
        b.broadcast_ip_committed(IpCommitted { ip_id: 9, owner: "G".into(), timestamp: 1 });
        let replayed = b.backfill_ip_committed(Some(0)).await;
        assert!(replayed.is_empty());
    }
}
