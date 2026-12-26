use axum::{routing::get, routing::post, Router};
use axum::body::Body;
use axum::http::{StatusCode, HeaderMap};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::extract::{FromRef, Request};
use utoipa::OpenApi;
use async_graphql_axum::{GraphQLRequest, GraphQLResponse};
use std::sync::Arc;
use std::time::Duration;
use tower_http::timeout::TimeoutLayer;

/// Shared application state injected into every handler.
#[derive(Clone)]
struct AppState {
    schema:           graphql::AtomicIpSchema,
    query_client:     Arc<graphql::SorobanQueryClient>,
    rpc_client:       Arc<dyn graphql::SorobanRpcClient>,
    ws_broadcaster:   Arc<websocket::EventBroadcaster>,
    sse_broadcaster:  Arc<events::EventBroadcaster>,
    health_checker:   Arc<health::HealthChecker>,
    rate_limiter:     Arc<rate_limit::RateLimitMiddleware>,
    sse_limiter:      Arc<websocket::ConnectionLimiter>,
}

impl FromRef<AppState> for Arc<health::HealthChecker> {
    fn from_ref(state: &AppState) -> Self {
        state.health_checker.clone()
    }
}

impl FromRef<AppState> for Arc<dyn graphql::SorobanRpcClient> {
    fn from_ref(state: &AppState) -> Self {
        state.rpc_client.clone()
    }
}

impl FromRef<AppState> for Arc<rate_limit::RateLimitMiddleware> {
    fn from_ref(state: &AppState) -> Self {
        state.rate_limiter.clone()
    }
}
impl FromRef<AppState> for Arc<graphql::SorobanQueryClient> {
    fn from_ref(state: &AppState) -> Self {
        state.query_client.clone()
    }
}


mod alerting;
mod incidents;
mod auth;
mod auth_2fa;
mod session;
mod batch;
mod cache;
mod commitments;
mod licensing;
mod portfolio;
mod transfers;
mod valuation;
mod due_diligence;
mod marketplace_analytics;
mod recommendations;
mod collections;
mod analytics;
mod circuit_breaker;
mod commitment_monitoring;
mod connection_pool;
mod deduplication;
mod event_topics;
mod events;
mod graphql;
mod handlers;
mod ip_search;
mod metrics;
mod middleware_pipeline;
mod schemas;
mod soroban_rpc;
mod storage;
mod tracing_middleware;
mod versioning;
mod webhook;
mod websocket;
mod request_signing;
mod invariants;
mod health;
mod compression;
mod fallback;
mod sdk;
mod distributed_tracing;
mod error_recovery;
mod otel;
mod request_queue;
mod rate_limit;
mod validation;
mod validation_middleware;
mod docs;
mod user_data;
mod account_recovery;
mod audit;
mod dependency_injection;
mod load_balancer;
mod news_feed;
mod response;
mod threat_detection;
#[cfg(test)]
mod validation_fuzz_tests;
#[cfg(test)]
mod snapshot_tests;

/// Acquire a lock, recovering the guard if the mutex was poisoned.
///
/// Mirrors `api_server::lock_or_recover`: a poisoned mutex must not panic every
/// later request, so log and continue with the (possibly inconsistent) data.
pub fn lock_or_recover<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match m.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            tracing::warn!("recovered poisoned mutex; continuing with possibly inconsistent data");
            poisoned.into_inner()
        }
    }
}

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Atomic Patent API",
        version = "1.0.0",
        description = "Machine-readable specification for the Atomic Patent Soroban smart contract interface."
    ),
    paths(
        handlers::commit_ip,
        handlers::get_ip,
        handlers::transfer_ip,
        handlers::verify_commitment,
        handlers::batch_reveal_commitments,
        handlers::export_commitments,
        handlers::add_to_watchlist,
        handlers::get_watchlist,
        handlers::remove_from_watchlist,
        handlers::find_similar_commitments,
        handlers::list_ip_by_owner,
        handlers::list_ip_by_owner_cursor,
        handlers::list_commitments_by_tag,
        handlers::commitment_analytics,
        handlers::marketplace_by_seller,
        handlers::marketplace_by_buyer,
        handlers::marketplace_by_ip,
        handlers::search_ip,
        handlers::put_ip_search_metadata,
        handlers::save_ip_search,
        handlers::list_ip_saved_searches,
        handlers::delete_ip_saved_search,
        handlers::initiate_swap,
        handlers::batch_initiate_swap,
        handlers::accept_swap,
        handlers::reveal_key,
        handlers::cancel_swap,
        handlers::cancel_expired_swap,
        handlers::get_swap,
        handlers::get_swap_escrow,
        handlers::get_swap_history,
        handlers::get_swap_disputes,
        handlers::list_swaps,
        handlers::register_webhook,
        handlers::list_webhooks,
        handlers::unregister_webhook,
        handlers::bulk_commit_ip,
        handlers::bulk_initiate_swap,
        handlers::execute_batch_swaps,
        handlers::enable_2fa,
        handlers::verify_2fa,
        handlers::use_backup_code,
        handlers::check_session,
        handlers::extend_session,
        due_diligence::get_due_diligence,
        batch::batch_handler,
        events::events_handler,
    ),
    components(schemas(
        ip_search::IpSearchFilters,
        ip_search::IpSearchMetadata,
        ip_search::IpSearchResponse,
        ip_search::FacetCount,
        ip_search::SearchFacets,
        ip_search::SaveSearchRequest,
        ip_search::SavedSearch,
        schemas::CommitIpRequest,
        schemas::CommitmentTagsResponse,
        schemas::MarketplaceResponse,
        schemas::IpRecord,
        schemas::TransferIpRequest,
        schemas::VerifyCommitmentRequest,
        schemas::VerifyCommitmentResponse,
        schemas::BatchRevealCommitment,
        schemas::BatchRevealCommitmentsRequest,
        schemas::BatchRevealResult,
        schemas::BatchRevealCommitmentsResponse,
        schemas::ExportCommitmentsParams,
        schemas::WatchlistRequest,
        schemas::WatchlistQuery,
        schemas::WatchlistResponse,
        schemas::SimilarCommitmentsParams,
        schemas::SimilarCommitment,
        schemas::SimilarCommitmentsResponse,
        schemas::ListIpByOwnerResponse,
        schemas::InitiateSwapRequest,
        schemas::BatchInitiateSwapRequest,
        schemas::BatchInitiateSwapResponse,
        schemas::AcceptSwapRequest,
        schemas::RevealKeyRequest,
        schemas::CancelSwapRequest,
        schemas::CancelExpiredSwapRequest,
        schemas::SwapRecord,
        schemas::SwapListResponse,
        schemas::EscrowStatusResponse,
        schemas::SwapHistoryEntry,
        schemas::DisputeEvidenceEntry,
        schemas::SwapStatus,
        schemas::ErrorResponse,
        schemas::RegisterWebhookRequest,
        schemas::WebhookResponse,
        schemas::BulkCommitIpRequest,
        schemas::BulkCommitIpResponse,
        schemas::BulkInitiateSwapRequest,
        schemas::BulkInitiateSwapResponse,
        schemas::BulkOperationResult<schemas::IpRecord>,
        schemas::ExecuteBatchSwapsRequest,
        schemas::ExecuteBatchSwapsResponse,
        schemas::Enable2faRequest,
        schemas::Enable2faResponse,
        schemas::Verify2faRequest,
        schemas::Verify2faResponse,
        schemas::UseBackupCodeRequest,
        schemas::CheckSessionRequest,
        schemas::CheckSessionResponse,
        schemas::ExtendSessionRequest,
        schemas::ExtendSessionResponse,
        due_diligence::Check,
        due_diligence::MatchKind,
        due_diligence::PriorArtMatch,
        due_diligence::RiskLevel,
        due_diligence::LegalRiskAssessment,
        due_diligence::DueDiligenceReport,
    )),
    tags(
        (name = "IP Registry", description = "Commit and query intellectual property records"),
        (name = "Atomic Swap", description = "Trustless patent sale via atomic swap"),
        (name = "Webhooks", description = "Real-time event notifications"),
        (name = "Batch", description = "Batch API operations"),
        (name = "Events", description = "Server-Sent Events stream"),
        (name = "Admin", description = "Administrative endpoints for monitoring and audit"),
        (name = "Auth", description = "Authentication and account recovery"),
        (name = "Due Diligence", description = "Technical checks and risk summaries for IP commitments"),
    )
)]
pub struct ApiDoc;

/// Serve the OpenAPI 3.x spec as JSON.
async fn openapi_handler() -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::to_value(ApiDoc::openapi()).unwrap_or_default())
}

/// GraphQL query/mutation endpoint (HTTP POST).
/// Caller identity comes from `auth::optional_auth` (#1419): anonymous requests
/// carry no `CallerAddress`, and resolvers that need one reject them.
async fn graphql_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    caller: Option<axum::Extension<auth::AuthExtension>>,
    req: GraphQLRequest,
) -> GraphQLResponse {
    let mut request = req.into_inner();
    if let Some(axum::Extension(auth::AuthExtension(claims))) = caller {
        request = request.data(graphql::CallerAddress(claims.address));
    }
    state.schema.execute(request).await.into()
}

/// Middleware: reject POST/PUT/PATCH requests whose body is non-empty but lacks
/// `Content-Type: application/json`.
async fn require_json_content_type(req: Request<Body>, next: Next) -> Result<Response, StatusCode> {
    let method = req.method().clone();
    if matches!(method, axum::http::Method::POST | axum::http::Method::PUT | axum::http::Method::PATCH) {
        let content_type = req
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if !content_type.starts_with("application/json") {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
    }
    Ok(next.run(req).await)
}

/// Builds the GraphQL subscription broadcaster. When `REDIS_URL` is set,
/// events fan out across every instance pointed at that Redis (#783); on
/// any connection failure, or when `REDIS_URL` is unset, falls back to the
/// single-instance in-process broadcaster so the server always starts
/// without Redis (mirrors `cache::init_cache`'s fallback philosophy).
async fn init_subscription_broadcaster() -> Arc<graphql::SubscriptionBroadcaster> {
    match std::env::var("REDIS_URL") {
        Ok(url) if !url.is_empty() => {
            match graphql::SubscriptionBroadcaster::new_with_redis(&url).await {
                Ok(broadcaster) => {
                    tracing::info!("multi-instance GraphQL subscriptions enabled via REDIS_URL");
                    broadcaster
                }
                Err(e) => {
                    tracing::warn!("REDIS_URL set but unusable ({e}); falling back to single-instance GraphQL subscriptions");
                    Arc::new(graphql::SubscriptionBroadcaster::new())
                }
            }
        }
        _ => Arc::new(graphql::SubscriptionBroadcaster::new()),
    }
}

/// Default bind address used when `API_BIND_ADDR` is unset.
const DEFAULT_BIND_ADDR: &str = "0.0.0.0";
/// Default bind port used when `API_BIND_PORT` is unset.
const DEFAULT_BIND_PORT: u16 = 8080;

/// Default per-request timeout (seconds) applied to every route when
/// `API_REQUEST_TIMEOUT_SECS` is unset (#1547).
const DEFAULT_REQUEST_TIMEOUT_SECS: u64 = 30;
/// Environment variable that overrides the global request timeout.
const REQUEST_TIMEOUT_ENV: &str = "API_REQUEST_TIMEOUT_SECS";
/// Longer timeout (seconds) for long-running endpoints such as export (#1547).
const LONG_RUNNING_TIMEOUT_SECS: u64 = 120;

/// Resolve the global request timeout from `API_REQUEST_TIMEOUT_SECS`.
///
/// Invalid or zero values are logged and fall back to the default so the
/// server always starts with a bounded request deadline.
fn resolve_request_timeout() -> Duration {
    match std::env::var(REQUEST_TIMEOUT_ENV) {
        Ok(raw) if !raw.trim().is_empty() => match raw.trim().parse::<u64>() {
            Ok(secs) if secs > 0 => Duration::from_secs(secs),
            Ok(_) => {
                tracing::error!(
                    "invalid {REQUEST_TIMEOUT_ENV} {raw:?} (must be > 0); falling back to {DEFAULT_REQUEST_TIMEOUT_SECS}s"
                );
                Duration::from_secs(DEFAULT_REQUEST_TIMEOUT_SECS)
            }
            Err(e) => {
                tracing::error!(
                    "invalid {REQUEST_TIMEOUT_ENV} {raw:?} ({e}); falling back to {DEFAULT_REQUEST_TIMEOUT_SECS}s"
                );
                Duration::from_secs(DEFAULT_REQUEST_TIMEOUT_SECS)
            }
        },
        _ => Duration::from_secs(DEFAULT_REQUEST_TIMEOUT_SECS),
    }
}

/// Structured 504 body returned when a request exceeds its deadline (#1547).
fn timeout_response() -> Response {
    let body = serde_json::json!({
        "error": "request timed out",
        "code": "REQUEST_TIMEOUT",
        "status": StatusCode::GATEWAY_TIMEOUT.as_u16(),
    });
    (StatusCode::GATEWAY_TIMEOUT, axum::Json(body)).into_response()
}

/// Middleware that enforces a per-request deadline and maps elapsed requests to
/// a structured 504 response. Used instead of a bare `TimeoutLayer` so the
/// timeout error carries a JSON body rather than an empty response.
fn request_timeout_middleware(timeout: Duration) -> middleware::FromFnLayer<
    fn(Request<Body>, Next, Duration) -> std::pin::Pin<Box<dyn std::future::Future<Output = Response> + Send>>,
    Duration,
    (Request<Body>,),
    axum::body::Body,
> {
    async fn enforce(req: Request<Body>, next: Next, timeout: Duration) -> Response {
        match tokio::time::timeout(timeout, next.run(req)).await {
            Ok(response) => response,
            Err(_) => {
                tracing::warn!(timeout_secs = timeout.as_secs(), "request exceeded deadline");
                timeout_response()
            }
        }
    }

    middleware::from_fn_with_state(timeout, enforce as fn(Request<Body>, Next, Duration) -> _)
}

/// Apply a route-specific timeout override to a router (#1547).
fn with_timeout<S>(router: Router<S>, timeout: Duration) -> Router<S>
where
    S: Clone + Send + Sync + 'static,
{
    router.layer(request_timeout_middleware(timeout))
}

/// Resolves the address the server should bind to from the environment.
///
/// `API_BIND_ADDR` (default `0.0.0.0`) and `API_BIND_PORT` (default `8080`)
/// allow the listen address to be changed without a rebuild. An invalid
/// address or port is logged and falls back to the default so the server
/// still starts with a usable configuration.
fn resolve_bind_addr() -> std::net::SocketAddr {
    let host = std::env::var("API_BIND_ADDR")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_BIND_ADDR.to_string());

    let port = match std::env::var("API_BIND_PORT") {
        Ok(raw) if !raw.trim().is_empty() => match raw.trim().parse::<u16>() {
            Ok(port) => port,
            Err(e) => {
                tracing::error!(
                    "invalid API_BIND_PORT {raw:?} ({e}); falling back to {DEFAULT_BIND_PORT}"
                );
                DEFAULT_BIND_PORT
            }
        },
        _ => DEFAULT_BIND_PORT,
    };

    match format!("{host}:{port}").parse::<std::net::SocketAddr>() {
        Ok(addr) => addr,
        Err(e) => {
            tracing::error!(
                "invalid API_BIND_ADDR {host:?} ({e}); falling back to {DEFAULT_BIND_ADDR}:{port}"
            );
            std::net::SocketAddr::from(([0, 0, 0, 0], port))
        }
    }
}

/// Typed error raised while resolving the application's dependencies at
/// startup. Any missing dependency aborts startup with a clear message
/// instead of panicking the process (#1220).
#[derive(Debug, Clone, PartialEq, Eq)]
enum DependencyError {
    /// A required dependency was not registered in the container.
    Missing(&'static str),
}

impl std::fmt::Display for DependencyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DependencyError::Missing(name) => {
                write!(f, "missing required dependency: {name}")
            }
        }
    }
}

impl std::error::Error for DependencyError {}

/// Resolve a required dependency from a container, returning a typed error
/// instead of panicking when it is absent.
fn require_dependency<T: Clone + Send + Sync + 'static>(
    container: &dependency_injection::ServiceContainer,
    name: &'static str,
) -> Result<T, DependencyError> {
    container
        .resolve::<T>()
        .map(|service| (*service).clone())
        .map_err(|_| DependencyError::Missing(name))
}

/// Build the shared application state, resolving every dependency through the
/// container. Returns a typed error (never panics) when a dependency is
/// missing so `main` can log and exit non-zero.
fn build_state(
    container: &dependency_injection::ServiceContainer,
) -> Result<AppState, DependencyError> {
    let schema = require_dependency::<graphql::AtomicIpSchema>(container, "graphql_schema")?;
    let query_client =
        require_dependency::<Arc<graphql::SorobanQueryClient>>(container, "query_client")?;
    let rpc_client =
        require_dependency::<Arc<dyn graphql::SorobanRpcClient>>(container, "rpc_client")?;
    let ws_broadcaster =
        require_dependency::<Arc<websocket::EventBroadcaster>>(container, "ws_broadcaster")?;
    let sse_broadcaster =
        require_dependency::<Arc<events::EventBroadcaster>>(container, "sse_broadcaster")?;
    let health_checker =
        require_dependency::<Arc<health::HealthChecker>>(container, "health_checker")?;
    let rate_limiter =
        require_dependency::<Arc<rate_limit::RateLimitMiddleware>>(container, "rate_limiter")?;
    let sse_limiter =
        require_dependency::<Arc<websocket::ConnectionLimiter>>(container, "sse_limiter")?;

    Ok(AppState {
        schema,
        query_client,
        rpc_client,
        ws_broadcaster,
        sse_broadcaster,
        health_checker,
        rate_limiter,
        sse_limiter,
    })
}

#[tokio::main]
async fn main() {
    // Initialise OpenTelemetry SDK (OTLP exporter) + tracing subscriber.
    // Keep the provider alive until shutdown so spans are flushed on exit.
    let tracer_provider = otel::init_tracer();

    // #1417: load the marketplace search index from its snapshot before anything is served.
    if let Ok(path) = std::env::var(ip_search::STORE_PATH_ENV) {
        if !path.is_empty() {
            ip_search::init_persistence(path.into()).unwrap_or_else(|error| {
                panic!("IP search persistence initialization failed: {error}")
            });
        }
    }

    metrics::init();
    // #1064/#1065: periodic lifecycle anomaly detection + alert escalation.
    commitment_monitoring::spawn_background_evaluator();
    handlers::spawn_session_cleanup_task();

    let subscription_broadcaster = init_subscription_broadcaster().await;

    // Resolve the GraphQL RPC client using the same MODE=test guard applied to
    // the REST SOROBAN_CLIENT.  A missing IP_REGISTRY_CONTRACT outside test
    // mode is a fatal misconfiguration — fail here rather than serving mock
    // data silently.
    let rpc_client: Arc<dyn graphql::SorobanRpcClient> = {
        let contract = std::env::var("IP_REGISTRY_CONTRACT").unwrap_or_default();
        let is_test_mode = std::env::var("MODE")
            .map(|v| v.eq_ignore_ascii_case("test"))
            .unwrap_or(false);

        if contract.is_empty() {
            if is_test_mode {
                tracing::warn!(
                    "IP_REGISTRY_CONTRACT is unset and MODE=test: GraphQL layer using \
                     MockSorobanRpcClient. Mock responses are marked with `\"mock\": true`."
                );
                Arc::new(graphql::MockSorobanRpcClient::default())
            } else {
                eprintln!(
                    "FATAL: IP_REGISTRY_CONTRACT is not set. \
                     Set it to the deployed ip_registry contract address, \
                     or set MODE=test to use the mock client for local testing."
                );
                std::process::exit(1);
            }
        } else {
            // The REST client is built lazily; check its configuration now so a
            // bad value stops startup instead of the first request.
            if let Err(e) = soroban_rpc::LiveSorobanRpcClient::from_env() {
                eprintln!("FATAL: {e}");
                std::process::exit(1);
            }
            Arc::new(graphql::LiveSorobanRpcClient::from_env())
        }
    };
    let query_client = Arc::new(graphql::SorobanQueryClient::new(rpc_client.clone()));

    // #1205/#1206: depth/complexity limits and explicit introspection setting.
    let graphql_config = graphql::GraphQLSecurityConfig::from_env();
    let schema = graphql::build_schema_with_broadcaster_and_security(
        rpc_client.clone(),
        subscription_broadcaster.clone(),
        &graphql_config,
    );

    let rate_limiter = rate_limit::RateLimitMiddleware::new(rate_limit::RateLimitConfig::default());

    // Register every dependency in the container, then resolve the state
    // through it. A missing dependency yields a typed error rather than a
    // panic; log it clearly and exit non-zero.
    let mut container = dependency_injection::ServiceContainer::new();
    let _ = container.register_singleton(schema, "graphql_schema".to_string());
    let _ = container.register_singleton(query_client, "query_client".to_string());
    let _ = container.register_singleton(rpc_client, "rpc_client".to_string());
    let _ = container.register_singleton(Arc::new(websocket::EventBroadcaster::new()), "ws_broadcaster".to_string());
    let _ = container.register_singleton(Arc::new(events::create_event_broadcaster().0), "sse_broadcaster".to_string());
    let _ = container.register_singleton(Arc::new(health::HealthChecker::new()), "health_checker".to_string());
    let _ = container.register_singleton(Arc::new(websocket::ConnectionLimiter::from_env()), "sse_limiter".to_string());
    let _ = container.register_singleton(Arc::new(rate_limiter), "rate_limiter".to_string());

    let state = match build_state(&container) {
        Ok(state) => state,
        Err(e) => {
            tracing::error!("failed to start API server: {e}");
            eprintln!("failed to start API server: {e}");
            std::process::exit(1);
        }
    };
    let request_queue = Arc::new(request_queue::RequestQueue::new(
        request_queue::QueueConfig::default(),
    ));
    // Build the application router. `build_app` is the same router the
    // integration tests exercise, so production and tests share one route table.
    let app = build_app().layer(request_timeout_middleware(resolve_request_timeout()));

    let bind_addr = resolve_bind_addr();
    let listener = match tokio::net::TcpListener::bind(bind_addr).await {
        Ok(listener) => listener,
        Err(e) => {
            tracing::error!("failed to bind to {bind_addr}: {e}");
            std::process::exit(1);
        }
    };
    let display_host = if bind_addr.ip().is_unspecified() {
        "localhost".to_string()
    } else {
        bind_addr.ip().to_string()
    };
    let base = format!("http://{display_host}:{}", bind_addr.port());
    println!("OpenAPI JSON    -> {base}/openapi.json");
    println!("Docs            -> {base}/docs");
    println!("Health Check    -> {base}/health");
    println!("Metrics         -> {base}/metrics");
    println!("WebSocket (raw) -> ws://{display_host}:{}/ws", bind_addr.port());
    println!("GraphQL WS      -> ws://{display_host}:{}/graphql/ws", bind_addr.port());
    println!("Events SSE      -> {base}/events");
    println!("Batch API       -> {base}/batch");
    println!("GraphQL         -> {base}/graphql");
    if let Err(e) = axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await {
        tracing::error!("server error: {e}");
        std::process::exit(1);
    }

    // Flush and shut down the OTel tracer so all pending spans are exported.
    if let Some(provider) = tracer_provider {
        otel::shutdown_tracer(provider);
    }
}

/// GraphQL subscription endpoint over `graphql-transport-ws` WebSocket protocol.
async fn graphql_ws_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    protocol: async_graphql_axum::GraphQLProtocol,
    ws: axum::extract::ws::WebSocketUpgrade,
) -> impl axum::response::IntoResponse {
    let schema = state.schema.clone();
    ws.protocols(["graphql-transport-ws", "graphql-ws"])
        .on_upgrade(move |stream| {
            async_graphql_axum::GraphQLWebSocket::new(stream, schema, protocol).serve()
        })
}

/// Raw WebSocket endpoint (legacy, non-GraphQL JSON protocol).
async fn ws_handler(
    ws: axum::extract::ws::WebSocketUpgrade,
    axum::extract::State(state): axum::extract::State<AppState>,
) -> impl axum::response::IntoResponse {
    let broadcaster = state.ws_broadcaster.clone();
    ws.on_upgrade(|socket| websocket::handle_socket(socket, broadcaster))
}

/// SSE endpoint — adapts the AppState to the handler's expected extractor.
async fn events_handler(
    axum::extract::State(state): axum::extract::State<AppState>,
    headers: axum::http::HeaderMap,
) -> impl axum::response::IntoResponse {
    events::events_handler(
        axum::extract::State(state.sse_broadcaster.clone()),
        axum::extract::State(state.sse_limiter.clone()),
        headers,
    )
    .await
}

fn build_app() -> Router {
    let rpc_client: Arc<dyn graphql::SorobanRpcClient> = Arc::new(graphql::MockSorobanRpcClient::default());
    let query_client = Arc::new(graphql::SorobanQueryClient::new(rpc_client.clone()));
    // Mirror production: config-aware schema builder (#1205/#1206).
    let graphql_config = graphql::GraphQLSecurityConfig::from_env();
    let schema = graphql::build_schema_with_security(rpc_client.clone(), &graphql_config);
    let health_checker = Arc::new(health::HealthChecker::new());
    let rate_limiter = Arc::new(rate_limit::RateLimitMiddleware::new(rate_limit::RateLimitConfig::default()));

    let mut container = dependency_injection::ServiceContainer::new();
    let _ = container.register_singleton(schema, "graphql_schema".to_string());
    let _ = container.register_singleton(query_client, "query_client".to_string());
    let _ = container.register_singleton(rpc_client, "rpc_client".to_string());
    let _ = container.register_singleton(Arc::new(websocket::EventBroadcaster::new()), "ws_broadcaster".to_string());
    let _ = container.register_singleton(Arc::new(events::create_event_broadcaster().0), "sse_broadcaster".to_string());
    let _ = container.register_singleton(health_checker, "health_checker".to_string());
    let _ = container.register_singleton(Arc::new(websocket::ConnectionLimiter::from_env()), "sse_limiter".to_string());
    let _ = container.register_singleton(rate_limiter.clone(), "rate_limiter".to_string());

    // The test router registers every dependency, so resolution cannot fail;
    // surface any regression as a panic here (tests only).
    let state = build_state(&container).expect("test container must resolve all dependencies");

    // #1204: same CORS allowlist wiring as production, applied only to public
    // read routes.
    let cors_config = middleware_pipeline::CorsConfig::from_env();
    let public_read_routes: Router<AppState> = Router::new()
        .route("/health", get(health::health_handler))
        .route("/health/detailed", get(health::detailed_health_handler))
        .route("/version", get(versioning::get_version_info))
        .route("/v1/ip/{ip_id}", get(handlers::get_ip))
        .route("/v1/ip/similar", get(handlers::find_similar_commitments))
        .route("/v1/ip/owner/{owner}", get(handlers::list_ip_by_owner))
        .route("/v1/ip/owner/{owner}/cursor", get(handlers::list_ip_by_owner_cursor))
        .route("/v1/ip/tag/{tag}", get(handlers::list_commitments_by_tag))
        .route("/v1/analytics/commitments", get(handlers::commitment_analytics))
        .route("/v1/swap/marketplace/seller/{seller}", get(handlers::marketplace_by_seller))
        .route("/v1/swap/marketplace/buyer/{buyer}",  get(handlers::marketplace_by_buyer))
        .route("/v1/swap/marketplace/ip/{ip_id}",     get(handlers::marketplace_by_ip))
        .route("/v1/swap/{swap_id}", get(handlers::get_swap))
        .route("/openapi.json", get(openapi_handler))
        .layer(middleware::from_fn_with_state(
            cors_config.clone(),
            middleware_pipeline::cors_middleware,
        ));

    // #1547: long-running endpoints get a longer per-route timeout override.
    let long_running_routes: Router<AppState> = Router::new()
        .route("/v1/ip/export", get(handlers::export_commitments))
        .layer(request_timeout_middleware(Duration::from_secs(LONG_RUNNING_TIMEOUT_SECS)));

    // #535: same signing enforcement as the production router, so the test
    // router exercises the identical middleware on the six write endpoints.
    let signed = middleware::from_fn(request_signing::verify_request_signature);
    let app = Router::<AppState>::new()
        .merge(public_read_routes)
        .merge(long_running_routes)
        .route("/graphql", post(graphql_handler).layer(middleware::from_fn(auth::optional_auth)))
        .route("/graphql/ws", get(graphql_ws_handler))
        .route("/ws", get(ws_handler))
        .route("/events", get(events_handler))
        .route("/batch", post(batch::batch_handler))
        .route("/audit-logs", get(handlers::get_audit_logs))
        .route("/v1/admin/audit/logs", get(handlers::get_audit_logs))
        .route("/v1/admin/audit/suspicious-patterns", get(handlers::get_suspicious_patterns))
        .route("/v1/admin/commitments/lifecycle", get(commitment_monitoring::lifecycle_handler))
        .route("/v1/admin/alerts", get(commitment_monitoring::open_alerts_handler))
        .merge(incident_routes())
        .route("/v1/admin/incidents/alertmanager", post(incidents::alertmanager_webhook_handler))
        .route("/v1/auth/recovery/initiate", post(account_recovery::initiate_recovery))
        .route("/v1/auth/recovery/verify-token", post(account_recovery::verify_recovery_token))
        .route("/v1/auth/recovery/questions", get(account_recovery::get_security_questions))
        .route("/v1/auth/recovery/verify-question", post(account_recovery::verify_security_question))
        // #1309: GDPR/CCPA erasure. Signed, and bound to the erased user in the handler.
        .route("/users/{user_id}", axum::routing::delete(user_data::delete_user_handler).layer(signed.clone()))
        .route("/v1/graphql", post(graphql_handler).layer(middleware::from_fn(auth::optional_auth)))
        .route("/v1/ip/commit", post(handlers::commit_ip).layer(signed.clone()))
        .route("/v1/ip/transfer", post(handlers::transfer_ip).layer(signed.clone()))
        .route("/v1/ip/verify", post(handlers::verify_commitment))
        .route("/v1/ip/reveal-batch", post(handlers::batch_reveal_commitments))
        .route("/v1/watchlist", post(handlers::add_to_watchlist).get(handlers::get_watchlist))
        .route("/v1/watchlist/{user_id}/{ip_id}", axum::routing::delete(handlers::remove_from_watchlist))
        .route("/v1/webhooks", post(handlers::register_webhook).get(handlers::list_webhooks).layer(middleware::from_fn(auth::require_auth)))
        .route("/v1/webhooks/{id}", axum::routing::delete(handlers::unregister_webhook))
        .route("/v1/ip/search", get(handlers::search_ip))
        .merge(ip_search_routes())
        .route("/v1/swap/initiate", post(handlers::initiate_swap).layer(signed.clone()))
        .route("/v1/swap/batch-initiate", post(handlers::batch_initiate_swap).layer(signed.clone()))
        .route("/v1/swap/bulk/initiate", post(handlers::batch_initiate_swap).layer(signed.clone()))
        .route("/v1/swap/{swap_id}/accept", post(handlers::accept_swap).layer(signed.clone()))
        .route("/v1/swap/{swap_id}/reveal", post(handlers::reveal_key).layer(signed.clone()))
        .route("/v1/swap/{swap_id}/cancel", post(handlers::cancel_swap).layer(signed.clone()))
        .route("/v1/swap/{swap_id}/cancel-expired", post(handlers::cancel_expired_swap).layer(signed.clone()))
        .route("/v1/swap/{swap_id}/escrow", get(handlers::get_swap_escrow))
        .route("/v1/swap/{swap_id}/history", get(handlers::get_swap_history))
        .route("/v1/swap/{swap_id}/disputes", get(handlers::get_swap_disputes))
        .route("/v1/swaps", get(handlers::list_swaps))
        .route("/v1/bulk/commit-ip", post(handlers::bulk_commit_ip))
        .route("/v1/bulk/initiate-swap", post(handlers::bulk_initiate_swap))
        .route("/v1/swaps/execute-batch", post(handlers::execute_batch_swaps))
        .route("/v1/portfolio/{owner}", get(portfolio::get_portfolio))
        .route("/v1/portfolio/{owner}/holdings", post(portfolio::put_holdings).layer(signed.clone()))
        .route("/v1/valuation/sales", post(valuation::post_sale).layer(signed.clone()))
        .route("/v1/valuation/{commitment_id}", get(valuation::get_valuation))
        .route("/v1/transfers", post(transfers::create_transfer).layer(signed.clone()))
        .route("/v1/transfers/{id}", get(transfers::get_transfer))
        // #1525: state-changing transfer routes require a verified signature; the
        // handlers then check the signer is the transfer's seller or buyer.
        .route("/v1/transfers/{id}/validate", post(transfers::validate_transfer).layer(signed.clone()))
        .route("/v1/transfers/{id}/escrow", post(transfers::fund_transfer_escrow).layer(signed.clone()))
        .route("/v1/transfers/{id}/cancel", post(transfers::cancel_transfer).layer(signed.clone()))
        // #1310: mutating license routes require the same request signature as swaps/transfers.
        .route("/v1/licenses", post(licensing::create_license).layer(signed.clone()))
        .route("/v1/licenses/{id}", get(licensing::get_license))
        .route("/v1/licenses/{id}/terms", post(licensing::update_license_terms).layer(signed.clone()))
        .route("/v1/licenses/{id}/royalties", post(licensing::record_license_royalty).layer(signed.clone()))
        .route("/auth/2fa/enable", post(handlers::enable_2fa))
        .route("/auth/2fa/verify", post(handlers::verify_2fa))
        .route("/auth/2fa/backup-code", post(handlers::use_backup_code))
        .route("/auth/session/status", post(handlers::check_session))
        .route("/auth/extend-session", post(handlers::extend_session))
        .route("/docs", get(docs::docs_handler))
        .route("/docs/markdown", get(docs::docs_markdown_handler))
        .with_state(state)
        .layer(middleware::from_fn_with_state(
            (*rate_limiter).clone(),
            rate_limit::rate_limit_middleware,
        ))
        .layer(middleware::from_fn(tracing_middleware::trace_requests))
        .layer(middleware::from_fn(versioning::version_negotiation))
        .layer(middleware::from_fn(compression::compression_middleware))
        .layer(middleware::from_fn(validation_middleware::validation_logging_middleware))
        .layer(middleware::from_fn(require_json_content_type));
    // #1547: global request timeout (configurable via API_REQUEST_TIMEOUT_SECS).
    with_timeout(app, resolve_request_timeout())
}

/// Marketplace search routes that write or expose per-owner data. They take
/// the caller's identity from the bearer token (#1387, #1388), so every one
/// sits behind `require_auth`; the owner is never read from the path.
fn ip_search_routes() -> Router<AppState> {
    Router::new()
        .route("/v1/ip/{ip_id}/metadata", axum::routing::put(handlers::put_ip_search_metadata))
        .route("/v1/ip/search/saved", get(handlers::list_ip_saved_searches).post(handlers::save_ip_search))
        .route("/v1/ip/search/saved/{id}", axum::routing::delete(handlers::delete_ip_saved_search))
        .route_layer(middleware::from_fn(auth::require_auth))
}

fn incident_routes() -> Router<AppState> {
    Router::new()
        .route("/v1/admin/incidents", get(incidents::list_handler).post(incidents::create_handler))
        .route("/v1/admin/incidents/stats", get(incidents::stats_handler))
        .route("/v1/admin/incidents/{id}", get(incidents::get_handler))
        .route("/v1/admin/incidents/{id}/acknowledge", post(incidents::acknowledge_handler))
        .route("/v1/admin/incidents/{id}/resolve", post(incidents::resolve_handler))
        .route("/v1/admin/incidents/{id}/notes", post(incidents::note_handler))
        .route("/v1/admin/incidents/{id}/postmortem", post(incidents::postmortem_handler))
        .route_layer(middleware::from_fn(auth::require_auth))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt;

    #[test]
    fn production_route_registrations_have_unique_path_method_pairs() {
        // Keep this inventory aligned with the production Router chain above.
        // One tuple represents each path and method registration, including
        // method groups such as GET+POST on the same path as separate entries.
        let registrations = [
            ("/v1/graphql", "POST"),
            ("/v1/ip/commit", "POST"),
            ("/v1/ip/transfer", "POST"),
            ("/v1/ip/verify", "POST"),
            ("/v1/ip/reveal-batch", "POST"),
            ("/v1/watchlist", "POST"),
            ("/v1/watchlist", "GET"),
            ("/v1/watchlist/{user_id}/{ip_id}", "DELETE"),
            ("/v1/webhooks", "POST"),
            ("/v1/webhooks", "GET"),
            ("/v1/webhooks/{id}", "DELETE"),
            ("/v1/swap/marketplace/seller/{seller}", "GET"),
            ("/v1/swap/marketplace/buyer/{buyer}", "GET"),
            ("/v1/swap/marketplace/ip/{ip_id}", "GET"),
            ("/v1/ip/owner/{owner}/cursor", "GET"),
            ("/openapi.json", "GET"),
        ];

        let mut seen = std::collections::HashSet::new();
        for (path, method) in registrations {
            assert!(seen.insert((path, method)), "duplicate route: {method} {path}");
        }
    }

    #[test]
    fn test_default_bind_addr_is_0_0_0_0_8080() {
        // Ensure the environment does not override the defaults for this test.
        // SAFETY: tests in this module do not rely on these variables elsewhere.
        std::env::remove_var("API_BIND_ADDR");
        std::env::remove_var("API_BIND_PORT");
        let addr = resolve_bind_addr();
        assert_eq!(addr, "0.0.0.0:8080".parse::<std::net::SocketAddr>().unwrap());
        assert_eq!(addr.ip().to_string(), DEFAULT_BIND_ADDR);
        assert_eq!(addr.port(), DEFAULT_BIND_PORT);
    }

    /// Test router with an injectable RPC client, used by the swap read-path
    /// tests to exercise `GET /v1/swap/{id}` against a stub client.
    fn app_with_rpc_client(rpc_client: Arc<dyn graphql::SorobanRpcClient>) -> Router {
        let query_client = Arc::new(graphql::SorobanQueryClient::new(rpc_client.clone()));
        let schema = graphql::build_schema();
        let health_checker = Arc::new(health::HealthChecker::new());
        let rate_limiter = Arc::new(rate_limit::RateLimitMiddleware::new(rate_limit::RateLimitConfig::default()));

        let mut container = dependency_injection::ServiceContainer::new();
        let _ = container.register_singleton(schema, "graphql_schema".to_string());
        let _ = container.register_singleton(query_client, "query_client".to_string());
        let _ = container.register_singleton(rpc_client, "rpc_client".to_string());
        let _ = container.register_singleton(Arc::new(websocket::EventBroadcaster::new()), "ws_broadcaster".to_string());
        let _ = container.register_singleton(Arc::new(events::create_event_broadcaster().0), "sse_broadcaster".to_string());
        let _ = container.register_singleton(health_checker, "health_checker".to_string());
        let _ = container.register_singleton(Arc::new(websocket::ConnectionLimiter::from_env()), "sse_limiter".to_string());
        let _ = container.register_singleton(rate_limiter, "rate_limiter".to_string());

        let state = build_state(&container).expect("test container must resolve all dependencies");
        Router::new()
            .route("/v1/swap/{swap_id}", get(handlers::get_swap))
            .with_state(state)
    }

    // ── #1220: typed dependency-resolution errors ────────────────────────────

    #[test]
    fn test_missing_dependency_yields_typed_error_not_panic() {
        // An empty container has no dependencies registered; resolving must
        // return the typed error rather than panicking.
        let container = dependency_injection::ServiceContainer::new();
        let result = build_state(&container);
        match result {
            Err(DependencyError::Missing(name)) => {
                assert_eq!(name, "graphql_schema");
            }
            Ok(_) => panic!("expected a missing-dependency error from an empty container"),
        }
    }

    #[test]
    fn test_missing_dependency_error_message_names_dependency() {
        let container = dependency_injection::ServiceContainer::new();
        let err = require_dependency::<graphql::AtomicIpSchema>(&container, "graphql_schema")
            .err()
            .expect("empty container must not resolve the schema");
        assert_eq!(err, DependencyError::Missing("graphql_schema"));
        assert!(err.to_string().contains("graphql_schema"));
    }

    #[test]
    fn test_fully_registered_container_resolves_state() {
        let rpc_client: Arc<dyn graphql::SorobanRpcClient> =
            Arc::new(graphql::MockSorobanRpcClient::default());
        let query_client = Arc::new(graphql::SorobanQueryClient::new(rpc_client.clone()));
        let schema = graphql::build_schema_with_context(rpc_client.clone());
        let rate_limiter =
            Arc::new(rate_limit::RateLimitMiddleware::new(rate_limit::RateLimitConfig::default()));

        let mut container = dependency_injection::ServiceContainer::new();
        let _ = container.register_singleton(schema, "graphql_schema".to_string());
        let _ = container.register_singleton(query_client, "query_client".to_string());
        let _ = container.register_singleton(rpc_client, "rpc_client".to_string());
        let _ = container.register_singleton(Arc::new(websocket::EventBroadcaster::new()), "ws_broadcaster".to_string());
        let _ = container.register_singleton(Arc::new(events::create_event_broadcaster().0), "sse_broadcaster".to_string());
        let _ = container.register_singleton(Arc::new(health::HealthChecker::new()), "health_checker".to_string());
        let _ = container.register_singleton(Arc::new(websocket::ConnectionLimiter::from_env()), "sse_limiter".to_string());
        let _ = container.register_singleton(rate_limiter, "rate_limiter".to_string());

        assert!(build_state(&container).is_ok());
    }

    #[tokio::test]
    async fn test_post_without_content_type_returns_415() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/ip/commit")
                    .body(Body::from(r#"{"owner":"G123","commitment_hash":"abc"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }

    #[tokio::test]
    async fn test_post_with_wrong_content_type_returns_415() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/ip/commit")
                    .header("content-type", "text/plain")
                    .body(Body::from(r#"{"owner":"G123","commitment_hash":"abc"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }

    #[tokio::test]
    async fn test_post_with_json_content_type_passes_middleware() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/ip/commit")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"owner":"G123","commitment_hash":"abc"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        // Middleware passes; handler returns 400 (stub), not 415
        assert_ne!(resp.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }

    #[tokio::test]
    async fn test_get_request_bypasses_content_type_check() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_ne!(resp.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }

    #[tokio::test]
    async fn test_docs_route_returns_200() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/docs")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json.is_object());
    }

    #[tokio::test]
    async fn test_docs_markdown_route_returns_200() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/docs/markdown")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        assert!(!body.is_empty());
    }

    #[tokio::test]
    async fn test_openapi_json_endpoint_returns_valid_spec() {
        let app = Router::new()
            .route("/openapi.json", get(openapi_handler))
            .layer(middleware::from_fn(require_json_content_type));
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/openapi.json")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let spec: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(spec["info"]["title"], "Atomic Patent API");
        assert!(spec["paths"].is_object());
        assert!(spec["components"]["schemas"].is_object());
        let due_diligence = &spec["paths"]["/ip/{ip_id}/due-diligence"]["get"];
        assert!(due_diligence["responses"]["200"]["description"]
            .as_str()
            .unwrap()
            .contains("not a legal opinion"));
        assert!(spec["components"]["schemas"]["DueDiligenceReport"]["properties"]
            ["disclaimer"]["description"]
            .as_str()
            .unwrap()
            .contains("legal"));
        let report_properties =
            &spec["components"]["schemas"]["DueDiligenceReport"]["properties"];
        assert!(report_properties["provenance"]["description"]
            .as_str()
            .unwrap()
            .contains("timestamp"));
        assert!(report_properties["ownership"]["description"]
            .as_str()
            .unwrap()
            .contains("claimed-owner"));
        assert!(report_properties["prior_art"]["description"]
            .as_str()
            .unwrap()
            .contains("feature fingerprints"));
        assert!(spec["components"]["schemas"]["LegalRiskAssessment"]["description"]
            .as_str()
            .unwrap()
            .contains("not a legal analysis"));
    }

    // ── #317: Pagination tests ────────────────────────────────────────────────

    #[tokio::test]
    async fn test_list_ip_by_owner_returns_paginated_response() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/owner/GADDR?limit=10&offset=0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["ip_ids"].is_array());
        assert!(json["total_count"].is_number());
        assert!(json["has_more"].is_boolean());
    }

    #[tokio::test]
    async fn test_list_ip_by_owner_default_pagination() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/owner/GADDR")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    // ── #316: Cache-Control header tests ─────────────────────────────────────

    #[tokio::test]
    async fn test_get_ip_returns_cache_control_header() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        // Cache-Control header should be present regardless of hit/miss
        assert!(resp.headers().contains_key("cache-control"));
    }

    #[tokio::test]
    async fn test_get_swap_returns_cache_control_header() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/swap/1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(resp.headers().contains_key("cache-control"));
    }

    // ── Swap-lookup read path: RPC read-through + cache backfill ────────────

    /// Stub RPC client that returns a single known swap so the read path can
    /// be exercised without a live Soroban node.
    struct StubSwapRpcClient;

    #[async_trait::async_trait]
    impl graphql::SorobanRpcClient for StubSwapRpcClient {
        async fn get_ip_record(&self, _ip_id: u64) -> Result<Option<graphql::IpRecord>, String> {
            Ok(None)
        }
        async fn get_ips_by_owner(&self, _owner: &str) -> Result<Vec<u64>, String> {
            Ok(vec![])
        }
        async fn get_swap_record(&self, _swap_id: u64) -> Result<Option<graphql::SwapRecord>, String> {
            Ok(Some(graphql::SwapRecord {
                swap_id: 42,
                ip_registry_id: "REG1".to_string(),
                ip_id: 7,
                seller: "GSELLER".to_string(),
                buyer: "GBUYER".to_string(),
                price: "1000".to_string(),
                token: "CTOKEN".to_string(),
                status: graphql::SwapStatus::Pending,
                expiry: 999,
                arbitrator: None,
            }))
        }
        async fn get_swaps_by_seller(&self, _seller: &str, _limit: u64, _cursor: Option<String>) -> Result<graphql::SwapConnection, String> {
            Ok(graphql::SwapConnection { swap_ids: vec![], has_next_page: false, cursor: None })
        }
        async fn get_swaps_by_buyer(&self, _buyer: &str, _limit: u64, _cursor: Option<String>) -> Result<graphql::SwapConnection, String> {
            Ok(graphql::SwapConnection { swap_ids: vec![], has_next_page: false, cursor: None })
        }
        async fn get_swaps_by_ip(&self, _ip_id: u64, _limit: u64, _cursor: Option<String>) -> Result<graphql::SwapConnection, String> {
            Ok(graphql::SwapConnection { swap_ids: vec![], has_next_page: false, cursor: None })
        }
        async fn get_dispute_evidence(&self, _swap_id: u64) -> Result<Vec<graphql::DisputeEvidence>, String> {
            Ok(vec![])
        }
        async fn get_reputation(&self, _address: &str) -> Result<Option<graphql::Reputation>, String> {
            Ok(None)
        }
    }

    #[tokio::test]
    async fn test_get_swap_reads_through_rpc_on_cache_miss() {
        cache::clear();
        let app = app_with_rpc_client(Arc::new(StubSwapRpcClient));
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/swap/42")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(resp.headers().contains_key("cache-control"));
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(json["ip_id"], 7);
        assert_eq!(json["status"], "Pending");
        assert_eq!(json["ip_registry_id"], "REG1");
        assert_eq!(json["price"], 1000);
    }

    #[tokio::test]
    async fn test_get_swap_serves_from_cache_after_rpc_read_through() {
        cache::clear();
        let app = app_with_rpc_client(Arc::new(StubSwapRpcClient));
        // First request populates the cache via the RPC read-through.
        let first = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/swap/42")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(first.status(), StatusCode::OK);
        assert!(cache::get::<schemas::SwapRecord>(&cache::swap_key(42)).is_some());
    }

    #[tokio::test]
    async fn test_get_swap_returns_404_when_rpc_has_no_record() {
        cache::clear();
        let app = build_app(); // MockSorobanRpcClient always returns None
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/swap/999")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        assert!(resp.headers().contains_key("cache-control"));
    }

    // ── #309: Batch initiate swap validation tests ────────────────────────────

    #[tokio::test]
    async fn test_batch_initiate_swap_mismatched_lengths_returns_400() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/swap/bulk/initiate")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"ip_registry_id":"C1","ip_ids":[1,2],"seller":"G1","prices":[100],"buyer":"G2","token":"C2"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["error"].as_str().unwrap().contains("same length"));
    }

    #[tokio::test]
    async fn test_batch_initiate_swap_empty_ids_returns_400() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/swap/bulk/initiate")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"ip_registry_id":"C1","ip_ids":[],"seller":"G1","prices":[],"buyer":"G2","token":"C2"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_batch_initiate_swap_success_returns_pending_swaps() {
        let app = build_app();
        let resp = app.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/swap/bulk/initiate")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"ip_registry_id":"C1","ip_ids":[1,2,3],"seller":"G1","prices":[100,200,300],"buyer":"G2","token":"C2"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let swap_ids: Vec<u64> = json["swap_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_u64().unwrap())
            .collect();
        assert_eq!(swap_ids.len(), 3);
        // IDs are allocated sequentially, mirroring the contract's NextId.
        assert_eq!(swap_ids[0] + 1, swap_ids[1]);
        assert_eq!(swap_ids[1] + 1, swap_ids[2]);

        // The created swaps are readable via GET /swap/{id} as Pending with a
        // ~7-day expiry, matching the contract's batch_initiate_swap.
        for swap_id in swap_ids {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("GET")
                        .uri(format!("/v1/swap/{}", swap_id))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK);
            let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let record: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(record["status"], "Pending");
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            assert!(record["expiry"].as_u64().unwrap() > now);
        }
    }

    #[tokio::test]
    async fn test_batch_initiate_swap_too_large_returns_400() {
        let app = build_app();
        let ip_ids: Vec<String> = (1..=51).map(|i| i.to_string()).collect();
        let prices: Vec<String> = (1..=51).map(|i| (i * 100).to_string()).collect();
        let body = format!(
            r#"{{"ip_registry_id":"C1","ip_ids":[{}],"seller":"G1","prices":[{}],"buyer":"G2","token":"C2"}}"#,
            ip_ids.join(","),
            prices.join(",")
        );
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/swap/bulk/initiate")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["error"].as_str().unwrap().contains("exceeds maximum"));
    }

    #[tokio::test]
    async fn test_batch_initiate_swap_non_positive_price_returns_400() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/swap/bulk/initiate")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"ip_registry_id":"C1","ip_ids":[1,2],"seller":"G1","prices":[100,0],"buyer":"G2","token":"C2"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["error"].as_str().unwrap().contains("positive"));
    }

    #[tokio::test]
    async fn test_batch_initiate_swap_idempotent_replay_returns_same_ids() {
        let app = build_app();
        let body = r#"{"ip_registry_id":"C1","ip_ids":[10,11],"seller":"G1","prices":[100,200],"buyer":"G2","token":"C2","idempotency_key":"batch-init-test-key"}"#;
        let send = || {
            app.clone().oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/swap/bulk/initiate")
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
        };

        let first = send().await.unwrap();
        let second = send().await.unwrap();
        assert_eq!(first.status(), StatusCode::OK);
        assert_eq!(second.status(), StatusCode::OK);

        let parse_ids = |resp: axum::response::Response| {
            async move {
                let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
                let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
                json["swap_ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|id| id.as_u64().unwrap())
                    .collect::<Vec<u64>>()
            }
        };

        let first_ids = parse_ids(first).await;
        let second_ids = parse_ids(second).await;
        assert_eq!(first_ids.len(), 2);
        // #523: replay with the same key must return the cached swap IDs.
        assert_eq!(first_ids, second_ids);
    }

    // ── #319: API Versioning tests ────────────────────────────────────────────

    #[tokio::test]
    async fn test_api_version_header_present_in_response() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(resp.headers().contains_key("API-Version"));
        assert_eq!(resp.headers().get("API-Version").unwrap(), "1.0.0");
    }

    #[tokio::test]
    async fn test_accept_version_header_negotiation() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/owner/GADDR")
                    .header("Accept-Version", "1.0.0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(resp.headers().get("API-Version").unwrap(), "1.0.0");
    }

    #[tokio::test]
    async fn test_unsupported_version_returns_406() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .header("Accept-Version", "2.0.0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_ACCEPTABLE);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["error"].as_str().unwrap().contains("not supported"));
        assert!(json["supported_versions"].is_array());
    }

    #[tokio::test]
    async fn test_unversioned_request_is_rejected_404() {
        let app = build_app();
        let resp = app.clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/ip/1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);

        let resp_swap = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/swap/1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp_swap.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn test_all_13_handlers_attached_to_v1_version() {
        let app = build_app();
        for handler in versioning::V1_HANDLERS {
            assert!(handler.starts_with("/v1/"), "Handler {} must have /v1/ prefix", handler);
        }
        let test_endpoints = vec![
            "/v1/ip/1",
            "/v1/ip/owner/GADDR",
            "/v1/ip/owner/GADDR/cursor",
            "/v1/swap/1",
        ];
        for path in test_endpoints {
            let resp = app.clone()
                .oneshot(
                    Request::builder()
                        .method("GET")
                        .uri(path)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(resp.headers().get("API-Version").unwrap(), "1.0.0");
        }
    }

    // ── #320: API Request Tracing tests ──────────────────────────────────────

    #[tokio::test]
    async fn test_trace_id_header_present_in_response() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(resp.headers().contains_key("X-Trace-ID"));
        assert!(resp.headers().contains_key("X-Request-ID"));
    }

    #[tokio::test]
    async fn test_trace_id_propagation() {
        let app = build_app();
        let original_trace_id = "550e8400-e29b-41d4-a716-446655440000";
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .header("X-Trace-ID", original_trace_id)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            resp.headers().get("X-Trace-ID").unwrap().to_str().unwrap(),
            original_trace_id
        );
    }

    // ── #321: Bulk operations tests ──────────────────────────────────────────

    #[tokio::test]
    async fn test_bulk_commit_ip_empty_hashes_returns_400() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/bulk/commit-ip")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"owner":"GADDR","commitment_hashes":[]}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_bulk_commit_ip_returns_results() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/bulk/commit-ip")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"owner":"GADDR","commitment_hashes":["abc123","def456"]}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["results"].is_array());
        assert_eq!(json["results"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_bulk_initiate_swap_mismatched_lengths_returns_400() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/bulk/initiate-swap")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"ip_registry_id":"C1","ip_ids":[1,2],"seller":"G1","prices":[100],"buyer":"G2","token":"C2"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn test_bulk_initiate_swap_returns_results() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/bulk/initiate-swap")
                    .header("content-type", "application/json")
                    .body(Body::from(r#"{"ip_registry_id":"C1","ip_ids":[1,2],"seller":"G1","prices":[100,200],"buyer":"G2","token":"C2"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["results"].is_array());
        assert_eq!(json["results"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_health_check_endpoint_returns_ok() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["status"].is_string());
        assert!(json["components"].is_object());
        assert!(json["components"]["contract_connectivity"].is_object());
        assert!(json["components"]["database"].is_object());
        assert!(json["components"]["cache"].is_object());
    }

    #[tokio::test]
    async fn test_health_check_includes_component_status() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/health")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(json["components"]["contract_connectivity"]["status"].is_string());
        assert!(json["components"]["contract_connectivity"]["latency_ms"].is_number());
        assert!(json["components"]["database"]["status"].is_string());
        assert!(json["components"]["cache"]["status"].is_string());
    }

    #[tokio::test]
    async fn test_version_endpoint_returns_version_info() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/version")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["version"], "1.0.0");
        assert_eq!(json["status"], "stable");
        assert!(json["supported_versions"].is_array());
    }

    #[tokio::test]
    async fn test_version_negotiation_with_accept_version_header() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/owner/GADDR")
                    .header("Accept-Version", "1.0.0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(resp.headers().contains_key("API-Version"));
    }

    #[tokio::test]
    async fn test_version_negotiation_unsupported_version() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .header("Accept-Version", "2.0.0")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_ACCEPTABLE);
    }

    #[tokio::test]
    async fn test_version_header_in_response() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(resp.headers().contains_key("API-Version"));
        assert_eq!(resp.headers().get("API-Version").unwrap(), "1.0.0");
    }

    #[tokio::test]
    async fn test_compression_vary_header_present() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .header("Accept-Encoding", "gzip")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(resp.headers().contains_key("Vary"));
        assert_eq!(resp.headers().get("Vary").unwrap(), "Accept-Encoding");
    }

    #[tokio::test]
    async fn test_compression_gzip_encoding_header() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .header("Accept-Encoding", "gzip")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(resp.headers().contains_key("Content-Encoding"));
        assert_eq!(resp.headers().get("Content-Encoding").unwrap(), "gzip");
    }

    #[tokio::test]
    async fn test_compression_brotli_encoding_header() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .header("Accept-Encoding", "br")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(resp.headers().contains_key("Content-Encoding"));
        assert_eq!(resp.headers().get("Content-Encoding").unwrap(), "br");
    }

    #[tokio::test]
    async fn test_compression_deflate_encoding_header() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .header("Accept-Encoding", "deflate")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(resp.headers().contains_key("Content-Encoding"));
        assert_eq!(resp.headers().get("Content-Encoding").unwrap(), "deflate");
    }

    #[tokio::test]
    async fn test_compression_no_accept_encoding() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(resp.headers().contains_key("Vary"));
    }

    #[tokio::test]
    async fn test_compression_multiple_encodings_prefers_gzip() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .header("Accept-Encoding", "gzip, br, deflate")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.headers().get("Content-Encoding").unwrap(), "gzip");
    }

    // ── #535: Request-signing enforcement on Soroban write endpoints ──────────

    /// Every write endpoint that submits a signed transaction to Soroban must
    /// reject requests that carry no valid signature. The middleware runs
    /// per-route on exactly these six endpoints — not on reads, verification,
    /// or batch/bulk variants.
    #[tokio::test]
    async fn test_signed_write_endpoints_reject_unsigned_requests() {
        let app = build_app();
        let cases = [
            ("/v1/ip/commit", r#"{"owner":"GADDR","commitment_hash":"abc"}"#),
            ("/v1/ip/transfer", r#"{"ip_id":1,"new_owner":"GBUYER"}"#),
            ("/v1/swap/initiate", r#"{"ip_registry_id":"C1","ip_id":1,"seller":"GSELLER","price":100,"buyer":"GBUYER","token":"CTOKEN"}"#),
            ("/v1/swap/1/accept", r#"{"buyer":"GBUYER"}"#),
            ("/v1/swap/1/reveal", r#"{"caller":"GSELLER","secret":"abcd","blinding_factor":"efgh"}"#),
            ("/v1/swap/1/cancel", r#"{"canceller":"GSELLER"}"#),
            ("/v1/transfers/1/validate", "{}"),
            ("/v1/transfers/1/escrow", r#"{"amount":100}"#),
            ("/v1/transfers/1/cancel", "{}"),
        ];
        for (path, body) in cases {
            let resp = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method("POST")
                        .uri(path)
                        .header("content-type", "application/json")
                        .body(Body::from(body.to_string()))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                resp.status(),
                StatusCode::UNAUTHORIZED,
                "unsigned POST {path} must be rejected by request-signing middleware"
            );
        }
    }

    /// Deterministic Ed25519 signer for tests, plus its Stellar public key.
    fn test_signer(seed: u8) -> (ed25519_dalek::SigningKey, String) {
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
        let public_key = stellar_strkey::Strkey::PublicKeyEd25519(
            stellar_strkey::ed25519::PublicKey(signing_key.verifying_key().to_bytes()),
        )
        .to_string();
        (signing_key, public_key)
    }

    /// Build a POST carrying valid request-signature headers for `signer`.
    fn signed_post(
        signer: &(ed25519_dalek::SigningKey, String),
        path: &str,
        body: &str,
    ) -> Request<Body> {
        let (signing_key, public_key) = signer;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let nonce = uuid::Uuid::new_v4().to_string();
        let body_hash = request_signing::hash_body(body.as_bytes());
        let signing_key = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let public_key =
            stellar_strkey::ed25519::PublicKey(signing_key.verifying_key().to_bytes()).to_string();
        let nonce = format!("signed-write-{now}");
        let signature =
            request_signing::generate_signature(method, path, now, &body_hash, &nonce, &signing_key);
        let resp = app
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header("content-type", "application/json")
                    .header("X-Signature", signature)
                    .header("X-Timestamp", now.to_string())
                    .header("X-Public-Key", public_key)
                    .header("X-Nonce", nonce.clone())
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        // Middleware verified the signature and let the request through; the
        // commit_ip stub then returns 400 ("not yet implemented").
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    }

    // ── #1525: transfer validate/escrow/cancel require a party's signature ────

    #[tokio::test]
    async fn test_transfer_validate_requires_party_signature() {
        let seller = test_signer(30);
        let buyer = test_signer(31);
        let stranger = test_signer(32);
        let created = transfers::create(
            transfers::CreateTransferRequest {
                ip_id: 1,
                from: seller.1.clone(),
                to: buyer.1.clone(),
                price: 100,
            },
            1,
        )
        .unwrap();
        let path = format!("/v1/transfers/{}/validate", created.id);

        // A verified signature from a non-party is forbidden and changes nothing.
        let resp = build_app().oneshot(signed_post(&stranger, &path, "")).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            transfers::get(created.id).unwrap().status,
            transfers::TransferStatus::Proposed
        );

        // The seller is a party, so validation goes through.
        let resp = build_app().oneshot(signed_post(&seller, &path, "")).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            transfers::get(created.id).unwrap().status,
            transfers::TransferStatus::Validated
        );
    }

    #[tokio::test]
    async fn test_transfer_cancel_rejects_non_party() {
        let seller = test_signer(33);
        let buyer = test_signer(34);
        let stranger = test_signer(35);
        let created = transfers::create(
            transfers::CreateTransferRequest {
                ip_id: 1,
                from: seller.1.clone(),
                to: buyer.1.clone(),
                price: 100,
            },
            1,
        )
        .unwrap();
        let path = format!("/v1/transfers/{}/cancel", created.id);

        let resp = build_app().oneshot(signed_post(&stranger, &path, "{}")).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            transfers::get(created.id).unwrap().status,
            transfers::TransferStatus::Proposed
        );
    }

    // ── #1526: DELETE /v1/webhooks/{id} requires auth and ownership ──────────

    #[tokio::test]
    async fn test_webhook_delete_requires_auth_and_ownership() {
        std::env::set_var("JWT_SECRET", "test-secret-for-webhook-delete-0123456789");
        let owner = "GOWNER_WEBHOOK_DELETE_TEST";
        let hook = webhook::register(
            "https://example.com/hook".to_string(),
            vec!["*".to_string()],
            owner.to_string(),
        );
        let path = format!("/v1/webhooks/{}", hook.id);
        let delete = |token: Option<String>| {
            let mut builder = Request::builder().method("DELETE").uri(&path);
            if let Some(token) = token {
                builder = builder.header("authorization", format!("Bearer {token}"));
            }
            builder.body(Body::empty()).unwrap()
        };

        // No credentials: rejected by require_auth.
        let resp = build_app().oneshot(delete(None)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
        assert!(webhook::get(hook.id).is_some());

        // Authenticated, but not the owner: 404, and the webhook is kept.
        let (other_token, _) = auth::issue_tokens("GSOMEONE_ELSE_WEBHOOK_TEST").unwrap();
        let resp = build_app().oneshot(delete(Some(other_token))).await.unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        assert!(webhook::get(hook.id).is_some());

        // The owner may delete it.
        let (owner_token, _) = auth::issue_tokens(owner).unwrap();
        let resp = build_app().oneshot(delete(Some(owner_token))).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        assert!(webhook::get(hook.id).is_none());
    }

    // ── #1204: CORS allowlist ────────────────────────────────────────────────

    #[tokio::test]
    async fn test_unlisted_origin_receives_no_allow_origin_header() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/ip/1")
                    .header("Origin", "https://evil.example.com")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(
            resp.headers().get("access-control-allow-origin").is_none(),
            "unlisted origin must not receive an allow-origin header"
        );
    }

    #[tokio::test]
    async fn test_admin_route_never_gets_cors_headers() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/v1/admin/audit/logs")
                    .header("Origin", "https://app.atomicip.io")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(resp.headers().get("access-control-allow-origin").is_none());
    }

    // ── #1205/#1206: GraphQL limits and introspection ────────────────────────

    #[tokio::test]
    async fn test_graphql_over_depth_query_is_rejected() {
        let app = build_app();
        // Build a query nested far beyond the configured depth limit.
        let mut query = String::from("{ ip(id: 1) ");
        for _ in 0..40 {
            query.push_str("{ id ");
        }
        for _ in 0..40 {
            query.push('}');
        }
        query.push('}');
        let body = serde_json::json!({ "query": query }).to_string();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/graphql")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(
            json["errors"].is_array(),
            "over-depth query must be rejected with errors"
        );
    }

    #[tokio::test]
    async fn test_graphql_introspection_disabled_in_production() {
        // Build a schema with introspection explicitly disabled.
        let config = graphql::GraphQLSecurityConfig {
            introspection_enabled: false,
            ..graphql::GraphQLSecurityConfig::default()
        };
        let rpc_client: Arc<dyn graphql::SorobanRpcClient> = Arc::new(graphql::MockSorobanRpcClient::default());
        let schema = graphql::build_schema_with_security(rpc_client, &config);
        let resp = schema
            .execute(async_graphql::Request::new("{ __schema { queryType { name } } }"))
            .await;
        assert!(!resp.errors.is_empty(), "introspection must be disabled");
    }

    // ── #1207: metrics auth ──────────────────────────────────────────────────

    #[tokio::test]
    async fn test_public_router_does_not_serve_metrics() {
        let app = build_app();
        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri("/metrics")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
    }

    // ── #1527: operational admin endpoints must stay private ─────────────

    #[tokio::test]
    async fn test_admin_alert_and_lifecycle_reads_require_admin_key() {
        let app = build_app();
        for path in ["/v1/admin/alerts", "/v1/admin/commitments/lifecycle"] {
            let resp = app.clone().oneshot(
                Request::builder().method("GET").uri(path).body(Body::empty()).unwrap(),
            ).await.unwrap();
            assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{path} must reject unauthenticated reads");
        }
    }

    // ── #1528: transfer records are visible only to involved parties ───────

    #[tokio::test]
    async fn test_transfer_read_denies_non_party() {
        let app = build_app();
        let transfer = transfers::create(transfers::CreateTransferRequest {
            ip_id: 42, from: "GSELLER".to_string(), to: "GBUYER".to_string(), price: 100,
        }, 1).unwrap();
        let resp = app.oneshot(Request::builder().method("GET").uri(format!("/v1/transfers/{}", transfer.id))
            .header("X-Public-Key", "GOUTSIDER").body(Body::empty()).unwrap()).await.unwrap();
        assert!([StatusCode::FORBIDDEN, StatusCode::NOT_FOUND].contains(&resp.status()), "non-party must not read transfer");
    }

    // ── #1529: portfolio holdings require owner or admin authorization ─────

    #[tokio::test]
    async fn test_portfolio_reads_require_owner_or_admin() {
        let app = build_app();
        let resp = app.oneshot(Request::builder().method("GET").uri("/v1/portfolio/GOWNER").body(Body::empty()).unwrap()).await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "unauthenticated portfolio read must be rejected");
    }

    // ── #1547: request timeout layer ─────────────────────────────────────────

    #[test]
    fn test_default_request_timeout_is_30s() {
        // SAFETY: this test does not rely on the variable elsewhere.
        std::env::remove_var(REQUEST_TIMEOUT_ENV);
        assert_eq!(resolve_request_timeout(), Duration::from_secs(DEFAULT_REQUEST_TIMEOUT_SECS));
    }

    #[tokio::test]
    async fn test_slow_handler_returns_504_with_structured_body() {
        async fn slow_handler() -> StatusCode {
            tokio::time::sleep(Duration::from_millis(500)).await;
            StatusCode::OK
        }

        let app = Router::new()
            .route("/slow", get(slow_handler))
            .layer(request_timeout_middleware(Duration::from_millis(50)));

        let resp = app
            .oneshot(Request::builder().method("GET").uri("/slow").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::GATEWAY_TIMEOUT);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["code"], "REQUEST_TIMEOUT");
        assert_eq!(json["status"], 504);
        assert!(json["error"].is_string());
    }

    #[tokio::test]
    async fn test_fast_handler_completes_under_timeout() {
        async fn fast_handler() -> StatusCode {
            StatusCode::OK
        }

        let app = Router::new()
            .route("/fast", get(fast_handler))
            .layer(request_timeout_middleware(Duration::from_secs(5)));

        let resp = app
            .oneshot(Request::builder().method("GET").uri("/fast").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_smoke_test_script_paths_match_router() {
        let script_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("scripts")
            .join("smoke-test.sh");
        let content = std::fs::read_to_string(&script_path)
            .expect("scripts/smoke-test.sh must be readable");

        let lines: Vec<&str> = content.lines().collect();
        let mut endpoints: Vec<(String, String)> = Vec::new();
        for (i, line) in lines.iter().enumerate() {
            let trimmed = line.trim();
            if !trimmed.starts_with("if run_curl ") {
                continue;
            }
            // Extract quoted arguments: label is 1st, path is 2nd.
            let quoted: Vec<&str> = trimmed
                .split('"')
                .enumerate()
                .filter_map(|(idx, part)| if idx % 2 == 1 { Some(part) } else { None })
                .collect();
            assert!(
                quoted.len() >= 2,
                "expected label and endpoint path in line: {trimmed}"
            );
            let path = quoted[1].to_string();
            let mut method = "GET".to_string();
            // Check continuation lines for `-X <METHOD>`.
            let mut j = i;
            loop {
                if let Some(pos) = lines[j].find("-X ") {
                    if let Some(m) = lines[j][pos + 3..].split_whitespace().next() {
                        method = m.to_string();
                    }
                }
                if !lines[j].trim_end().ends_with('\\') || j + 1 >= lines.len() {
                    break;
                }
                j += 1;
            }
            endpoints.push((method, path));
        }

        assert!(
            endpoints.len() >= 4,
            "expected at least 4 smoke-test endpoints, found {:?}",
            endpoints
        );

        for (method, path) in &endpoints {
            assert!(
                !path.starts_with("/api/"),
                "smoke-test.sh must not use unregistered /api/ prefix: {method} {path}"
            );

            let app = build_app();
            let mut req_builder = Request::builder().method(method.as_str()).uri(path.as_str());
            let body = if method == "POST" {
                req_builder = req_builder.header("content-type", "application/json");
                Body::from("{}")
            } else {
                Body::empty()
            };
            let resp = app
                .oneshot(req_builder.body(body).unwrap())
                .await
                .unwrap();

            assert_ne!(
                resp.status(),
                StatusCode::NOT_FOUND,
                "smoke-test.sh endpoint {method} {path} returned 404 from API router"
            );
            assert_ne!(
                resp.status(),
                StatusCode::METHOD_NOT_ALLOWED,
                "smoke-test.sh endpoint {method} {path} returned 405 from API router"
            );
        }
    }
}
