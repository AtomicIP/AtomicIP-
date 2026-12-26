//! IP transfer facilitation service (#1093).
//!
//! Guides an IP transfer through a validated, escrow-backed workflow:
//!
//! ```text
//! Proposed --validate--> Validated --fund escrow--> Funded --(automatic)--> Settled
//!     |                      |
//!     +------cancel----------+--------> Cancelled
//! ```
//!
//! Once the full price is escrowed, settlement runs automatically in the same
//! step, so a funded transfer is never left stranded.

use axum::{extract::{Extension, Path}, http::StatusCode, Json};
use dashmap::DashMap;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::handlers::{Clock, SystemClock};
use crate::request_signing::VerifiedPublicKey;
use crate::schemas::ErrorResponse;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TransferStatus {
    Proposed,
    Validated,
    Funded,
    Settled,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Transfer {
    pub id: u64,
    pub ip_id: u64,
    pub from: String,
    pub to: String,
    /// Agreed price in stroops.
    pub price: i128,
    pub status: TransferStatus,
    /// Amount currently held in escrow, in stroops.
    pub escrow_amount: i128,
    pub created_at: u64,
    pub settled_at: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateTransferRequest {
    pub ip_id: u64,
    pub from: String,
    pub to: String,
    pub price: i128,
}

#[derive(Debug, Clone, Deserialize)]
pub struct FundEscrowRequest {
    pub amount: i128,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TransferError {
    NotFound(u64),
    Invalid(String),
    InvalidState(String),
    /// The verified signer is not the seller or buyer of the transfer.
    Forbidden(String),
}

impl TransferError {
    fn status(&self) -> StatusCode {
        match self {
            TransferError::NotFound(_) => StatusCode::NOT_FOUND,
            TransferError::Invalid(_) => StatusCode::BAD_REQUEST,
            TransferError::InvalidState(_) => StatusCode::CONFLICT,
            TransferError::Forbidden(_) => StatusCode::FORBIDDEN,
        }
    }

    fn message(&self) -> String {
        match self {
            TransferError::NotFound(id) => format!("transfer {id} not found"),
            TransferError::Invalid(msg)
            | TransferError::InvalidState(msg)
            | TransferError::Forbidden(msg) => msg.clone(),
        }
    }
}

/// Hot store: only active (non-terminal) transfers live here.
static TRANSFERS: Lazy<DashMap<u64, Transfer>> = Lazy::new(DashMap::new);
/// Archive store: terminal (settled/cancelled) transfers, keyed by ID.
static ARCHIVE: Lazy<DashMap<u64, ArchivedTransfer>> = Lazy::new(DashMap::new);
static NEXT_TRANSFER_ID: AtomicU64 = AtomicU64::new(1);

/// How long terminal transfers are retained in the archive before being purged.
pub const ARCHIVE_RETENTION_SECS: u64 = 7 * 24 * 60 * 60;

#[derive(Debug, Clone)]
struct ArchivedTransfer {
    transfer: Transfer,
    /// Wall-clock time (unix seconds) at which this record may be purged.
    expires_at: u64,
}

impl TransferStatus {
    /// Terminal transfers are moved out of the hot store into the archive.
    fn is_terminal(self) -> bool {
        matches!(self, TransferStatus::Settled | TransferStatus::Cancelled)
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Move a terminal transfer from the hot store into the archive with a retention deadline.
fn archive_terminal(transfer: Transfer) {
    let expires_at = unix_now().saturating_add(ARCHIVE_RETENTION_SECS);
    ARCHIVE.insert(
        transfer.id,
        ArchivedTransfer {
            transfer,
            expires_at,
        },
    );
}

/// Drop archived transfers whose retention window has elapsed.
fn purge_expired_archive() {
    let now = unix_now();
    ARCHIVE.retain(|_, entry| entry.expires_at > now);
}

/// Open a new transfer proposal for an IP between two distinct parties.
pub fn create(req: CreateTransferRequest, now: u64) -> Result<Transfer, TransferError> {
    if req.from.trim().is_empty() || req.to.trim().is_empty() {
        return Err(TransferError::Invalid("from and to must not be empty".to_string()));
    }
    if req.from == req.to {
        return Err(TransferError::Invalid("from and to must be different parties".to_string()));
    }
    if req.price <= 0 {
        return Err(TransferError::Invalid("price must be positive".to_string()));
    }
    let transfer = Transfer {
        id: NEXT_TRANSFER_ID.fetch_add(1, Ordering::Relaxed),
        ip_id: req.ip_id,
        from: req.from,
        to: req.to,
        price: req.price,
        status: TransferStatus::Proposed,
        escrow_amount: 0,
        created_at: now,
        settled_at: None,
    };
    TRANSFERS.insert(transfer.id, transfer.clone());
    Ok(transfer)
}

pub fn get(id: u64) -> Option<Transfer> {
    if let Some(t) = TRANSFERS.get(&id) {
        return Some(t.clone());
    }
    purge_expired_archive();
    ARCHIVE.get(&id).map(|entry| entry.transfer.clone())
}

/// Mark a proposal as validated, ready for escrow funding. `caller` must be a party to the transfer.
pub fn validate(id: u64, caller: &str) -> Result<Transfer, TransferError> {
    transition(id, caller, |t| {
        if t.status != TransferStatus::Proposed {
            return Err(TransferError::InvalidState(format!(
                "only a proposed transfer can be validated (status is {:?})",
                t.status
            )));
        }
        t.status = TransferStatus::Validated;
        Ok(())
    })
}

/// Deposit the full price into escrow. Settlement follows automatically once fully funded.
/// `caller` must be a party to the transfer.
pub fn fund_escrow(id: u64, amount: i128, now: u64, caller: &str) -> Result<Transfer, TransferError> {
    transition(id, caller, |t| {
        if t.status != TransferStatus::Validated {
            return Err(TransferError::InvalidState(format!(
                "escrow can only be funded for a validated transfer (status is {:?})",
                t.status
            )));
        }
        if amount != t.price {
            return Err(TransferError::Invalid(format!(
                "escrow amount must equal the agreed price of {}",
                t.price
            )));
        }
        t.escrow_amount = amount;
        t.status = TransferStatus::Funded;
        // Automatic settlement: the full price is now escrowed, so settle in this same step.
        settle_funded(t, now);
        Ok(())
    })
}

fn settle_funded(t: &mut Transfer, now: u64) {
    debug_assert_eq!(t.status, TransferStatus::Funded);
    t.status = TransferStatus::Settled;
    t.settled_at = Some(now);
}

/// Cancel a transfer before escrow is funded. Funded or settled transfers cannot be cancelled.
/// `caller` must be a party to the transfer.
pub fn cancel(id: u64, caller: &str) -> Result<Transfer, TransferError> {
    transition(id, caller, |t| {
        match t.status {
            TransferStatus::Proposed | TransferStatus::Validated => {
                t.status = TransferStatus::Cancelled;
                Ok(())
            }
            other => Err(TransferError::InvalidState(format!(
                "transfer cannot be cancelled once it is {other:?}"
            ))),
        }
    })
}

/// Only the transfer's seller (`from`) or buyer (`to`) may act on it.
fn require_party(t: &Transfer, caller: &str) -> Result<(), TransferError> {
    if t.from == caller || t.to == caller {
        Ok(())
    } else {
        Err(TransferError::Forbidden(format!(
            "caller is not a party to transfer {}",
            t.id
        )))
    }
}

/// Apply a state change after checking the caller is a party. The check and the
/// change run under the same entry lock, so they cannot interleave.
fn transition(
    id: u64,
    caller: &str,
    apply: impl FnOnce(&mut Transfer) -> Result<(), TransferError>,
) -> Result<Transfer, TransferError> {
    let mut entry = TRANSFERS.get_mut(&id).ok_or(TransferError::NotFound(id))?;
    require_party(&entry, caller)?;
    apply(&mut entry)?;
    Ok(entry.clone())
}

/// Caller identity established by request-signature middleware. The routes
/// are signed, so a missing identity means the request was not verified.
fn signer(identity: Option<Extension<VerifiedPublicKey>>) -> Result<String, (StatusCode, Json<ErrorResponse>)> {
    identity
        .map(|Extension(key)| key.as_str().to_string())
        .ok_or_else(|| {
            (
                StatusCode::UNAUTHORIZED,
                Json(ErrorResponse {
                    error: "a verified request signature is required".to_string(),
                }),
            )
        })
}

fn respond(result: Result<Transfer, TransferError>) -> Result<Json<Transfer>, (StatusCode, Json<ErrorResponse>)> {
    result.map(Json).map_err(|err| {
        (err.status(), Json(ErrorResponse { error: err.message() }))
    })
}

/// `POST /v1/transfers` — propose an IP transfer.
pub async fn create_transfer(
    Json(body): Json<CreateTransferRequest>,
) -> Result<(StatusCode, Json<Transfer>), (StatusCode, Json<ErrorResponse>)> {
    match create(body, SystemClock.now()) {
        Ok(transfer) => Ok((StatusCode::CREATED, Json(transfer))),
        Err(err) => Err((err.status(), Json(ErrorResponse { error: err.message() }))),
    }
}

/// `GET /v1/transfers/{id}` — current state of a transfer.
pub async fn get_transfer(Path(id): Path<u64>) -> Result<Json<Transfer>, (StatusCode, Json<ErrorResponse>)> {
    respond(get(id).ok_or(TransferError::NotFound(id)))
}

/// `POST /v1/transfers/{id}/validate` — validate a proposed transfer. Signed; caller must be a party.
pub async fn validate_transfer(
    identity: Option<Extension<VerifiedPublicKey>>,
    Path(id): Path<u64>,
) -> Result<Json<Transfer>, (StatusCode, Json<ErrorResponse>)> {
    let caller = signer(identity)?;
    respond(validate(id, &caller))
}

/// `POST /v1/transfers/{id}/escrow` — fund escrow, which triggers automatic settlement.
/// Signed; caller must be a party.
pub async fn fund_transfer_escrow(
    identity: Option<Extension<VerifiedPublicKey>>,
    Path(id): Path<u64>,
    Json(body): Json<FundEscrowRequest>,
) -> Result<Json<Transfer>, (StatusCode, Json<ErrorResponse>)> {
    let caller = signer(identity)?;
    respond(fund_escrow(id, body.amount, SystemClock.now(), &caller))
}

/// `POST /v1/transfers/{id}/cancel` — cancel a transfer before escrow is funded.
/// Signed; caller must be a party.
pub async fn cancel_transfer(
    identity: Option<Extension<VerifiedPublicKey>>,
    Path(id): Path<u64>,
) -> Result<Json<Transfer>, (StatusCode, Json<ErrorResponse>)> {
    let caller = signer(identity)?;
    respond(cancel(id, &caller))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SELLER: &str = "GSELLER";
    const BUYER: &str = "GBUYER";

    fn request(price: i128) -> CreateTransferRequest {
        CreateTransferRequest {
            ip_id: 42,
            from: SELLER.to_string(),
            to: BUYER.to_string(),
            price,
        }
    }

    #[test]
    fn full_workflow_settles_automatically_on_funding() {
        let created = create(request(1_000), 100).unwrap();
        assert_eq!(created.status, TransferStatus::Proposed);

        let validated = validate(created.id, SELLER).unwrap();
        assert_eq!(validated.status, TransferStatus::Validated);

        let settled = fund_escrow(created.id, 1_000, 200, BUYER).unwrap();
        assert_eq!(settled.status, TransferStatus::Settled);
        assert_eq!(settled.escrow_amount, 1_000);
        assert_eq!(settled.settled_at, Some(200));
    }

    #[test]
    fn cannot_fund_escrow_before_validation() {
        let created = create(request(500), 1).unwrap();
        let err = fund_escrow(created.id, 500, 2, BUYER).unwrap_err();
        assert!(matches!(err, TransferError::InvalidState(_)));
    }

    #[test]
    fn escrow_must_match_agreed_price() {
        let created = create(request(500), 1).unwrap();
        validate(created.id, SELLER).unwrap();
        let err = fund_escrow(created.id, 499, 2, BUYER).unwrap_err();
        assert!(matches!(err, TransferError::Invalid(_)));
        assert_eq!(get(created.id).unwrap().status, TransferStatus::Validated);
    }

    #[test]
    fn cancel_is_allowed_before_funding_only() {
        let open = create(request(10), 1).unwrap();
        assert_eq!(cancel(open.id, SELLER).unwrap().status, TransferStatus::Cancelled);

        let done = create(request(10), 1).unwrap();
        validate(done.id, SELLER).unwrap();
        fund_escrow(done.id, 10, 2, BUYER).unwrap();
        assert!(matches!(cancel(done.id, SELLER), Err(TransferError::InvalidState(_))));
    }

    #[test]
    fn rejects_invalid_proposals() {
        let mut same = request(10);
        same.to = same.from.clone();
        assert!(matches!(create(same, 1), Err(TransferError::Invalid(_))));
        assert!(matches!(create(request(0), 1), Err(TransferError::Invalid(_))));
    }

    #[test]
    fn unknown_transfer_is_not_found() {
        assert_eq!(validate(u64::MAX, SELLER), Err(TransferError::NotFound(u64::MAX)));
    }

    #[test]
    fn non_party_cannot_validate_fund_or_cancel() {
        let created = create(request(100), 1).unwrap();
        let stranger = "GSTRANGER";

        assert!(matches!(validate(created.id, stranger), Err(TransferError::Forbidden(_))));
        assert_eq!(get(created.id).unwrap().status, TransferStatus::Proposed);

        validate(created.id, SELLER).unwrap();
        assert!(matches!(fund_escrow(created.id, 100, 2, stranger), Err(TransferError::Forbidden(_))));
        assert!(matches!(cancel(created.id, stranger), Err(TransferError::Forbidden(_))));
        assert_eq!(get(created.id).unwrap().status, TransferStatus::Validated);
    }

    #[test]
    fn seller_may_cancel_their_own_transfer() {
        let created = create(request(100), 1).unwrap();
        assert_eq!(cancel(created.id, SELLER).unwrap().status, TransferStatus::Cancelled);
    }

    #[test]
    fn forbidden_maps_to_403() {
        assert_eq!(
            TransferError::Forbidden("x".to_string()).status(),
            StatusCode::FORBIDDEN
        );
    }

    #[test]
    fn terminal_transfers_are_archived_and_retrievable_by_id() {
        // Settled transfer leaves the hot store but stays retrievable.
        let settled = create(request(250), 10).unwrap();
        validate(settled.id).unwrap();
        fund_escrow(settled.id, 250, 20).unwrap();
        assert!(!TRANSFERS.contains_key(&settled.id), "settled transfer must leave the hot store");
        assert!(ARCHIVE.contains_key(&settled.id), "settled transfer must be archived");
        let fetched = get(settled.id).expect("archived settled transfer must be retrievable by ID");
        assert_eq!(fetched.status, TransferStatus::Settled);
        assert_eq!(fetched.settled_at, Some(20));

        // Cancelled transfer leaves the hot store but stays retrievable.
        let cancelled = create(request(75), 30).unwrap();
        cancel(cancelled.id).unwrap();
        assert!(!TRANSFERS.contains_key(&cancelled.id), "cancelled transfer must leave the hot store");
        assert!(ARCHIVE.contains_key(&cancelled.id), "cancelled transfer must be archived");
        let fetched = get(cancelled.id).expect("archived cancelled transfer must be retrievable by ID");
        assert_eq!(fetched.status, TransferStatus::Cancelled);

        // Active transfers remain in the hot store only.
        let active = create(request(5), 40).unwrap();
        assert!(TRANSFERS.contains_key(&active.id));
        assert!(!ARCHIVE.contains_key(&active.id));
    }

    #[test]
    fn expired_archive_entries_are_purged() {
        let transfer = create(request(15), 1).unwrap();
        cancel(transfer.id).unwrap();
        // Force the retention deadline into the past.
        if let Some(mut entry) = ARCHIVE.get_mut(&transfer.id) {
            entry.expires_at = 0;
        }
        assert!(get(transfer.id).is_none(), "expired archive entries must not be retrievable");
        assert!(!ARCHIVE.contains_key(&transfer.id), "expired archive entries must be purged");
    }

    #[test]
    fn transfer_ids_do_not_collide_across_processes() {
        const PROBE: &str = "ATOMICIP_TRANSFER_ID_PROCESS_PROBE";

        if std::env::var_os(PROBE).is_some() {
            let transfer = create(request(10), 1).expect("probe transfer should be created");
            println!("TRANSFER_ID={}", transfer.id);
            return;
        }

        fn id_from_fresh_process(probe: &str) -> u64 {
            let output = std::process::Command::new(std::env::current_exe().expect("test binary path"))
                .args(["--exact", "transfers::tests::transfer_ids_do_not_collide_across_processes", "--nocapture"])
                .env(probe, "1")
                .output()
                .expect("child test process should start");
            assert!(output.status.success(), "child test process failed: {}", String::from_utf8_lossy(&output.stderr));
            let stdout = String::from_utf8_lossy(&output.stdout);
            stdout
                .lines()
                .find_map(|line| line.strip_prefix("TRANSFER_ID=")?.parse().ok())
                .expect("child process should print its generated transfer ID")
        }

        let first = id_from_fresh_process(PROBE);
        let second = id_from_fresh_process(PROBE);
        assert_ne!(first, second, "independent processes must not generate colliding transfer IDs");
    }

    #[test]
    fn repeated_mutations_do_not_duplicate_escrow_or_settlement() {
        let created = create(request(500), 1).unwrap();
        let first_validation = validate(created.id).unwrap();
        assert_eq!(first_validation.status, TransferStatus::Validated);

        // A retried validation must not move the transfer into a second state.
        assert!(matches!(validate(created.id), Err(TransferError::InvalidState(_))));

        let settled = fund_escrow(created.id, 500, 2).unwrap();
        assert_eq!(settled.status, TransferStatus::Settled);
        assert_eq!(settled.escrow_amount, 500);
        assert_eq!(settled.settled_at, Some(2));

        // Retrying the funding request cannot add a second deposit or settlement.
        assert!(matches!(fund_escrow(created.id, 500, 3), Err(TransferError::InvalidState(_))));
        let unchanged = get(created.id).unwrap();
        assert_eq!(unchanged.escrow_amount, 500);
        assert_eq!(unchanged.settled_at, Some(2));
    }
}
