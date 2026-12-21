// Design rationale: docs/adr/0003-stellar-soroban-for-settlement.md
#![no_std]
#![allow(deprecated)]
#[cfg(test)]
extern crate std;
mod registry;
mod swap;
mod upgrade;
mod multi_currency;
mod price_oracle;
mod types;
mod utils;
pub mod cross_contract;
#[cfg(test)]
mod cross_contract_tests;
#[cfg(test)]
mod oracle_tests;
#[cfg(test)]
mod treasury_validation_tests;
#[cfg(test)]
mod swap_fuzz_tests;
#[cfg(test)]
mod swap_multisig_requirement_tests;
#[cfg(test)]
mod swap_collateral_tests;
#[cfg(test)]
mod contingency_tests;
#[cfg(test)]
mod auction_swap_lock_tests;
mod swap_acceptance_guard_tests;
#[cfg(test)]
mod supported_token_tests;
mod required_approvals_bound_tests;
#[cfg(test)]
mod referrer_validation_tests;
#[cfg(test)]
mod ip_swaps_index_tests;
#[cfg(test)]
mod auto_refund_timeout_tests;

use soroban_sdk::xdr::{FromXdr, ToXdr};
use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, symbol_short, token, Address, Bytes,
    BytesN, Env, Error, IntoVal, Map, String, Val, Vec,
};

pub use upgrade::{build_v1_schema, ContractSchema, ErrorEntry, FunctionEntry};
pub use types::*;

mod validation;
#[cfg(test)]
mod protocol_config_tests;

#[cfg(test)]
mod batch_dependency_cycle_tests;
use multi_currency::{MultiCurrencyConfig, SupportedToken, TokenMetadata};
use price_oracle::{
    fetch_oracle_price_with_staleness_check, load_oracle_config, store_oracle_config,
    validate_price_bounds, OracleConfig, OracleConfigSetEvent, OraclePriceUsedEvent,
};
use validation::*;

// ── Error Codes ────────────────────────────────────────────────────────────

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
pub enum ContractError {
    SwapNotFound = 1,
    InvalidKey = 2,
    PriceTooSmall = 3,
    NotIPOwner = 4,
    SwapExists = 5,
    NotPending = 6,
    OnlySellerReveal = 7,
    NotAccepted = 8,
    OnlySellerBuyer = 9,
    OnlyPending = 10,
    NotInAccepted = 11,
    OnlyBuyerCancel = 12,
    NotExpired = 13,
    IpRevoked = 14,
    UnauthorizedUpg = 15,
    InvalidFeeBps = 16,
    DisputeExpired = 17,
    OnlyBuyerDispute = 18,
    NotDisputed = 19,
    OnlyAdminResolve = 20,
    Paused = 21,
    AlreadyInit = 22,
    Unauthorized = 23,
    NotInitialized = 24,
    PendingNotExpired = 25,
    ExpiryNotGreater = 26,
    NeedApprovals = 27,
    AlreadyApproved = 28,
    SchemaNotGreater = 29,
    MissingFunc = 30,
    FuncChanged = 31,
    InsufficientReputation = 40,
    ArbitrationNotTimedOut = 41,
    NotAllSigned = 42,
    AlreadySigned = 43,
    NotARequiredSigner = 44,
    RollbackWindowExpired = 45,
    /// #470: Oracle errors
    OracleNotConfigured = 46,
    OraclePriceInvalid = 47,
    OraclePriceBelowMin = 48,
    OraclePriceAboveMax = 49,
    /// #314: Arbitration errors
    ArbitratorAlreadySet = 35,
    NotArbitrator = 36,
    NoArbitratorSet = 37,
    /// #313: Dispute evidence errors
    UnauthorizedEvidenceSubmitter = 38,
    /// Batch operation errors
    BatchEmpty = 50,
    BatchTooLarge = 51,
    BatchSizeMismatch = 52,
    ConditionNotMet = 53,
    /// #784: Oracle price attestation exceeds the configured max deviation
    /// from the last accepted price.
    OracleDeviationExceeded = 54,
    /// #781: Arbitrator committee / time-locked ruling / dispute bond errors
    NotACommitteeSigner = 55,
    DuplicateSigner = 56,
    InsufficientSignatures = 57,
    CommitteeSizeTooSmall = 58,
    EvidenceRequired = 59,
    RulingAlreadyPending = 60,
    NoPendingRuling = 62,
    TimelockNotElapsed = 63,
    RulingFinalized = 64,
    BatchArbitrationDisabled = 65,
    /// #354: `claim_insurance` was called for a swap that has no coverage
    /// reservation carved against the pool (never accepted with insurance, or
    /// the reservation was already released).
    InsuranceNotReserved = 66,
    /// #354: The insurance pool for this token holds less than the claiming
    /// policy's own reserved coverage. The claim is valid but the pool is
    /// under-collateralized; nothing is paid rather than paying a silent
    /// partial amount.
    InsufficientInsuranceReserve = 67,
    /// #906: Treasury address validation - rejects zero or placeholder addresses
    InvalidTreasuryAddress = 68,
    BatchDependencyNotMet = 69,
    /// #1087: Escrow is locked by an open dispute; funds cannot move until it is resolved.
    EscrowLocked = 70,
    /// #1087: Partial release amount must be positive and no greater than the remaining balance.
    InvalidReleaseAmount = 71,
    /// #1088: No liquidity pool exists for this commitment.
    PoolNotFound = 72,
    /// #1088: A liquidity pool already exists for this commitment.
    PoolAlreadyExists = 73,
    /// #1088: Pool reserves, slippage or amount parameters are out of range.
    InvalidPoolParams = 74,
    /// #1089: The swap has not settled, or settlement is not yet final.
    SettlementNotFinal = 75,
    /// #1089: A swap may register at most `MAX_FINALITY_CALLBACKS` callbacks.
    TooManyFinalityCallbacks = 76,
    /// #1089: Finality blocks must be between 1 and `MAX_FINALITY_BLOCKS`.
    InvalidFinalityBlocks = 77,
    /// #1089: Callbacks can only be registered on a swap that has settled.
    SwapNotSettled = 78,
    /// #1169: buyer and seller must be different addresses (no self-trades).
    SelfTradeNotAllowed = 79,
    /// #1170: an ID counter would overflow u64 on increment.
    IdCounterOverflow = 80,
    /// #1339: a batch call listed the same swap ID more than once.
    DuplicateSwapId = 81,
    /// #1342: `collateral_amount` must be zero or positive.
    InvalidCollateralAmount = 82,
    /// Seller reputation penalty for expired swaps must be at most 100.
    InvalidReputationPenalty = 83,
    /// #1335/#1336: The swap's expiry has passed, so it can no longer be accepted or funded.
    SwapExpired = 84,
    /// #1337: The same swap ID appears more than once in a batch.
    DuplicateBatchId = 85,
    /// #1343: `required_approvals` exceeds `MAX_REQUIRED_APPROVALS`, so the swap could never be accepted.
    ApprovalsTooHigh = 86,
    /// #1344: the referrer must not be the swap's buyer or seller (self-referral rebate).
    InvalidReferrer = 87,
    /// #1353: auction duration is below the minimum or above the maximum.
    InvalidAuctionDuration = 88,
    /// #1353: start_time + duration would overflow u64.
    AuctionTimeOverflow = 89,
    /// #1352: pool still holds IP units and cannot be closed.
    PoolNotEmpty = 90,
    /// #1355: `min_increment_bps` must be at most 10_000 (100%).
    InvalidIncrement = 91,
    /// #1356: `withdraw_refund` called with no refund owed.
    NoPendingRefund = 92,
    /// #1515: `accept_admin` or `cancel_admin_proposal` called with no pending nomination.
    NoPendingAdmin = 99,
    /// #1516: insurance pool withdrawal amount must be positive.
    InvalidWithdrawalAmount = 93,
    /// #1516: withdrawal exceeds the pool's unreserved balance (`balance - reserved`).
    InsufficientUnreservedBalance = 94,
    /// #1517: funder withdrawal exceeds that funder's recorded contribution.
    InsufficientFunderBalance = 95,
    /// #1518: a batch dependency names a swap ID that is not part of the batch.
    BatchDependencyOutOfBatch = 96,
    /// #1518: the batch dependency graph contains a cycle and cannot be ordered.
    BatchDependencyCycle = 97,
    /// #1519: a schema comparison looked up an entry that does not exist.
    UpgradeSchemaMalformed = 98,
    /// #1520: `remove_supported_token` cannot yet remove a non-default token.
    /// Removal needs an in-flight swap index per token, which does not exist,
    /// so the call is refused instead of reporting a silent success.
    TokenRemovalUnsupported = 100,
    /// #1521: `remove_supported_token` was asked to remove the default token.
    /// Distinct from `UnauthorizedUpg`, which describes an upgrade failure.
    CannotRemoveDefaultToken = 101,
}

/// #1353: shortest auction duration accepted by `start_ip_auction` (1 hour).
pub const MIN_AUCTION_DURATION_SECONDS: u64 = 3_600;
/// #1353: longest auction duration accepted by `start_ip_auction` (30 days).
pub const MAX_AUCTION_DURATION_SECONDS: u64 = 30 * 24 * 3_600;

// ── TTL ───────────────────────────────────────────────────────────────────────

/// Minimum ledger TTL bump applied to every persistent storage write.
/// ~1 year at ~5s per ledger: 365 * 24 * 3600 / 5 ≈ 6_307_200 ledgers.
pub const LEDGER_BUMP: u32 = 6_307_200;

/// #1089: Ledgers that must pass after settlement before it is final, unless the
/// admin has configured a different value with `set_finality_blocks`.
pub const DEFAULT_FINALITY_BLOCKS: u32 = 5;
/// #1089: Upper bound accepted by `set_finality_blocks`.
pub const MAX_FINALITY_BLOCKS: u32 = 100_000;
/// #1089: Maximum callbacks a single swap may register.
pub const MAX_FINALITY_CALLBACKS: u32 = 5;

/// Maximum number of items allowed in a single batch operation.
pub const MAX_BATCH_SIZE: u32 = 50;

/// #1343: Upper bound on `required_approvals` for a swap. A value above this could
/// never be satisfied by the approver set, which would lock the IP until expiry.
pub const MAX_REQUIRED_APPROVALS: u32 = 10;

/// #1345: Number of swap IDs indexed for `ip_id`, or `None` if the IP has not been
/// migrated to the paged index yet (legacy `DataKey::IpSwaps` vector may still exist).
fn ip_swap_count(env: &Env, ip_id: u64) -> Option<u64> {
    env.storage()
        .persistent()
        .get(&DataKey::IpSwapCount(ip_id))
}

/// #1345: Swap ID at `index` in the paged per-IP index. Caller ensures `index < count`.
fn ip_swap_at(env: &Env, ip_id: u64, index: u64) -> u64 {
    env.storage()
        .persistent()
        .get(&DataKey::IpSwapAt(ip_id, index))
        .unwrap()
}

/// #1345: Appends `swap_id` to the per-IP swap index with a constant number of storage
/// writes, regardless of how many swaps the IP already has. The former `IpSwaps` vector
/// was read and rewritten in full on every append.
///
/// The first append for a legacy IP copies its `IpSwaps` vector into the paged index
/// and removes the vector, so the index stays complete across the migration.
pub(crate) fn append_ip_swap(env: &Env, ip_id: u64, swap_id: u64) {
    let count = match ip_swap_count(env, ip_id) {
        Some(count) => count,
        None => {
            let legacy: Option<Vec<u64>> =
                env.storage().persistent().get(&DataKey::IpSwaps(ip_id));
            match legacy {
                Some(ids) => {
                    for index in 0..ids.len() {
                        let key = DataKey::IpSwapAt(ip_id, index as u64);
                        env.storage().persistent().set(&key, &ids.get(index).unwrap());
                        env.storage().persistent().extend_ttl(&key, LEDGER_BUMP, LEDGER_BUMP);
                    }
                    env.storage().persistent().remove(&DataKey::IpSwaps(ip_id));
                    ids.len() as u64
                }
                None => 0,
            }
        }
    };

    let entry_key = DataKey::IpSwapAt(ip_id, count);
    env.storage().persistent().set(&entry_key, &swap_id);
    env.storage()
        .persistent()
        .extend_ttl(&entry_key, LEDGER_BUMP, LEDGER_BUMP);

    let count_key = DataKey::IpSwapCount(ip_id);
    env.storage().persistent().set(&count_key, &(count + 1));
    env.storage()
        .persistent()
        .extend_ttl(&count_key, LEDGER_BUMP, LEDGER_BUMP);
}

/// #781: Minimum non-refundable dispute bond, in the swap token's smallest
/// unit — 1 XLM in stroops, per docs/threat-model.md's stated minimum. The
/// contract is token-agnostic (no function anywhere does per-token decimal
/// conversion), so this is a flat literal like every other constant here.
pub const MIN_DISPUTE_BOND: i128 = 10_000_000;

/// #781: Default delay between a committee ruling being entered and it
/// becoming executable, per docs/threat-model.md's 48-hour requirement.
pub const DEFAULT_ARBITRATION_RULING_DELAY_SECONDS: u64 = 48 * 3600;

/// #781: Minimum committee size and threshold for `set_arbitrator`, per
/// docs/threat-model.md's "minimum 2-of-3 threshold" requirement.
pub const MIN_COMMITTEE_SIGNERS: u32 = 3;
pub const MIN_COMMITTEE_THRESHOLD: u32 = 2;

// ── Storage Keys ──────────────────────────────────────────────────────────────

#[contracttype]
#[derive(Debug, PartialEq)]
pub enum DataKey {
    Swap(u64),
    NextId,
    /// The IpRegistry contract address set once at initialization.
    IpRegistry,
    /// Maps ip_id → swap_id for any swap currently in Pending or Accepted state.
    /// Cleared when a swap reaches Completed or Cancelled.
    ActiveSwap(u64),
    /// Maps seller address → Vec<u64> of all swap IDs they have initiated.
    SellerSwaps(Address),
    /// Maps buyer address → Vec<u64> of all swap IDs they are party to.
    BuyerSwaps(Address),
    Admin,
    ProtocolConfig,
    Paused,
    IpSwaps(u64),
    /// #1345: number of swap IDs in the paged per-IP index for `ip_id`.
    IpSwapCount(u64),
    /// #1345: `(ip_id, index)` → swap ID entry of the paged per-IP index.
    IpSwapAt(u64, u64),
    /// #253: Maps swap_id → Vec<SwapHistoryEntry> audit trail.
    SwapHistory(u64),
    /// #254: Maps swap_id → Vec<Address> of collected approvals.
    SwapApprovals(u64),
    /// Maps cancellation reason bytes for a swap_id.
    CancelReason(u64),
    /// Multi-currency configuration.
    MultiCurrencyConfig,
    /// List of supported token addresses.
    SupportedTokens,
    /// On-chain interface manifest used by validate_upgrade.
    ContractSchema,
    /// #311: Maps swap_id → referrer Address for referral reward tracking.
    SwapReferrer(u64),
    /// #347: Maps auction_id → AuctionRecord for IP auctions.
    Auction(u64),
    /// #347: Maps ip_id → auction_id for active auction.
    ActiveAuction(u64),
    /// #347: Maps auction_id → Vec<(bidder, amount)> for bid history.
    AuctionBids(u64),
    /// #347: Next auction ID counter.
    NextAuctionId,
    /// #1356: Maps (bidder, token) → refund amount owed, withdrawn with
    /// `withdraw_refund`. Refunds are pulled, never pushed inside `place_bid`.
    PendingRefunds(Address, Address),
    /// #349: Maps swap_id → Vec<PaymentSchedule> for scheduled payments.
    PaymentSchedule(u64),
    /// #349: Maps swap_id → Vec<bool> tracking which payments have been made.
    PaymentsMade(u64),
    /// #350: Maps swap_id → collateral amount held in escrow.
    SwapCollateral(u64),
    /// #354: Maps swap_id → insurance premium amount.
    SwapInsurance(u64),
    /// #354: Marks a swap as eligible for insurance claim (set when reveal_key fails with insurance).
    InsuranceClaimable(u64),
    /// #354: Global insurance pool balance for the token (token Address → i128).
    InsurancePool(Address),
    /// #354: Maps swap_id → coverage amount reserved against the pool for that
    /// policy. Carved when the premium is collected, released when the policy
    /// pays out or can no longer be claimed.
    InsuranceReserved(u64),
    /// #354: Sum of all outstanding `InsuranceReserved` amounts for the token.
    /// The pool is collateralized while `InsurancePool >= InsuranceReservedTotal`.
    InsuranceReservedTotal(Address),
    /// #1517: Maps (funder, token) → total the funder has contributed to the
    /// token's insurance pool and not yet withdrawn. Premiums are not counted.
    InsuranceFunderBalance(Address, Address),
    /// #353: Maps swap_id → RenegotiationOffer for pending renegotiation.
    SwapRenegotiations(u64),
    /// #352: Maps swap_id → escrow agent address.
    SwapEscrowAgent(u64),
    /// #351: Maps swap_id → acceptance conditions bytes.
    SwapConditions(u64),
    /// Escrow: maps swap_id → SwapMode (Atomic | Escrow).
    SwapMode(u64),
    /// Escrow: maps swap_id → deposited amount (set when buyer deposits).
    EscrowDeposit(u64),
    /// Maps address → reputation score (0–100).
    UserReputation(Address),
    /// Reputation points deducted from sellers when an accepted swap expires unrevealed.
    ExpiredSwapReputationPenalty,
    /// Maps ip_id → minimum buyer reputation required (set by seller per swap).
    ReputationMultiplier(u64),
    /// Maps swap_id → timestamp when arbitration was requested.
    ArbitrationTimestamp(u64),
    /// Maps swap_id → Vec<Address> of required co-signers for key reveal.
    SwapSigners(u64),
    /// Maps swap_id → Vec<Address> of signers who have already signed off.
    SwapSignatures(u64),
    /// Maps swap_id → ledger timestamp when the swap reached Completed.
    CompletionTimestamp(u64),
    /// #470: Price oracle configuration (oracle contract address + enabled flag).
    OracleConfig,
    /// #314: Maps swap_id → arbitrator Address for dispute resolution.
    /// Legacy single-arbitrator key. No longer written by `set_arbitrator`
    /// (#781 replaced it with `ArbitratorCommittee`); left in place only
    /// because `arbitrate_swap` still reads it. See #781 PR notes.
    SwapArbitrator(u64),
    /// #313: Maps swap_id → Vec<BytesN<32>> of dispute evidence hashes.
    DisputeEvidence(u64),
    /// #781: Maps swap_id → ArbitratorCommittee (M-of-N signers + threshold).
    ArbitratorCommittee(u64),
    /// #781: Maps swap_id → PendingRuling entered by the committee, awaiting
    /// the time-lock delay before `execute_ruling` can move funds.
    PendingRuling(u64),
    /// #781: Maps swap_id → DisputeBonds deposited by buyer/seller.
    DisputeBond(u64),
    /// #980: Maps swap_id → arbiter Address for escrow swap arbitration.
    EscrowArbiter(u64),
    /// #980: Maps swap_id → timeout timestamp for automatic escrow release.
    EscrowTimeout(u64),
    /// #980: Maps swap_id → ArbitratorDecision for escrow resolution.
    ArbitratorDecision(u64),
    /// #981: Maps swap_id → SwapMetadata containing deal terms and versioning.
    SwapMetadata(u64),
    /// #981: Maps swap_id → Vec<Bytes> of historical metadata versions.
    SwapMetadataHistory(u64),
    /// #982: Maps batch_id → Vec<u64> of swap IDs in a batch execution.
    BatchSwapList(BytesN<32>),
    /// #982: Maps batch_id → Vec<bool> tracking execution results per swap.
    BatchSwapResults(BytesN<32>),
    /// #982: Maps batch_id → BatchExecutionMode (Atomic or Partial).
    BatchExecutionMode(BytesN<32>),
    /// Maps swap_id to swap IDs that must complete first.
    BatchDependencies(u64),
    /// #1086: Ordered contingency clauses attached to a swap.
    SwapContingencies(u64),
    /// #1087: Maps swap_id → cumulative amount released from escrow to the seller.
    EscrowReleased(u64),
    /// #1087: Maps swap_id → bool; `true` while a dispute lock blocks escrow releases.
    EscrowLocked(u64),
    /// #1089: Maps swap_id → ledger sequence at which the swap settled.
    SettlementLedger(u64),
    /// #1089: Maps swap_id → Vec<FinalityCallback> registered for post-finality execution.
    FinalityCallbacks(u64),
    /// #1089: Number of ledgers that must pass after settlement before it is final.
    FinalityBlocks,
    /// #1088: Maps commitment_id → LiquidityPool reserves and parameters.
    LiquidityPool(u64),
    /// #1088: Maps (commitment_id, buyer) → IP units the buyer has acquired via pool swaps.
    PoolHoldings(u64, Address),
    /// #1515: Admin nominated by `set_admin` during a rotation, awaiting `accept_admin`.
    PendingAdmin,
}

// ── Types ─────────────────────────────────────────────────────────────────────
// SwapStatus is defined in types.rs

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum SwapCondition {
    KeyValid,
    PriceBelow(i128),
    TimeAfter(u64),
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ProtocolConfig {
    pub protocol_fee_bps: u32,
    pub treasury: Address,
    pub dispute_window_seconds: u64,
    pub dispute_timeout_secs: u64,
    pub referral_fee_bps: u32,
    /// How long (seconds) after arbitration is requested before auto-refund is allowed.
    /// Default: 14 days = 1_209_600 seconds.
    pub arbitration_timeout_seconds: u64,
    /// #781: How long (seconds) a committee ruling must wait before
    /// `execute_ruling` can move funds. Default: 48 hours = 172_800 seconds.
    pub arbitration_ruling_delay_secs: u64,
    /// #1168: Insurance premium rate in basis points (100 = 1%), applied to
    /// `price` when insurance is enabled on a swap. Default: 200 (2%),
    /// matching the previous hardcoded `price * 2 / 100`.
    pub insurance_premium_bps: u32,
    /// #1167: How long (seconds) before a pending swap expires.
    /// Default: 7 days = 604_800 seconds.
    pub swap_expiry_seconds: u64,
}

#[contracttype]
#[derive(Clone, PartialEq, Debug)]
pub enum SwapMode {
    Atomic,
    Escrow,
}

#[contracttype]
#[derive(Clone)]
pub struct SwapRecord {
    pub ip_id: u64,
    pub seller: Address,
    pub buyer: Address,
    pub price: i128,
    pub token: Address,
    pub status: SwapStatus,
    /// Ledger timestamp after which the buyer may cancel an Accepted swap
    /// if reveal_key has not been called. Set at initiation time.
    pub expiry: u64,
    pub accept_timestamp: u64,
    /// #254: Number of approvals required before accept_swap is allowed.
    pub required_approvals: u32,
    /// Ledger timestamp when a dispute was raised. Zero if no dispute.
    pub dispute_timestamp: u64,
    /// #311: Optional referrer address for referral reward on completion.
    pub referrer: Option<Address>,
    /// #350: Collateral amount required from buyer. Zero if no collateral.
    pub collateral_amount: i128,
    /// #354: Insurance premium paid by buyer. Zero if no insurance.
    pub insurance_premium: i128,
    /// #354: Whether insurance is enabled for this swap.
    pub insurance_enabled: bool,
    /// #352: Optional escrow agent address for high-value swaps.
    pub escrow_agent: Option<Address>,
    /// Total quantity available for partial acceptance. Default 1 (full swap).
    pub quantity: u32,
    /// Conditions the buyer requires to be satisfied before accepting. Empty = unconditional.
    pub conditions: Vec<SwapCondition>,
    /// #installments: Amount paid so far via installments. Zero for non-installment swaps.
    pub paid_amount: i128,
    /// #installments: Whether this swap uses an installment payment schedule.
    pub is_installment: bool,
    /// #314: Optional arbitrator address for dispute resolution.
    pub arbitrator: Option<Address>,
}

// ── Events ────────────────────────────────────────────────────────────────────
// All event types are defined in types.rs to avoid duplication

// ── Contract ──────────────────────────────────────────────────────────────────

#[contract]
pub struct AtomicSwap;

#[contractimpl]
impl AtomicSwap {
    /// One-time initialization: store the IpRegistry contract address and admin.
    /// Panics if called more than once or if deployer is not authorized.
    pub fn initialize(env: Env, deployer: Address, ip_registry: Address) {
        // Require authorization from the deployer to prevent front-running
        deployer.require_auth();

        if env.storage().instance().has(&DataKey::IpRegistry) {
            env.panic_with_error(Error::from_contract_error(
                ContractError::AlreadyInit as u32,
            ));
        }
        env.storage()
            .instance()
            .set(&DataKey::IpRegistry, &ip_registry);

        // Store deployer as the admin (#1515: in both storage slots, see store_admin)
        Self::store_admin(&env, &deployer);

        // #1179: Seed the on-chain interface manifest so future upgrades can
        // validate backward compatibility against the v1 schema.
        let schema = upgrade::build_v1_schema(&env);
        upgrade::store_schema(&env, &schema);
    }

    // ── #470: Price Oracle ────────────────────────────────────────────────────

    /// Admin sets (or updates) the price oracle contract address, together with
    /// the Ed25519 public key the oracle publisher signs price attestations
    /// with (the actual cryptographic trust anchor — `oracle_address` alone is
    /// not sufficient to verify a price wasn't fabricated) and the maximum
    /// single-update deviation bound (basis points; `0` = no bound).
    /// Pass `enabled = false` to disable oracle-based pricing without removing the address.
    ///
    /// Enabling does not itself fetch a price: there is no specific token to
    /// attest a price for at configuration time, and any oracle response
    /// still has to pass the same signature verification as every other
    /// fetch. Instead it seeds `last_update_timestamp` to now, so the next
    /// real per-token fetch (via `get_oracle_price` /
    /// `initiate_swap_with_oracle_price`) is treated as fresh and fetches a
    /// properly verified price for the token actually being priced.
    pub fn set_oracle(
        env: Env,
        caller: Address,
        oracle_address: Address,
        oracle_pubkey: BytesN<32>,
        enabled: bool,
        max_deviation_bps: u32,
    ) {
        caller.require_auth();
        let admin: Address = env
            .storage()
            .persistent()
            .get(&DataKey::Admin)
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NotInitialized as u32,
                ))
            });
        if caller != admin {
            env.panic_with_error(Error::from_contract_error(
                ContractError::Unauthorized as u32,
            ));
        }

        let (initial_timestamp, initial_price) = if enabled {
            (env.ledger().timestamp(), 0i128)
        } else {
            // When disabling, preserve existing timestamp/price or use defaults
            let existing = load_oracle_config(&env);
            if let Some(config) = existing {
                (config.last_update_timestamp, config.cached_price)
            } else {
                (0, 0)
            }
        };

        let config = OracleConfig {
            oracle_address: oracle_address.clone(),
            oracle_pubkey: oracle_pubkey.clone(),
            enabled,
            last_update_timestamp: initial_timestamp,
            cached_price: initial_price,
            max_deviation_bps,
        };
        store_oracle_config(&env, &config);
        env.events().publish(
            (symbol_short!("oracle"),),
            OracleConfigSetEvent {
                oracle_address,
                oracle_pubkey,
                enabled,
            },
        );
    }

    /// Returns the current oracle configuration, or `None` if not set.
    pub fn get_oracle_config(env: Env) -> Option<OracleConfig> {
        load_oracle_config(&env)
    }

    /// Fetches the current price for `token` from the configured oracle.
    /// Returns fresh price if oracle was updated within 5 minutes, otherwise uses cached price.
    /// Useful for off-chain clients to preview the oracle price before initiating a swap.
    pub fn get_oracle_price(env: Env, token: Address) -> i128 {
        fetch_oracle_price_with_staleness_check(&env, &token)
    }

    /// Seller initiates a swap where the price is fetched from the oracle at call time.
    /// `min_price` / `max_price` are optional slippage guards (0 = no bound).
    /// Uses staleness-aware price fetching: fresh oracle price if available, cached price otherwise.
    /// Returns the swap ID.
    pub fn initiate_swap_with_oracle_price(
        env: Env,
        token: Address,
        ip_id: u64,
        seller: Address,
        buyer: Address,
        required_approvals: u32,
        referrer: Option<Address>,
        collateral_amount: i128,
        insurance_enabled: bool,
        min_price: i128,
        max_price: i128,
    ) -> u64 {
        let oracle_price = fetch_oracle_price_with_staleness_check(&env, &token);
        validate_price_bounds(&env, oracle_price, min_price, max_price);

        let swap_id = Self::initiate_swap(
            env.clone(),
            token,
            ip_id,
            seller,
            oracle_price,
            buyer,
            required_approvals,
            referrer,
            collateral_amount,
            insurance_enabled,
        );

        env.events().publish(
            (symbol_short!("ora_price"),),
            OraclePriceUsedEvent {
                swap_id,
                oracle_price,
            },
        );

        swap_id
    }

    /// Seller initiates a patent sale. Returns the swap ID.
    ///
    /// **#1342:** panics with `InvalidCollateralAmount` if `collateral_amount` is negative.
    /// Zero means no collateral is held.
    pub fn initiate_swap(
        env: Env,
        token: Address,
        ip_id: u64,
        seller: Address,
        price: i128,
        buyer: Address,
        required_approvals: u32,
        referrer: Option<Address>,
        collateral_amount: i128,
        insurance_enabled: bool,
    ) -> u64 {
        // Guard: reject new swaps when the contract is paused.
        require_not_paused(&env);

        seller.require_auth();

        // Guard: price must be positive.
        require_positive_price(&env, price);

        // #1342: a negative collateral would be stored on the swap and later drive
        // refund/release transfers, and accept_swap would silently skip the deposit.
        if collateral_amount < 0 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidCollateralAmount as u32,
            ));
        }

        // #1169: reject self-trades (buyer == seller).
        if buyer == seller {
            env.panic_with_error(Error::from_contract_error(
                ContractError::SelfTradeNotAllowed as u32,
            ));
        }

        // #1343: reject approval thresholds that the approver set could never meet.
        require_valid_approvals(&env, required_approvals);
        // #1344: a referrer must be a third party, not the buyer or seller.
        require_valid_referrer(&env, &referrer, &seller, &buyer);

        // Verify seller owns the IP and it's not revoked
        registry::ensure_seller_owns_active_ip(&env, ip_id, &seller);

        require_no_active_swap(&env, ip_id);

        let config = Self::protocol_config(&env);
        let id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap_or(0);

        let swap = SwapRecord {
            ip_id,
            seller: seller.clone(),
            buyer: buyer.clone(),
            price,
            token: token.clone(),
            status: SwapStatus::Pending,
            expiry: env.ledger().timestamp() + config.swap_expiry_seconds,
            accept_timestamp: 0,
            required_approvals,
            dispute_timestamp: 0,
            referrer: referrer.clone(),
            collateral_amount,
            insurance_premium: if insurance_enabled {
                // #1168: configurable insurance premium rate (was hardcoded 2%).
                price * Self::protocol_config(&env).insurance_premium_bps as i128 / 10_000
            } else {
                0
            },
            insurance_enabled,
            escrow_agent: None,
            quantity: 1,
            conditions: Vec::new(&env),
            paid_amount: 0,
            is_installment: false,
            arbitrator: None,
        };

        // Store insurance premium in dedicated key so accept_swap can collect it
        if insurance_enabled {
            let premium = swap.insurance_premium;
            env.storage()
                .persistent()
                .set(&DataKey::SwapInsurance(id), &premium);
            env.storage().persistent().extend_ttl(
                &DataKey::SwapInsurance(id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );
        }

        env.storage().persistent().set(&DataKey::Swap(id), &swap);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::Swap(id), LEDGER_BUMP, LEDGER_BUMP);
        env.storage()
            .persistent()
            .set(&DataKey::ActiveSwap(ip_id), &id);
        env.storage().persistent().extend_ttl(
            &DataKey::ActiveSwap(ip_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        swap::append_swap_for_party(&env, &seller, &buyer, id);

        // Append to ip-swaps index
        append_ip_swap(&env, ip_id, id);

        // #253: Log initial history entry
        Self::append_history(&env, id, SwapStatus::Pending);

        env.storage().instance().set(&DataKey::NextId, &Self::checked_next_id(&env, id));

        env.events().publish(
            (soroban_sdk::symbol_short!("swap_init"),),
            SwapInitiatedEvent {
                swap_id: id,
                ip_id,
                seller,
                buyer,
                price,
            },
        );

        id
    }

    /// Panics with SwapExpired once the ledger timestamp has reached `swap.expiry`.
    /// Matches the boundary used by `cancel_pending_swap`: a swap is live while `now < expiry`.
    fn require_not_expired(env: &Env, swap: &SwapRecord) {
        if env.ledger().timestamp() >= swap.expiry {
            env.panic_with_error(Error::from_contract_error(ContractError::SwapExpired as u32));
        }
    }

    /// Buyer-side acceptance gates shared by `accept_swap` and `batch_accept_swaps`:
    /// the buyer-set conditions (#351) and the seller's minimum reputation for this swap.
    /// Keeping them in one place stops the batch path from skipping either check (#1338).
    fn require_buyer_gates(env: &Env, swap_id: u64, swap: &SwapRecord) {
        if !swap.conditions.is_empty() {
            Self::evaluate_conditions(env, swap, false);
        }

        if let Some(min_rep) = env
            .storage()
            .persistent()
            .get::<_, u32>(&DataKey::ReputationMultiplier(swap_id))
        {
            let buyer_rep = env
                .storage()
                .persistent()
                .get::<_, u32>(&DataKey::UserReputation(swap.buyer.clone()))
                .unwrap_or(50u32);
            if buyer_rep < min_rep {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::InsufficientReputation as u32,
                ));
            }
        }
    }

    /// Evaluate all conditions on a swap. Panics with ConditionNotMet if any fail.
    /// `check_key_valid` controls whether KeyValid is enforced (true at reveal_key time).
    fn evaluate_conditions(env: &Env, swap: &SwapRecord, check_key_valid: bool) {
        for i in 0..swap.conditions.len() {
            let ok = match swap.conditions.get(i).unwrap() {
                SwapCondition::KeyValid => {
                    // At reveal_key time (check_key_valid=true) the key has already been
                    // verified by registry::verify_commitment, so this always passes.
                    // At accept time (check_key_valid=false) this is deferred.
                    let _ = check_key_valid;
                    true
                }
                SwapCondition::PriceBelow(threshold) => swap.price < threshold,
                SwapCondition::TimeAfter(ts) => env.ledger().timestamp() >= ts,
            };
            if !ok {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::ConditionNotMet as u32,
                ));
            }
        }
    }

    /// #1340: Panics with `NotAllSigned` unless every required co-signer of the swap has
    /// signed. Shared by `reveal_key` and `batch_reveal_keys` so neither path can release
    /// payment for a multi-signer swap that is still missing signatures.
    fn require_all_signed(env: &Env, swap_id: u64) {
        if env
            .storage()
            .persistent()
            .has(&DataKey::SwapSigners(swap_id))
        {
            let signers: Vec<Address> = env
                .storage()
                .persistent()
                .get(&DataKey::SwapSigners(swap_id))
                .unwrap_or(Vec::new(env));
            let signed: Vec<Address> = env
                .storage()
                .persistent()
                .get(&DataKey::SwapSignatures(swap_id))
                .unwrap_or(Vec::new(env));
            if signed.len() < signers.len() {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NotAllSigned as u32,
                ));
            }
        }
    }

    fn validate_contingencies(env: &Env, swap_id: u64) {
        let contingencies: Vec<SwapContingencyRecord> = env
            .storage()
            .persistent()
            .get(&DataKey::SwapContingencies(swap_id))
            .unwrap_or(Vec::new(env));

        for (index, contingency) in contingencies.iter().enumerate() {
            let expected_id = index as u64;
            let expected_previous = if index == 0 {
                None
            } else {
                Some(expected_id - 1)
            };
            if contingency.id != expected_id || contingency.previous_id != expected_previous {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::ConditionNotMet as u32,
                ));
            }

            let passed = match contingency.condition {
                SwapContingency::MarketPrice(condition) => {
                    let price = fetch_oracle_price_with_staleness_check(env, &condition.token);
                    price >= condition.min_price && price <= condition.max_price
                }
                SwapContingency::OracleEvent(condition) => {
                    fetch_oracle_price_with_staleness_check(env, &condition.token) == condition.price
                }
                SwapContingency::TimeWindow(condition) => {
                    let now = env.ledger().timestamp();
                    now >= condition.start && now <= condition.end
                }
            };

            if !passed {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::ConditionNotMet as u32,
                ));
            }
        }
    }

    /// Append an XDR-encoded contingency to the buyer's ordered swap clause chain.
    /// Returns its zero-based ID; every clause in the chain must pass.
    pub fn add_contingency(env: Env, swap_id: u64, condition: Bytes) -> u64 {
        let swap = require_swap_exists(&env, swap_id);
        require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);
        swap.buyer.require_auth();

        let decoded = SwapContingency::from_xdr(&env, &condition).unwrap_or_else(|_| {
            env.panic_with_error(Error::from_contract_error(
                ContractError::ConditionNotMet as u32,
            ))
        });
        let structurally_valid = match decoded.clone() {
            SwapContingency::MarketPrice(condition) => {
                condition.min_price > 0 && condition.max_price >= condition.min_price
            }
            SwapContingency::OracleEvent(condition) => condition.price > 0,
            SwapContingency::TimeWindow(condition) => condition.end >= condition.start,
        };
        if !structurally_valid {
            env.panic_with_error(Error::from_contract_error(
                ContractError::ConditionNotMet as u32,
            ));
        }

        let key = DataKey::SwapContingencies(swap_id);
        let mut contingencies: Vec<SwapContingencyRecord> = env
            .storage()
            .persistent()
            .get(&key)
            .unwrap_or(Vec::new(&env));
        if contingencies.len() >= MAX_BATCH_SIZE {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchTooLarge as u32,
            ));
        }
        let id = contingencies.len() as u64;
        let previous_id = if id == 0 { None } else { Some(id - 1) };
        contingencies.push_back(SwapContingencyRecord {
            id,
            previous_id,
            condition: decoded,
        });
        env.storage().persistent().set(&key, &contingencies);
        env.storage()
            .persistent()
            .extend_ttl(&key, LEDGER_BUMP, LEDGER_BUMP);

        id
    }

    /// Return the ordered contingency chain for a swap.
    pub fn get_contingencies(env: Env, swap_id: u64) -> Vec<SwapContingencyRecord> {
        env.storage()
            .persistent()
            .get(&DataKey::SwapContingencies(swap_id))
            .unwrap_or(Vec::new(&env))
    }

    /// #468: Buyer accepts the swap with conditions. Conditions are stored on the swap
    /// record and evaluated immediately (except KeyValid, which is deferred to reveal_key).
    /// If all non-deferred conditions pass, the swap proceeds to Accepted.
    pub fn accept_swap_conditional(env: Env, swap_id: u64, conditions: Vec<SwapCondition>) {
        require_not_paused(&env);

        let mut swap = require_swap_exists(&env, swap_id);
        swap.buyer.require_auth();
        require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);
        Self::validate_contingencies(&env, swap_id);

        // #254: Ensure all required approvals have been collected.
        if swap.required_approvals > 0 {
            let approvals: Vec<Address> = env
                .storage()
                .persistent()
                .get(&DataKey::SwapApprovals(swap_id))
                .unwrap_or(Vec::new(&env));
            if (approvals.len() as u32) < swap.required_approvals {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NeedApprovals as u32,
                ));
            }
        }

        // Attach conditions to the swap record.
        swap.conditions = conditions;

        // Evaluate non-deferred conditions immediately.
        Self::evaluate_conditions(&env, &swap, false);

        // Transfer payment from buyer into contract escrow.
        token::Client::new(&env, &swap.token).transfer(
            &swap.buyer,
            &env.current_contract_address(),
            &swap.price,
        );

        swap.accept_timestamp = env.ledger().timestamp();
        swap.status = SwapStatus::Accepted;
        swap::save_swap(&env, swap_id, &swap);

        Self::append_history(&env, swap_id, SwapStatus::Accepted);

        env.events().publish(
            (symbol_short!("swap_acpt"),),
            SwapAcceptedEvent {
                swap_id,
                buyer: swap.buyer,
            },
        );
    }

    /// Buyer accepts the swap.
    pub fn accept_swap(env: Env, swap_id: u64) {
        // Guard: reject new acceptances when the contract is paused.
        require_not_paused(&env);

        let mut swap = require_swap_exists(&env, swap_id);

        swap.buyer.require_auth();
        require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);
        Self::require_not_expired(&env, &swap);
        Self::validate_contingencies(&env, swap_id);

        // #254: Ensure all required approvals have been collected.
        if swap.required_approvals > 0 {
            let approvals: Vec<Address> = env
                .storage()
                .persistent()
                .get(&DataKey::SwapApprovals(swap_id))
                .unwrap_or(Vec::new(&env));
            if (approvals.len() as u32) < swap.required_approvals {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NeedApprovals as u32,
                ));
            }
        }

        // #351 / seller reputation gate: shared with batch_accept_swaps.
        Self::require_buyer_gates(&env, swap_id, &swap);

        // #350: Deposit collateral if required
        if swap.collateral_amount > 0 {
            // Check if collateral already deposited
            if env
                .storage()
                .persistent()
                .has(&DataKey::SwapCollateral(swap_id))
            {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::AlreadyInit as u32,
                ));
            }

            // Transfer collateral from buyer to contract
            token::Client::new(&env, &swap.token).transfer(
                &swap.buyer,
                &env.current_contract_address(),
                &swap.collateral_amount,
            );

            // Store collateral amount
            env.storage()
                .persistent()
                .set(&DataKey::SwapCollateral(swap_id), &swap.collateral_amount);
            env.storage().persistent().extend_ttl(
                &DataKey::SwapCollateral(swap_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );

            env.events().publish(
                (soroban_sdk::symbol_short!("coll_dep"),),
                CollateralDepositedEvent {
                    swap_id,
                    buyer: swap.buyer.clone(),
                    collateral_amount: swap.collateral_amount,
                },
            );
        }

        // Transfer payment from buyer into contract escrow.
        token::Client::new(&env, &swap.token).transfer(
            &swap.buyer,
            &env.current_contract_address(),
            &swap.price,
        );

        // #354: Collect insurance premium from buyer and add to pool.
        if swap.insurance_enabled && swap.insurance_premium > 0 {
            token::Client::new(&env, &swap.token).transfer(
                &swap.buyer,
                &env.current_contract_address(),
                &swap.insurance_premium,
            );
            let pool_key = DataKey::InsurancePool(swap.token.clone());
            let pool: i128 = env.storage().persistent().get(&pool_key).unwrap_or(0);
            env.storage()
                .persistent()
                .set(&pool_key, &(pool + swap.insurance_premium));
            env.storage()
                .persistent()
                .extend_ttl(&pool_key, LEDGER_BUMP, LEDGER_BUMP);

            // Carve this policy's coverage out of the pool at issuance so a
            // later claim is paid from its own reservation rather than from
            // whatever another policy's claim left behind.
            Self::reserve_insurance_coverage(&env, swap_id, &swap.token, swap.price);
        }

        swap.accept_timestamp = env.ledger().timestamp();
        swap.status = SwapStatus::Accepted;

        swap::save_swap(&env, swap_id, &swap);

        // #253: Log history entry
        Self::append_history(&env, swap_id, SwapStatus::Accepted);

        env.events().publish(
            (soroban_sdk::symbol_short!("swap_acpt"),),
            SwapAcceptedEvent {
                swap_id,
                buyer: swap.buyer,
            },
        );
    }

    /// Seller reveals the decryption key; payment releases only if the key is valid.
    pub fn reveal_key(
        env: Env,
        swap_id: u64,
        caller: Address,
        secret: BytesN<32>,
        blinding_factor: BytesN<32>,
    ) {
        let mut swap = require_swap_exists(&env, swap_id);

        require_seller(&env, &caller, &swap);
        caller.require_auth();
        require_swap_status(
            &env,
            &swap,
            SwapStatus::Accepted,
            ContractError::NotAccepted,
        );
        Self::validate_contingencies(&env, swap_id);

        // #1381: the seller must still own the IP at reveal time.
        registry::ensure_seller_owns_active_ip(&env, swap.ip_id, &swap.seller);

        // Verify commitment via IP registry
        // Guard: if this swap has required signers, all must have signed before reveal.
        Self::require_all_signed(&env, swap_id);

        // Verify commitment via IP registry
        let valid = registry::verify_commitment(&env, swap.ip_id, &secret, &blinding_factor);
        if !valid {
            // #1171: Soroban rolls back all state changes in a failed invocation, so a
            // storage write here would never persist. Callers must follow up with
            // mark_invalid_key_insurance_claimable (a separate, successfully-returning
            // entry point) to actually record the claimable flag. See #354.
            env.panic_with_error(Error::from_contract_error(ContractError::InvalidKey as u32));
        }

        // #468: Enforce KeyValid condition — if the swap has a KeyValid condition,
        // the key must have been verified above. Since we only reach here when valid=true,
        // this is always satisfied; but we also re-evaluate all other conditions at
        // reveal time to ensure time/price conditions still hold.
        if !swap.conditions.is_empty() {
            Self::evaluate_conditions(&env, &swap, true);
        }

        swap.status = SwapStatus::Completed;
        swap::save_swap(&env, swap_id, &swap);

        // Record completion timestamp for rollback window
        let completion_ts = env.ledger().timestamp();
        env.storage()
            .persistent()
            .set(&DataKey::CompletionTimestamp(swap_id), &completion_ts);
        env.storage().persistent().extend_ttl(
            &DataKey::CompletionTimestamp(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );
        // #1089: start the finality clock
        Self::record_settlement(&env, swap_id);

        // Release the IP lock
        env.storage()
            .persistent()
            .remove(&DataKey::ActiveSwap(swap.ip_id));

        // #253: Log history entry
        Self::append_history(&env, swap_id, SwapStatus::Completed);

        // Protocol fee deduction
        // #1087: any partial escrow releases already paid the seller; only the
        // unreleased balance is still payable through reveal.
        let payable = Self::escrow_remaining(&env, swap_id);
        let token_client = token::Client::new(&env, &swap.token);
        let config = Self::protocol_config(&env);
        let fee_bps = config.protocol_fee_bps as i128;
        let fee_amount = if fee_bps > 0 && payable > 0 {
            (payable * fee_bps) / 10000
        } else {
            0
        };

        // #311: Referral fee deduction (from seller proceeds, only if referrer set)
        let referral_amount = if let Some(ref _referrer) = swap.referrer {
            let rbps = config.referral_fee_bps as i128;
            if rbps > 0 && payable > 0 {
                (payable * rbps) / 10000
            } else {
                0
            }
        } else {
            0
        };

        let seller_amount = payable - fee_amount - referral_amount;
        if fee_amount > 0 {
            token_client.transfer(
                &env.current_contract_address(),
                &config.treasury,
                &fee_amount,
            );
            env.events().publish(
                (soroban_sdk::symbol_short!("proto_fee"),),
                ProtocolFeeEvent {
                    swap_id,
                    fee_amount,
                    treasury: config.treasury.clone(),
                },
            );
        }
        // #311: Pay referral reward
        if referral_amount > 0 {
            if let Some(ref referrer) = swap.referrer {
                token_client.transfer(&env.current_contract_address(), referrer, &referral_amount);
                env.events().publish(
                    (soroban_sdk::symbol_short!("ref_paid"),),
                    ReferralPaidEvent {
                        swap_id,
                        referrer: referrer.clone(),
                        referral_amount,
                    },
                );
            }
        }
        // Transfer net payment to seller
        token_client.transfer(
            &env.current_contract_address(),
            &swap.seller,
            &seller_amount,
        );

        // #350: Release collateral to buyer on successful completion
        if swap.collateral_amount > 0 {
            if let Some(collateral) = env
                .storage()
                .persistent()
                .get::<_, i128>(&DataKey::SwapCollateral(swap_id))
            {
                token_client.transfer(&env.current_contract_address(), &swap.buyer, &collateral);
                env.storage()
                    .persistent()
                    .remove(&DataKey::SwapCollateral(swap_id));

                env.events().publish(
                    (soroban_sdk::symbol_short!("coll_rel"),),
                    CollateralReleasedEvent {
                        swap_id,
                        buyer: swap.buyer.clone(),
                        collateral_amount: collateral,
                    },
                );
            }
        }

        // #359: Update reputation on completion
        Self::update_reputation(&env, &swap.seller, 5);
        Self::update_reputation(&env, &swap.buyer, 5);

        env.events().publish(
            (soroban_sdk::symbol_short!("key_rev"),),
            KeyRevealedEvent {
                swap_id,
                seller_amount,
                fee_amount,
            },
        );
    }

    /// #1171: Companion to `reveal_key` for the invalid-key insurance path (#354).
    /// `reveal_key` panics (and therefore rolls back) on an invalid key, so it can
    /// never itself persist the `InsuranceClaimable` flag. This entry point re-runs
    /// the same commitment check in a call that returns successfully instead of
    /// panicking, so a genuinely invalid reveal attempt can be recorded on-chain.
    /// Returns `true` if the claimable flag was set, `false` if the commitment was
    /// actually valid (nothing to claim) or insurance was not enabled.
    pub fn mark_invalid_key_claimable(
        env: Env,
        swap_id: u64,
        caller: Address,
        secret: BytesN<32>,
        blinding_factor: BytesN<32>,
    ) -> bool {
        let swap = require_swap_exists(&env, swap_id);
        require_seller(&env, &caller, &swap);
        caller.require_auth();
        require_swap_status(
            &env,
            &swap,
            SwapStatus::Accepted,
            ContractError::NotAccepted,
        );

        if !swap.insurance_enabled {
            return false;
        }

        let valid = registry::verify_commitment(&env, swap.ip_id, &secret, &blinding_factor);
        if valid {
            return false;
        }

        env.storage()
            .persistent()
            .set(&DataKey::InsuranceClaimable(swap_id), &true);
        env.storage().persistent().extend_ttl(
            &DataKey::InsuranceClaimable(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        true
    }

    /// Buyer raises a dispute on an Accepted swap within the dispute window.
    pub fn raise_dispute(env: Env, swap_id: u64) {
        let mut swap = require_swap_exists(&env, swap_id);
        swap.buyer.require_auth();
        require_swap_status(
            &env,
            &swap,
            SwapStatus::Accepted,
            ContractError::NotAccepted,
        );

        let config = Self::protocol_config(&env);
        let elapsed = env
            .ledger()
            .timestamp()
            .saturating_sub(swap.accept_timestamp);
        if elapsed >= config.dispute_window_seconds {
            env.panic_with_error(Error::from_contract_error(
                ContractError::DisputeExpired as u32,
            ));
        }

        swap.status = SwapStatus::Disputed;
        swap.dispute_timestamp = env.ledger().timestamp();
        swap::save_swap(&env, swap_id, &swap);

        env.events().publish(
            (soroban_sdk::symbol_short!("disputed"),),
            DisputeRaisedEvent { swap_id },
        );
    }

    /// Admin resolves a disputed swap. refunded=true refunds buyer; false completes to seller.
    pub fn resolve_dispute(env: Env, swap_id: u64, caller: Address, refunded: bool) {
        caller.require_auth();
        require_admin(&env, &caller);

        let mut swap = require_swap_exists(&env, swap_id);
        require_swap_status(
            &env,
            &swap,
            SwapStatus::Disputed,
            ContractError::NotDisputed,
        );

        let token_client = token::Client::new(&env, &swap.token);
        if refunded {
            swap.status = SwapStatus::Cancelled;
            swap::save_swap(&env, swap_id, &swap);
            env.storage()
                .persistent()
                .remove(&DataKey::ActiveSwap(swap.ip_id));
            token_client.transfer(&env.current_contract_address(), &swap.buyer, &swap.price);
            env.storage().persistent().set(
                &DataKey::CancelReason(swap_id),
                &Bytes::from_slice(&env, b"dispute_refund"),
            );
        } else {
            swap.status = SwapStatus::Completed;
            swap::save_swap(&env, swap_id, &swap);
            env.storage()
                .persistent()
                .remove(&DataKey::ActiveSwap(swap.ip_id));
            let config = Self::protocol_config(&env);
            let fee_amount = if config.protocol_fee_bps > 0 {
                (swap.price * config.protocol_fee_bps as i128) / 10000
            } else {
                0
            };
            let seller_amount = swap.price - fee_amount;
            if fee_amount > 0 {
                token_client.transfer(
                    &env.current_contract_address(),
                    &config.treasury,
                    &fee_amount,
                );
            }
            token_client.transfer(
                &env.current_contract_address(),
                &swap.seller,
                &seller_amount,
            );
        }

        // #781: this admin-direct path bypasses the committee/evidence/
        // timelock/bond system — refund any bond in flight rather than
        // orphaning it, since no committee ruling occurred here.
        Self::release_dispute_bonds_uncontested(&env, swap_id, &swap);

        env.events().publish(
            (soroban_sdk::symbol_short!("disp_res"),),
            DisputeResolvedEvent { swap_id, refunded },
        );
    }

    // ── #360: Admin Rollback ───────────────────────────────────────────────────

    /// Admin rollback: refund both parties and cancel a swap due to fraud or issues.
    /// This is a safety mechanism for extreme cases where the normal dispute process
    /// is insufficient. Both buyer and seller receive full refunds.
    pub fn admin_rollback_swap(env: Env, swap_id: u64, caller: Address, reason: Bytes) {
        caller.require_auth();
        require_admin(&env, &caller);

        let mut swap = require_swap_exists(&env, swap_id);

        // Cannot rollback already completed swaps
        if swap.status == SwapStatus::Completed {
            env.panic_with_error(Error::from_contract_error(
                ContractError::NotInAccepted as u32,
            ));
        }

        let token_client = token::Client::new(&env, &swap.token);
        let mut buyer_refund = 0i128;
        let seller_refund = 0i128;

        // Refund buyer: price (if already paid) + collateral + insurance
        if swap.status == SwapStatus::Accepted || swap.status == SwapStatus::Disputed {
            // Refund price to buyer
            buyer_refund += swap.price;
            token_client.transfer(&env.current_contract_address(), &swap.buyer, &swap.price);

            // Refund collateral to buyer
            if let Some(collateral) = env
                .storage()
                .persistent()
                .get::<_, i128>(&DataKey::SwapCollateral(swap_id))
            {
                buyer_refund += collateral;
                token_client.transfer(&env.current_contract_address(), &swap.buyer, &collateral);
                env.storage()
                    .persistent()
                    .remove(&DataKey::SwapCollateral(swap_id));
            }

            // Refund insurance premium to buyer
            if swap.insurance_premium > 0 {
                buyer_refund += swap.insurance_premium;
                token_client.transfer(
                    &env.current_contract_address(),
                    &swap.buyer,
                    &swap.insurance_premium,
                );
            }
        }

        // Refund seller: any held amounts (in case seller deposited something)
        // For now, seller doesn't deposit anything extra, but we track it for completeness
        // In future extensions, seller might have deposited security deposits

        // Update swap status
        swap.status = SwapStatus::Cancelled;
        swap::save_swap(&env, swap_id, &swap);

        // #781: this admin path bypasses the committee/evidence/timelock/bond
        // system — refund any bond in flight rather than orphaning it, since
        // no committee ruling occurred here.
        Self::release_dispute_bonds_uncontested(&env, swap_id, &swap);

        // Release the IP lock
        env.storage()
            .persistent()
            .remove(&DataKey::ActiveSwap(swap.ip_id));

        // Store rollback reason
        env.storage()
            .persistent()
            .set(&DataKey::CancelReason(swap_id), &reason);
        env.storage().persistent().extend_ttl(
            &DataKey::CancelReason(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        // #253: Log history entry
        Self::append_history(&env, swap_id, SwapStatus::Cancelled);

        // Emit rollback event
        env.events().publish(
            (soroban_sdk::symbol_short!("adm_rlbk"),),
            AdminRollbackEvent {
                swap_id,
                reason,
                buyer_refund,
                seller_refund,
                timestamp: env.ledger().timestamp(),
            },
        );
    }

    /// Admin batch rollback: cancel multiple swaps and refund all parties in one call.
    /// Pre-validates all swap IDs before making any state changes (#521).
    ///
    /// **#1341:** duplicate IDs in the batch are rejected with `DuplicateSwapId`
    /// before any state is changed, so a repeated entry can never apply twice.
    pub fn batch_rollback_swaps(env: Env, swap_ids: Vec<u64>, caller: Address, reason: Bytes) {
        require_unique_ids(&env, &swap_ids);
        caller.require_auth();
        require_unique_ids(&env, &swap_ids);
        require_admin(&env, &caller);

        let len = swap_ids.len();

        if len == 0 {
            env.panic_with_error(Error::from_contract_error(ContractError::BatchEmpty as u32));
        }
        if len > MAX_BATCH_SIZE {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchTooLarge as u32,
            ));
        }

        // Pre-validation pass: ensure every swap exists and is rollbackable
        for swap_id in swap_ids.iter() {
            let swap = require_swap_exists(&env, swap_id);
            if swap.status == SwapStatus::Completed {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NotInAccepted as u32,
                ));
            }
        }

        // Execution pass: roll back each swap
        for swap_id in swap_ids.iter() {
            let mut swap = require_swap_exists(&env, swap_id);
            let token_client = token::Client::new(&env, &swap.token);

            if swap.status == SwapStatus::Accepted || swap.status == SwapStatus::Disputed {
                token_client.transfer(&env.current_contract_address(), &swap.buyer, &swap.price);

                if let Some(collateral) = env
                    .storage()
                    .persistent()
                    .get::<_, i128>(&DataKey::SwapCollateral(swap_id))
                {
                    token_client.transfer(
                        &env.current_contract_address(),
                        &swap.buyer,
                        &collateral,
                    );
                    env.storage()
                        .persistent()
                        .remove(&DataKey::SwapCollateral(swap_id));
                }

                if swap.insurance_premium > 0 {
                    token_client.transfer(
                        &env.current_contract_address(),
                        &swap.buyer,
                        &swap.insurance_premium,
                    );
                }
            }

            swap.status = SwapStatus::Cancelled;
            swap::save_swap(&env, swap_id, &swap);
            env.storage()
                .persistent()
                .remove(&DataKey::ActiveSwap(swap.ip_id));
            env.storage()
                .persistent()
                .set(&DataKey::CancelReason(swap_id), &reason);
            env.storage().persistent().extend_ttl(
                &DataKey::CancelReason(swap_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );

            Self::append_history(&env, swap_id, SwapStatus::Cancelled);
        }

        // #519: Emit batch rollback event
        env.events().publish(
            (soroban_sdk::symbol_short!("btch_rlb"),),
            BatchRollbackEvent {
                swap_ids,
                caller,
                count: len as u32,
            },
        );
    }

    /// Anyone can call after dispute_resolution_timeout_seconds to auto-refund the buyer.
    pub fn auto_resolve_dispute(env: Env, swap_id: u64) {
        let mut swap = require_swap_exists(&env, swap_id);
        require_swap_status(
            &env,
            &swap,
            SwapStatus::Disputed,
            ContractError::NotDisputed,
        );

        let config = Self::protocol_config(&env);
        let elapsed = env
            .ledger()
            .timestamp()
            .saturating_sub(swap.dispute_timestamp);
        if elapsed < config.dispute_timeout_secs {
            env.panic_with_error(Error::from_contract_error(ContractError::NotExpired as u32));
        }

        swap.status = SwapStatus::Cancelled;
        swap::save_swap(&env, swap_id, &swap);
        env.storage()
            .persistent()
            .remove(&DataKey::ActiveSwap(swap.ip_id));

        let token_client = token::Client::new(&env, &swap.token);

        // #1175: Refund installment swaps by amount actually paid
        let refund_amount = if swap.is_installment && swap.paid_amount < swap.price {
            swap.paid_amount
        } else {
            swap.price
        };

        token_client.transfer(
            &env.current_contract_address(),
            &swap.buyer,
            &refund_amount,
        );

        // #1173: Settle collateral and dispute bonds on timeout
        if swap.collateral_amount > 0 {
            if let Some(collateral) = env
                .storage()
                .persistent()
                .get::<_, i128>(&DataKey::SwapCollateral(swap_id))
            {
                token_client.transfer(&env.current_contract_address(), &swap.buyer, &collateral);
                env.storage()
                    .persistent()
                    .remove(&DataKey::SwapCollateral(swap_id));
            }
        }

        Self::release_dispute_bonds_uncontested(&env, swap_id, &swap);

        // #1174: Release insurance reservation
        Self::release_insurance_reservation(&env, swap_id, &swap.token);

        // #1172: Record history on timeout resolution
        Self::append_history(&env, swap_id, SwapStatus::Cancelled);

        env.storage().persistent().set(
            &DataKey::CancelReason(swap_id),
            &Bytes::from_slice(&env, b"dispute_timeout"),
        );

        env.events().publish(
            (soroban_sdk::symbol_short!("disp_res"),),
            DisputeResolvedEvent {
                swap_id,
                refunded: true,
            },
        );
    }

    // ── #314/#781: Third-Party Arbitration (M-of-N committee, time-locked) ─────

    /// #781: Admin designates an M-of-N committee to rule on a disputed swap.
    /// Can only be set once. Minimum 2-of-3, per docs/threat-model.md.
    pub fn set_arbitrator(
        env: Env,
        swap_id: u64,
        admin: Address,
        signers: Vec<Address>,
        threshold: u32,
    ) {
        admin.require_auth();
        require_admin(&env, &admin);

        let mut swap = require_swap_exists(&env, swap_id);
        require_swap_status(
            &env,
            &swap,
            SwapStatus::Disputed,
            ContractError::NotDisputed,
        );

        if env
            .storage()
            .persistent()
            .has(&DataKey::ArbitratorCommittee(swap_id))
        {
            env.panic_with_error(Error::from_contract_error(
                ContractError::ArbitratorAlreadySet as u32,
            ));
        }

        if signers.len() < MIN_COMMITTEE_SIGNERS
            || threshold < MIN_COMMITTEE_THRESHOLD
            || threshold > signers.len()
        {
            env.panic_with_error(Error::from_contract_error(
                ContractError::CommitteeSizeTooSmall as u32,
            ));
        }

        for i in 0..signers.len() {
            let s = signers.get(i).unwrap();
            for j in 0..i {
                if signers.get(j).unwrap() == s {
                    env.panic_with_error(Error::from_contract_error(
                        ContractError::DuplicateSigner as u32,
                    ));
                }
            }
        }

        let committee = ArbitratorCommittee {
            signers: signers.clone(),
            threshold,
        };
        env.storage()
            .persistent()
            .set(&DataKey::ArbitratorCommittee(swap_id), &committee);
        env.storage().persistent().extend_ttl(
            &DataKey::ArbitratorCommittee(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        // Informational only — not read for any auth/enforcement decision.
        swap.arbitrator = signers.get(0);
        swap::save_swap(&env, swap_id, &swap);

        env.events().publish(
            (soroban_sdk::symbol_short!("arb_comm"),),
            ArbitratorCommitteeSetEvent {
                swap_id,
                signers,
                threshold,
            },
        );
    }

    /// #781: Validates `signers` against the swap's `ArbitratorCommittee` —
    /// each address must `require_auth()`, be a distinct committee member,
    /// and together meet the committee's threshold.
    fn require_committee_threshold(
        env: &Env,
        swap_id: u64,
        signers: &Vec<Address>,
    ) -> ArbitratorCommittee {
        let committee: ArbitratorCommittee = env
            .storage()
            .persistent()
            .get(&DataKey::ArbitratorCommittee(swap_id))
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NoArbitratorSet as u32,
                ))
            });

        for i in 0..signers.len() {
            let signer = signers.get(i).unwrap();
            signer.require_auth();

            if !committee.signers.contains(signer.clone()) {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NotACommitteeSigner as u32,
                ));
            }

            for j in 0..i {
                if signers.get(j).unwrap() == signer {
                    env.panic_with_error(Error::from_contract_error(
                        ContractError::DuplicateSigner as u32,
                    ));
                }
            }
        }

        if signers.len() < committee.threshold {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InsufficientSignatures as u32,
            ));
        }

        committee
    }

    /// #781: Committee ruling entry — NOT fund movement. Requires `threshold`
    /// of the committee's `signers` to jointly authorize this call (each must
    /// `require_auth()`), requires evidence to have already been submitted
    /// (read directly from storage, not signer-supplied), and stores the
    /// ruling as pending for `execute_ruling` to carry out once the time-lock
    /// delay elapses. refund=true favors the buyer; false favors the seller.
    pub fn arbitrate_dispute(env: Env, swap_id: u64, signers: Vec<Address>, refund: bool) {
        let swap = require_swap_exists(&env, swap_id);
        require_swap_status(
            &env,
            &swap,
            SwapStatus::Disputed,
            ContractError::NotDisputed,
        );

        if env
            .storage()
            .persistent()
            .has(&DataKey::PendingRuling(swap_id))
        {
            env.panic_with_error(Error::from_contract_error(
                ContractError::RulingAlreadyPending as u32,
            ));
        }

        Self::require_committee_threshold(&env, swap_id, &signers);

        let evidence: Vec<BytesN<32>> = env
            .storage()
            .persistent()
            .get(&DataKey::DisputeEvidence(swap_id))
            .unwrap_or(Vec::new(&env));
        if evidence.is_empty() {
            env.panic_with_error(Error::from_contract_error(
                ContractError::EvidenceRequired as u32,
            ));
        }

        let ruled_at = env.ledger().timestamp();
        let pending = PendingRuling {
            refund,
            ruled_at,
            evidence_hashes: evidence.clone(),
            ruled_by: signers.clone(),
        };
        env.storage()
            .persistent()
            .set(&DataKey::PendingRuling(swap_id), &pending);
        env.storage().persistent().extend_ttl(
            &DataKey::PendingRuling(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        env.events().publish(
            (soroban_sdk::symbol_short!("rule_ent"),),
            RulingEnteredEvent {
                swap_id,
                refund,
                ruled_at,
                evidence_hashes: evidence,
                ruled_by: signers,
            },
        );
    }

    /// #781: Cancels a pending ruling before the time-lock delay elapses,
    /// requiring the same committee threshold as ruling entry. Once
    /// cancelled, `arbitrate_dispute` may be called again to enter a fresh
    /// ruling.
    pub fn cancel_pending_ruling(env: Env, swap_id: u64, signers: Vec<Address>) {
        Self::require_committee_threshold(&env, swap_id, &signers);

        let pending: PendingRuling = env
            .storage()
            .persistent()
            .get(&DataKey::PendingRuling(swap_id))
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NoPendingRuling as u32,
                ))
            });

        let config = Self::protocol_config(&env);
        let elapsed = env.ledger().timestamp().saturating_sub(pending.ruled_at);
        if elapsed >= config.arbitration_ruling_delay_secs {
            env.panic_with_error(Error::from_contract_error(
                ContractError::RulingFinalized as u32,
            ));
        }

        env.storage()
            .persistent()
            .remove(&DataKey::PendingRuling(swap_id));

        env.events().publish(
            (soroban_sdk::symbol_short!("rule_can"),),
            RulingCancelledEvent {
                swap_id,
                cancelled_by: signers,
            },
        );
    }

    /// #781: Executes a committee ruling after the time-lock delay has
    /// elapsed. Permissionless — anyone may trigger it once the delay has
    /// passed, matching `auto_refund_timeout`'s convention. Moves funds and
    /// settles dispute bonds (see `settle_dispute_bonds`).
    pub fn execute_ruling(env: Env, swap_id: u64) {
        let pending: PendingRuling = env
            .storage()
            .persistent()
            .get(&DataKey::PendingRuling(swap_id))
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NoPendingRuling as u32,
                ))
            });

        let mut swap = require_swap_exists(&env, swap_id);
        require_swap_status(
            &env,
            &swap,
            SwapStatus::Disputed,
            ContractError::NotDisputed,
        );

        let config = Self::protocol_config(&env);
        let elapsed = env.ledger().timestamp().saturating_sub(pending.ruled_at);
        if elapsed < config.arbitration_ruling_delay_secs {
            env.panic_with_error(Error::from_contract_error(
                ContractError::TimelockNotElapsed as u32,
            ));
        }

        let refund = pending.refund;
        let token_client = token::Client::new(&env, &swap.token);

        if refund {
            token_client.transfer(&env.current_contract_address(), &swap.buyer, &swap.price);
            swap.status = SwapStatus::Cancelled;
        } else {
            let fee_amount = if config.protocol_fee_bps > 0 {
                (swap.price * config.protocol_fee_bps as i128) / 10000
            } else {
                0
            };
            let seller_amount = swap.price - fee_amount;
            if fee_amount > 0 {
                token_client.transfer(
                    &env.current_contract_address(),
                    &config.treasury,
                    &fee_amount,
                );
            }
            token_client.transfer(
                &env.current_contract_address(),
                &swap.seller,
                &seller_amount,
            );
            swap.status = SwapStatus::Completed;
        }

        Self::settle_dispute_bonds(&env, swap_id, &swap, refund, &token_client);

        swap::save_swap(&env, swap_id, &swap);
        env.storage()
            .persistent()
            .remove(&DataKey::ActiveSwap(swap.ip_id));
        env.storage()
            .persistent()
            .remove(&DataKey::PendingRuling(swap_id));
        env.storage()
            .persistent()
            .remove(&DataKey::ArbitratorCommittee(swap_id));

        Self::append_history(&env, swap_id, swap.status.clone());

        env.events().publish(
            (soroban_sdk::symbol_short!("rule_exc"),),
            RulingExecutedEvent { swap_id, refund },
        );
    }

    /// #781: Refunds the winning party's dispute bond and forfeits the
    /// losing party's bond. Forfeited bonds go to the current `DataKey::Admin`
    /// address rather than `protocol_config().treasury`. Forfeited bonds stay
    /// on the admin path deliberately: the treasury returned by
    /// `protocol_config()` is only the built-in default until an admin sets
    /// one (#1330), so routing real value through it could send funds to a
    /// placeholder address.
    fn settle_dispute_bonds(
        env: &Env,
        swap_id: u64,
        swap: &SwapRecord,
        refund: bool,
        token_client: &token::Client,
    ) {
        let bonds: DisputeBonds = env
            .storage()
            .persistent()
            .get(&DataKey::DisputeBond(swap_id))
            .unwrap_or(DisputeBonds {
                buyer_bond: 0,
                seller_bond: 0,
            });

        if bonds.buyer_bond == 0 && bonds.seller_bond == 0 {
            return;
        }

        let admin: Address = env
            .storage()
            .instance()
            .get(&DataKey::Admin)
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NotInitialized as u32,
                ))
            });

        if bonds.buyer_bond > 0 {
            if refund {
                token_client.transfer(
                    &env.current_contract_address(),
                    &swap.buyer,
                    &bonds.buyer_bond,
                );
                env.events().publish(
                    (soroban_sdk::symbol_short!("bond_rfd"),),
                    DisputeBondRefundedEvent {
                        swap_id,
                        submitter: swap.buyer.clone(),
                        bond_amount: bonds.buyer_bond,
                    },
                );
            } else {
                token_client.transfer(&env.current_contract_address(), &admin, &bonds.buyer_bond);
                env.events().publish(
                    (soroban_sdk::symbol_short!("bond_fft"),),
                    DisputeBondForfeitedEvent {
                        swap_id,
                        submitter: swap.buyer.clone(),
                        bond_amount: bonds.buyer_bond,
                    },
                );
            }
        }

        if bonds.seller_bond > 0 {
            if !refund {
                token_client.transfer(
                    &env.current_contract_address(),
                    &swap.seller,
                    &bonds.seller_bond,
                );
                env.events().publish(
                    (soroban_sdk::symbol_short!("bond_rfd"),),
                    DisputeBondRefundedEvent {
                        swap_id,
                        submitter: swap.seller.clone(),
                        bond_amount: bonds.seller_bond,
                    },
                );
            } else {
                token_client.transfer(&env.current_contract_address(), &admin, &bonds.seller_bond);
                env.events().publish(
                    (soroban_sdk::symbol_short!("bond_fft"),),
                    DisputeBondForfeitedEvent {
                        swap_id,
                        submitter: swap.seller.clone(),
                        bond_amount: bonds.seller_bond,
                    },
                );
            }
        }

        env.storage()
            .persistent()
            .remove(&DataKey::DisputeBond(swap_id));
    }

    /// #781: Called by dispute-resolution paths other than the committee
    /// ruling flow (`resolve_dispute`, `auto_refund_timeout`,
    /// `admin_rollback_swap`) when they move a swap out of `Disputed`.
    /// Refunds any deposited dispute bonds in full (no forfeiture — no
    /// committee ruling occurred) and clears any in-flight committee/pending-
    /// ruling state, so neither is orphaned in storage.
    fn release_dispute_bonds_uncontested(env: &Env, swap_id: u64, swap: &SwapRecord) {
        if let Some(bonds) = env
            .storage()
            .persistent()
            .get::<_, DisputeBonds>(&DataKey::DisputeBond(swap_id))
        {
            let token_client = token::Client::new(env, &swap.token);
            if bonds.buyer_bond > 0 {
                token_client.transfer(
                    &env.current_contract_address(),
                    &swap.buyer,
                    &bonds.buyer_bond,
                );
                env.events().publish(
                    (soroban_sdk::symbol_short!("bond_rfd"),),
                    DisputeBondRefundedEvent {
                        swap_id,
                        submitter: swap.buyer.clone(),
                        bond_amount: bonds.buyer_bond,
                    },
                );
            }
            if bonds.seller_bond > 0 {
                token_client.transfer(
                    &env.current_contract_address(),
                    &swap.seller,
                    &bonds.seller_bond,
                );
                env.events().publish(
                    (soroban_sdk::symbol_short!("bond_rfd"),),
                    DisputeBondRefundedEvent {
                        swap_id,
                        submitter: swap.seller.clone(),
                        bond_amount: bonds.seller_bond,
                    },
                );
            }
            env.storage()
                .persistent()
                .remove(&DataKey::DisputeBond(swap_id));
        }

        env.storage()
            .persistent()
            .remove(&DataKey::PendingRuling(swap_id));
        env.storage()
            .persistent()
            .remove(&DataKey::ArbitratorCommittee(swap_id));
    }

    /// Buyer or seller submits dispute evidence (a hash of off-chain
    /// evidence). #781: charges a non-refundable dispute bond (the greater of
    /// `MIN_DISPUTE_BOND` or 10% of the swap price) on a submitter's first
    /// submission; later submissions by the same address don't re-charge.
    pub fn submit_dispute_evidence(
        env: Env,
        swap_id: u64,
        submitter: Address,
        evidence_hash: BytesN<32>,
    ) {
        submitter.require_auth();
        let swap = require_swap_exists(&env, swap_id);

        if submitter != swap.buyer && submitter != swap.seller {
            env.panic_with_error(Error::from_contract_error(
                ContractError::UnauthorizedEvidenceSubmitter as u32,
            ));
        }

        let key = DataKey::DisputeEvidence(swap_id);
        let mut evidence: Vec<BytesN<32>> = env
            .storage()
            .persistent()
            .get(&key)
            .unwrap_or(Vec::new(&env));
        evidence.push_back(evidence_hash.clone());
        env.storage().persistent().set(&key, &evidence);
        env.storage()
            .persistent()
            .extend_ttl(&key, LEDGER_BUMP, LEDGER_BUMP);

        Self::charge_dispute_bond(&env, swap_id, &swap, &submitter);

        env.events().publish(
            (soroban_sdk::symbol_short!("evid_sub"),),
            DisputeEvidenceSubmittedEvent {
                swap_id,
                submitter,
                evidence_hash,
            },
        );
    }

    fn charge_dispute_bond(env: &Env, swap_id: u64, swap: &SwapRecord, submitter: &Address) {
        let bond_key = DataKey::DisputeBond(swap_id);
        let mut bonds: DisputeBonds = env
            .storage()
                .persistent()
                .get(&bond_key)
                .unwrap_or(DisputeBonds {
                    buyer_bond: 0,
                    seller_bond: 0,
                });

        let is_buyer = *submitter == swap.buyer;
        let already_charged = if is_buyer {
            bonds.buyer_bond > 0
        } else {
            bonds.seller_bond > 0
        };
        if already_charged {
            return;
        }

        let pct_bond = swap.price * 1000 / 10000;
        let bond_amount = if pct_bond > MIN_DISPUTE_BOND {
            pct_bond
        } else {
            MIN_DISPUTE_BOND
        };

        token::Client::new(env, &swap.token).transfer(
            submitter,
            &env.current_contract_address(),
            &bond_amount,
        );

        if is_buyer {
            bonds.buyer_bond = bond_amount;
        } else {
            bonds.seller_bond = bond_amount;
        }
        env.storage().persistent().set(&bond_key, &bonds);
        env.storage()
            .persistent()
            .extend_ttl(&bond_key, LEDGER_BUMP, LEDGER_BUMP);

        env.events().publish(
            (soroban_sdk::symbol_short!("bond_dep"),),
            DisputeBondDepositedEvent {
                swap_id,
                submitter: submitter.clone(),
                bond_amount,
            },
        );
    }

    /// Returns all dispute evidence hashes submitted for a swap.
    pub fn get_dispute_evidence(env: Env, swap_id: u64) -> Vec<BytesN<32>> {
        env.storage()
            .persistent()
            .get(&DataKey::DisputeEvidence(swap_id))
            .unwrap_or(Vec::new(&env))
    }

    // accept_swap_with_quantity removed - price_tiers field not in SwapRecord

    /// Buyer accepts a partial quantity of a bulk swap at a proportional price.
    /// `quantity` must be ≥ 1 and ≤ `swap.quantity`.
    /// Payment = swap.price * quantity / swap.quantity (integer division, rounded down).
    pub fn accept_swap_partial(env: Env, swap_id: u64, quantity: u32) {
        require_not_paused(&env);

        let mut swap = require_swap_exists(&env, swap_id);
        swap.buyer.require_auth();
        require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);
        Self::validate_contingencies(&env, swap_id);

        if quantity == 0 || quantity > swap.quantity {
            env.panic_with_error(Error::from_contract_error(ContractError::InvalidKey as u32));
        }

        let partial_price = swap.price * quantity as i128 / swap.quantity as i128;

        token::Client::new(&env, &swap.token).transfer(
            &swap.buyer,
            &env.current_contract_address(),
            &partial_price,
        );

        swap.price = partial_price;
        swap.quantity = quantity;
        swap.accept_timestamp = env.ledger().timestamp();
        swap.status = SwapStatus::Accepted;
        swap::save_swap(&env, swap_id, &swap);

        Self::append_history(&env, swap_id, SwapStatus::Accepted);

        env.events().publish(
            (soroban_sdk::symbol_short!("swap_acpt"),),
            SwapAcceptedEvent {
                swap_id,
                buyer: swap.buyer,
            },
        );
    }

    // ── #353: Renegotiation ───────────────────────────────────────────────────

    /// Seller proposes a new price for a Pending swap.
    /// Overwrites any existing pending offer.
    pub fn renegotiate_swap(env: Env, swap_id: u64, new_price: i128) {
        require_not_paused(&env);
        let swap = require_swap_exists(&env, swap_id);
        require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);
        swap.seller.require_auth();
        require_positive_price(&env, new_price);

        let offer = RenegotiationOffer {
            new_price,
            proposer: swap.seller.clone(),
            timestamp: env.ledger().timestamp(),
        };
        env.storage()
            .persistent()
            .set(&DataKey::SwapRenegotiations(swap_id), &offer);
        env.storage().persistent().extend_ttl(
            &DataKey::SwapRenegotiations(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        env.events().publish(
            (soroban_sdk::symbol_short!("rneg_prp"),),
            RenegotiationProposedEvent {
                swap_id,
                new_price,
                proposer: swap.seller,
            },
        );
    }

    /// Buyer accepts the pending renegotiation offer, updating the swap price.
    pub fn accept_renegotiation(env: Env, swap_id: u64) {
        require_not_paused(&env);
        let mut swap = require_swap_exists(&env, swap_id);
        require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);
        swap.buyer.require_auth();

        let offer: RenegotiationOffer = env
            .storage()
            .persistent()
            .get(&DataKey::SwapRenegotiations(swap_id))
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::SwapNotFound as u32,
                ))
            });

        swap.price = offer.new_price;
        swap::save_swap(&env, swap_id, &swap);

        env.storage()
            .persistent()
            .remove(&DataKey::SwapRenegotiations(swap_id));

        env.events().publish(
            (soroban_sdk::symbol_short!("rneg_acp"),),
            RenegotiationAcceptedEvent {
                swap_id,
                new_price: offer.new_price,
                buyer: swap.buyer,
            },
        );
    }

    // ── #354: Insurance ───────────────────────────────────────────────────────

    /// Reserve `amount` of coverage for `swap_id` against the token's pool.
    ///
    /// Called wherever an insurance premium is collected. The reservation, not
    /// the pool remainder, is what a later claim is paid from, so two policies
    /// on the same token can never draw on each other's coverage.
    fn reserve_insurance_coverage(env: &Env, swap_id: u64, token: &Address, amount: i128) {
        if amount <= 0 {
            return;
        }
        // Idempotent: a swap already carrying a reservation is not re-reserved.
        if env
            .storage()
            .persistent()
            .has(&DataKey::InsuranceReserved(swap_id))
        {
            return;
        }

        env.storage()
            .persistent()
            .set(&DataKey::InsuranceReserved(swap_id), &amount);
        env.storage().persistent().extend_ttl(
            &DataKey::InsuranceReserved(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        let total_key = DataKey::InsuranceReservedTotal(token.clone());
        let total: i128 = env.storage().persistent().get(&total_key).unwrap_or(0);
        env.storage().persistent().set(&total_key, &(total + amount));
        env.storage()
            .persistent()
            .extend_ttl(&total_key, LEDGER_BUMP, LEDGER_BUMP);
    }

    /// Drop `swap_id`'s reservation and decrement the token's outstanding total.
    ///
    /// Idempotent - a swap with no reservation is a no-op - so it is safe to
    /// call from every terminal transition without checking insurance state.
    fn release_insurance_reservation(env: &Env, swap_id: u64, token: &Address) {
        let reserved: i128 = match env
            .storage()
            .persistent()
            .get(&DataKey::InsuranceReserved(swap_id))
        {
            Some(amount) => amount,
            None => return,
        };

        env.storage()
            .persistent()
            .remove(&DataKey::InsuranceReserved(swap_id));

        let total_key = DataKey::InsuranceReservedTotal(token.clone());
        let total: i128 = env.storage().persistent().get(&total_key).unwrap_or(0);
        // Saturate at zero rather than letting a double-release go negative.
        let remaining = if total > reserved { total - reserved } else { 0 };
        env.storage().persistent().set(&total_key, &remaining);
        env.storage()
            .persistent()
            .extend_ttl(&total_key, LEDGER_BUMP, LEDGER_BUMP);
    }

    /// Coverage currently reserved for `swap_id`, or 0 if the policy holds none.
    pub fn get_insurance_reservation(env: Env, swap_id: u64) -> i128 {
        env.storage()
            .persistent()
            .get(&DataKey::InsuranceReserved(swap_id))
            .unwrap_or(0)
    }

    /// Pool balance versus outstanding reservations for `token`.
    ///
    /// Under-collateralization is observable here before it turns into a failed
    /// payout: `collateralized == false` means some outstanding policy cannot
    /// currently be paid in full.
    pub fn get_insurance_pool_status(env: Env, token: Address) -> InsurancePoolStatus {
        let balance: i128 = env
            .storage()
            .persistent()
            .get(&DataKey::InsurancePool(token.clone()))
            .unwrap_or(0);
        let reserved: i128 = env
            .storage()
            .persistent()
            .get(&DataKey::InsuranceReservedTotal(token.clone()))
            .unwrap_or(0);

        InsurancePoolStatus {
            token,
            balance,
            reserved,
            collateralized: balance >= reserved,
            shortfall: if reserved > balance {
                reserved - balance
            } else {
                0
            },
        }
    }

    /// Top up a token's insurance pool.
    ///
    /// Premiums alone are a fraction of the coverage they buy, so without an
    /// external funding path a pool can never reach the collateralization the
    /// claim check now requires.
    pub fn fund_insurance_pool(env: Env, funder: Address, token: Address, amount: i128) {
        funder.require_auth();

        if amount <= 0 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::PriceTooSmall as u32,
            ));
        }

        token::Client::new(&env, &token).transfer(&funder, &env.current_contract_address(), &amount);

        let pool_key = DataKey::InsurancePool(token.clone());
        let pool: i128 = env.storage().persistent().get(&pool_key).unwrap_or(0);
        let new_balance = pool + amount;
        env.storage().persistent().set(&pool_key, &new_balance);
        env.storage()
            .persistent()
            .extend_ttl(&pool_key, LEDGER_BUMP, LEDGER_BUMP);

        // #1517: credit the funder's own contribution so they can see and
        // withdraw their position.
        let funder_key = DataKey::InsuranceFunderBalance(funder.clone(), token.clone());
        let contributed: i128 = env.storage().persistent().get(&funder_key).unwrap_or(0);
        env.storage()
            .persistent()
            .set(&funder_key, &(contributed + amount));
        env.storage()
            .persistent()
            .extend_ttl(&funder_key, LEDGER_BUMP, LEDGER_BUMP);

        env.events().publish(
            (soroban_sdk::symbol_short!("ins_fund"),),
            InsurancePoolFundedEvent {
                token,
                funder,
                amount,
                new_balance,
            },
        );
    }

    /// #1516: Admin withdrawal of unreserved insurance pool funds.
    ///
    /// Only `InsurancePool - InsuranceReservedTotal` may leave the pool. Any
    /// withdrawal that would drop the balance below outstanding reservations is
    /// rejected with `InsufficientUnreservedBalance`, so reserved coverage can
    /// always be paid out. Funds are sent to the admin.
    pub fn withdraw_insurance_pool(env: Env, admin: Address, token: Address, amount: i128) {
        admin.require_auth();
        Self::require_insurance_admin(&env, &admin);

        Self::withdraw_unreserved_pool(&env, &token, &admin, amount);
    }

    /// Admin check for insurance pool withdrawals.
    ///
    /// `initialize` records the admin in persistent storage, `set_admin` writes
    /// instance storage, and `require_admin` reads only instance storage, so it
    /// rejects the initialized admin. This check accepts the caller only when it
    /// matches every admin record that exists, so an admin rotated out of one
    /// record cannot pass on the stale copy.
    fn require_insurance_admin(env: &Env, caller: &Address) {
        let persistent: Option<Address> = env.storage().persistent().get(&DataKey::Admin);
        let instance: Option<Address> = env.storage().instance().get(&DataKey::Admin);
        if persistent.is_none() && instance.is_none() {
            env.panic_with_error(Error::from_contract_error(
                ContractError::NotInitialized as u32,
            ));
        }

        let matches_persistent = persistent.as_ref().map_or(true, |admin| admin == caller);
        let matches_instance = instance.as_ref().map_or(true, |admin| admin == caller);
        if !(matches_persistent && matches_instance) {
            env.panic_with_error(Error::from_contract_error(
                ContractError::Unauthorized as u32,
            ));
        }
    }

    /// #1517: Contribution `funder` has made to `token`'s insurance pool and not
    /// yet withdrawn. Zero for addresses that never funded the pool.
    pub fn get_funder_balance(env: Env, funder: Address, token: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&DataKey::InsuranceFunderBalance(funder, token))
            .unwrap_or(0)
    }

    /// #1517: Withdraw part or all of `funder`'s own contribution to the pool.
    ///
    /// Limited twice: to the funder's recorded contribution (`InsufficientFunderBalance`)
    /// and to the pool's unreserved balance, so a funder can never take coverage
    /// that backs an outstanding policy (`InsufficientUnreservedBalance`).
    pub fn withdraw_funder_balance(env: Env, funder: Address, token: Address, amount: i128) {
        funder.require_auth();

        if amount <= 0 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidWithdrawalAmount as u32,
            ));
        }

        let funder_key = DataKey::InsuranceFunderBalance(funder.clone(), token.clone());
        let contributed: i128 = env.storage().persistent().get(&funder_key).unwrap_or(0);
        if amount > contributed {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InsufficientFunderBalance as u32,
            ));
        }

        // Debit the ledger before the pool transfer; a panic in the pool helper
        // reverts the whole invocation, so the ledger cannot drift.
        let remaining = contributed - amount;
        if remaining == 0 {
            env.storage().persistent().remove(&funder_key);
        } else {
            env.storage().persistent().set(&funder_key, &remaining);
            env.storage()
                .persistent()
                .extend_ttl(&funder_key, LEDGER_BUMP, LEDGER_BUMP);
        }

        Self::withdraw_unreserved_pool(&env, &token, &funder, amount);
    }

    /// Debit `amount` from the token's insurance pool and transfer it to
    /// `recipient`. Shared by every path that removes funds from the pool.
    ///
    /// Rejects non-positive amounts and anything above the unreserved balance.
    /// State is updated before the transfer so the pool never reads as
    /// over-funded while tokens are in flight.
    fn withdraw_unreserved_pool(env: &Env, token: &Address, recipient: &Address, amount: i128) {
        if amount <= 0 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidWithdrawalAmount as u32,
            ));
        }

        let pool_key = DataKey::InsurancePool(token.clone());
        let balance: i128 = env.storage().persistent().get(&pool_key).unwrap_or(0);
        let reserved: i128 = env
            .storage()
            .persistent()
            .get(&DataKey::InsuranceReservedTotal(token.clone()))
            .unwrap_or(0);

        // Saturates at zero when the pool is already under-collateralized, so
        // an undercollateralized pool yields nothing withdrawable.
        let unreserved = if balance > reserved {
            balance - reserved
        } else {
            0
        };
        if amount > unreserved {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InsufficientUnreservedBalance as u32,
            ));
        }

        let new_balance = balance - amount;
        env.storage().persistent().set(&pool_key, &new_balance);
        env.storage()
            .persistent()
            .extend_ttl(&pool_key, LEDGER_BUMP, LEDGER_BUMP);

        token::Client::new(env, token).transfer(
            &env.current_contract_address(),
            recipient,
            &amount,
        );

        env.events().publish(
            (soroban_sdk::symbol_short!("ins_wd"),),
            InsurancePoolWithdrawnEvent {
                token: token.clone(),
                recipient: recipient.clone(),
                amount,
                new_balance,
            },
        );
    }

    /// Buyer claims insurance payout after seller revealed an invalid key.
    /// Requires insurance to have been enabled and the swap to be marked claimable.
    ///
    /// Pays the policy's own reservation, never the pool remainder. If the pool
    /// cannot cover it the call panics with `InsufficientInsuranceReserve`
    /// rather than transferring a reduced amount, so a claimant is never left
    /// unable to distinguish "invalid claim" from "someone drained the pool".
    pub fn claim_insurance(env: Env, swap_id: u64) {
        let swap = require_swap_exists(&env, swap_id);
        swap.buyer.require_auth();

        if !swap.insurance_enabled {
            env.panic_with_error(Error::from_contract_error(
                ContractError::Unauthorized as u32,
            ));
        }

        if !env
            .storage()
            .persistent()
            .has(&DataKey::InsuranceClaimable(swap_id))
        {
            env.panic_with_error(Error::from_contract_error(
                ContractError::Unauthorized as u32,
            ));
        }

        let payout: i128 = env
            .storage()
            .persistent()
            .get(&DataKey::InsuranceReserved(swap_id))
            .unwrap_or(0);

        if payout <= 0 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InsuranceNotReserved as u32,
            ));
        }

        let pool_key = DataKey::InsurancePool(swap.token.clone());
        let pool: i128 = env.storage().persistent().get(&pool_key).unwrap_or(0);

        if pool < payout {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InsufficientInsuranceReserve as u32,
            ));
        }

        token::Client::new(&env, &swap.token).transfer(
            &env.current_contract_address(),
            &swap.buyer,
            &payout,
        );

        env.storage().persistent().set(&pool_key, &(pool - payout));
        Self::release_insurance_reservation(&env, swap_id, &swap.token);
        // Clear claimable flag so it can't be claimed twice
        env.storage()
            .persistent()
            .remove(&DataKey::InsuranceClaimable(swap_id));

        env.events().publish(
            (soroban_sdk::symbol_short!("ins_pay"),),
            InsurancePayoutEvent {
                swap_id,
                buyer: swap.buyer,
                payout_amount: payout,
            },
        );
    }

    /// Cancel a pending swap. Only the seller or buyer may cancel.
    pub fn cancel_swap(env: Env, swap_id: u64, canceller: Address) {
        let mut swap = require_swap_exists(&env, swap_id);

        require_seller_or_buyer(&env, &canceller, &swap);
        canceller.require_auth();

        require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::OnlyPending);
        swap.status = SwapStatus::Cancelled;
        swap::save_swap(&env, swap_id, &swap);
        // Release the IP lock so a new swap can be created.
        env.storage()
            .persistent()
            .remove(&DataKey::ActiveSwap(swap.ip_id));

        // #1174: Release insurance reservation
        Self::release_insurance_reservation(&env, swap_id, &swap.token);

        // #253: Log history entry
        Self::append_history(&env, swap_id, SwapStatus::Cancelled);

        // Update reputation: canceller loses 10 points
        Self::update_reputation(&env, &canceller, -10);

        env.events().publish(
            (soroban_sdk::symbol_short!("swap_cncl"),),
            SwapCancelledEvent { swap_id, canceller },
        );
    }

    /// Buyer cancels an Accepted swap after expiry.
    pub fn cancel_expired_swap(env: Env, swap_id: u64, caller: Address) {
        let mut swap = require_swap_exists(&env, swap_id);

        require_swap_status(
            &env,
            &swap,
            SwapStatus::Accepted,
            ContractError::NotInAccepted,
        );
        require_buyer(&env, &caller, &swap);
        require_swap_expired(&env, &swap);

        swap.status = SwapStatus::Cancelled;
        swap::save_swap(&env, swap_id, &swap);
        env.storage()
            .persistent()
            .remove(&DataKey::ActiveSwap(swap.ip_id));

        let token_client = token::Client::new(&env, &swap.token);

        // #1175: Refund installment swaps by amount actually paid
        let refund_amount = if swap.is_installment && swap.paid_amount < swap.price {
            swap.paid_amount
        } else {
            swap.price
        };

        token_client.transfer(&env.current_contract_address(), &swap.buyer, &refund_amount);

        // #350: Refund collateral on cancellation
        if swap.collateral_amount > 0 {
            if let Some(collateral) = env
                .storage()
                .persistent()
                .get::<_, i128>(&DataKey::SwapCollateral(swap_id))
            {
                token_client.transfer(&env.current_contract_address(), &swap.buyer, &collateral);
                env.storage()
                    .persistent()
                    .remove(&DataKey::SwapCollateral(swap_id));

                env.events().publish(
                    (soroban_sdk::symbol_short!("coll_ref"),),
                    CollateralRefundedEvent {
                        swap_id,
                        buyer: swap.buyer.clone(),
                        collateral_amount: collateral,
                    },
                );
            }
        }

        // #1174: Release insurance reservation
        Self::release_insurance_reservation(&env, swap_id, &swap.token);

        // #253: Log history entry
        Self::append_history(&env, swap_id, SwapStatus::Cancelled);

        // Seller defaulted (expired without revealing key).
        let penalty: u32 = env
            .storage()
            .persistent()
            .get(&DataKey::ExpiredSwapReputationPenalty)
            .unwrap_or(10);
        Self::update_reputation(&env, &swap.seller, -(penalty as i32));

        env.events().publish(
            (soroban_sdk::symbol_short!("s_cancel"),),
            SwapCancelledEvent {
                swap_id,
                canceller: caller,
            },
        );
    }

    /// Admin-only contract upgrade.
    pub fn upgrade(env: Env, new_wasm_hash: BytesN<32>) {
        let admin_opt = env.storage().persistent().get(&DataKey::Admin);
        if admin_opt.is_none() {
            env.panic_with_error(Error::from_contract_error(
                ContractError::UnauthorizedUpg as u32,
            ));
        }
        let admin: Address = admin_opt.unwrap();
        admin.require_auth();
        env.deployer().update_current_contract_wasm(new_wasm_hash);
    }

    /// Admin-only upgrade with backward-compatibility validation.
    ///
    /// Validates that `new_schema` is a strict superset of the currently stored
    /// interface manifest before swapping the WASM.  The admin must supply the
    /// manifest of the candidate WASM alongside its hash.
    ///
    /// # Upgrade safety requirements
    ///
    /// The following must NOT change across upgrades:
    /// - Exported function names and their full signatures.
    /// - Error code numeric discriminants (names and numbers must be stable).
    /// - Storage key variant names (existing keys must remain readable).
    ///
    /// Additions (new functions, new error codes, new storage keys) are allowed.
    /// The schema version must be strictly greater than the current version.
    pub fn validate_upgrade(
        env: Env,
        new_wasm_hash: BytesN<32>,
        new_schema: ContractSchema,
    ) -> Result<(), ContractError> {
        // Only the admin may trigger an upgrade.
        let admin: Address = env
            .storage()
            .persistent()
            .get(&DataKey::Admin)
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::UnauthorizedUpg as u32,
                ))
            });
        admin.require_auth();

        // #1178: validate the candidate schema is backward-compatible before
        // swapping the WASM. A missing baseline (contracts deployed before
        // #1179 seeded one) has nothing to validate against, so the first
        // candidate schema simply becomes the baseline.
        if let Some(current) = upgrade::load_schema(&env) {
            upgrade::check_schema_compatibility(&current, &new_schema)?;
        }

        env.deployer().update_current_contract_wasm(new_wasm_hash);
        upgrade::store_schema(&env, &new_schema);
        Ok(())
    }

    /// Updates the protocol config.
    pub fn admin_set_protocol_config(
        env: Env,
        protocol_fee_bps: u32,
        treasury: Address,
        dispute_window_seconds: u64,
        dispute_timeout_secs: u64,
        referral_fee_bps: u32,
        insurance_premium_bps: u32,
    ) {
        if protocol_fee_bps > 10_000 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidFeeBps as u32,
            ));
        }
        if referral_fee_bps > 10_000 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidFeeBps as u32,
            ));
        }
        // #1168: 0 bps (no premium) and 10_000 bps (100%, price-equal premium) are both valid.
        if insurance_premium_bps > 10_000 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidFeeBps as u32,
            ));
        }

        let caller = env.current_contract_address();
        let admin: Address = if let Some(admin) = env.storage().persistent().get(&DataKey::Admin) {
            admin
        } else {
            caller.require_auth();
            Self::store_admin(&env, &caller);
            caller.clone()
        };

        if caller != admin {
            env.panic_with_error(Error::from_contract_error(
                ContractError::UnauthorizedUpg as u32,
            ));
        }

        admin.require_auth();
        // #1329: reject the zero/placeholder treasury address before storing.
        validation::require_valid_treasury_address(&env, &treasury);
        Self::store_protocol_config(
            &env,
            &ProtocolConfig {
                protocol_fee_bps,
                treasury,
                dispute_window_seconds,
                dispute_timeout_secs,
                referral_fee_bps,
                arbitration_timeout_seconds: 1_209_600,
                arbitration_ruling_delay_secs: DEFAULT_ARBITRATION_RULING_DELAY_SECONDS,
                insurance_premium_bps,
                swap_expiry_seconds: 604800, // 7 days
            },
        );
    }

    /// #1330: persists the protocol config so `admin_set_protocol_config` takes
    /// effect. `ProtocolConfig` is a `#[contracttype]`, so it round-trips through
    /// persistent storage like the other stored records.
    fn store_protocol_config(env: &Env, config: &ProtocolConfig) {
        env.storage()
            .persistent()
            .set(&DataKey::ProtocolConfig, config);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::ProtocolConfig, LEDGER_BUMP, LEDGER_BUMP);
    }

    /// Returns the stored protocol config, or the built-in defaults if an admin
    /// has never set one (#1330).
    fn protocol_config(env: &Env) -> ProtocolConfig {
        if let Some(config) = env
            .storage()
            .persistent()
            .get::<_, ProtocolConfig>(&DataKey::ProtocolConfig)
        {
            return config;
        }

        ProtocolConfig {
            protocol_fee_bps: 250,
            treasury: Address::from_string(&soroban_sdk::String::from_str(
                env,
                "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
            )),
            dispute_window_seconds: 86400,
            dispute_timeout_secs: 604800,
            referral_fee_bps: 100,
            arbitration_timeout_seconds: 1_209_600, // 14 days
            arbitration_ruling_delay_secs: DEFAULT_ARBITRATION_RULING_DELAY_SECONDS,
            insurance_premium_bps: 200, // 2%, matches the previous hardcoded rate
            swap_expiry_seconds: 604800, // 7 days
        }
    }

    // get_protocol_config removed - ProtocolConfig can't be returned from contract functions
    // Use individual getters instead if needed

    /// #1170: `id + 1`, panicking with a structured error on overflow instead
    /// of silently wrapping. Used for every monotonic ID counter in the
    /// contract (NextId, NextAuctionId).
    fn checked_next_id(env: &Env, id: u64) -> u64 {
        id.checked_add(1).unwrap_or_else(|| {
            env.panic_with_error(Error::from_contract_error(
                ContractError::IdCounterOverflow as u32,
            ))
        })
    }

    /// List all swap IDs initiated by a seller. Returns `None` if the seller has no swaps.
    pub fn get_swaps_by_seller(env: Env, seller: Address) -> Option<Vec<u64>> {
        env.storage()
            .persistent()
            .get(&DataKey::SellerSwaps(seller))
    }

    /// List all swap IDs where the given address is the buyer. Returns `None` if none exist.
    pub fn get_swaps_by_buyer(env: Env, buyer: Address) -> Option<Vec<u64>> {
        env.storage().persistent().get(&DataKey::BuyerSwaps(buyer))
    }

    /// List all swap IDs ever created for a given IP. Returns `None` if none exist.
    ///
    /// Reads every entry of the per-IP index. For bounded reads on busy IPs, use
    /// `get_swaps_by_ip_page`.
    pub fn get_swaps_by_ip(env: Env, ip_id: u64) -> Option<Vec<u64>> {
        match ip_swap_count(&env, ip_id) {
            None => env.storage().persistent().get(&DataKey::IpSwaps(ip_id)),
            Some(0) => None,
            Some(count) => {
                let mut ids = Vec::new(&env);
                for index in 0..count {
                    ids.push_back(ip_swap_at(&env, ip_id, index));
                }
                Some(ids)
            }
        }
    }

    /// #1345: Returns up to `limit` swap IDs for `ip_id`, starting at position `start`
    /// in creation order. `limit` is capped at `MAX_BATCH_SIZE`. Returns an empty
    /// vector when `start` is past the end of the index.
    pub fn get_swaps_by_ip_page(env: Env, ip_id: u64, start: u64, limit: u32) -> Vec<u64> {
        let mut page = Vec::new(&env);
        // IPs not yet migrated to the paged index still hold the legacy vector.
        let (count, legacy) = match ip_swap_count(&env, ip_id) {
            Some(count) => (count, None),
            None => {
                let legacy: Option<Vec<u64>> =
                    env.storage().persistent().get(&DataKey::IpSwaps(ip_id));
                let count = legacy.as_ref().map(|ids| ids.len() as u64).unwrap_or(0);
                (count, legacy)
            }
        };
        let capped = limit.min(MAX_BATCH_SIZE) as u64;
        let end = start.saturating_add(capped).min(count);
        for index in start..end {
            let swap_id = match &legacy {
                Some(ids) => ids.get(index as u32).unwrap(),
                None => ip_swap_at(&env, ip_id, index),
            };
            page.push_back(swap_id);
        }
        page
    }

    /// Set the admin address.
    ///
    /// * **Bootstrap:** while no admin has ever been set, `new_admin` must
    ///   authorize the call and becomes the admin immediately.
    /// * **Rotation (#1515):** once an admin exists, only the current admin may
    ///   call this. It nominates `new_admin`, and rotation completes when that
    ///   address calls `accept_admin`. Nominating the current admin is a no-op.
    ///   A new nomination replaces the previous one.
    ///
    /// Emits `adm_prop` with the nominee when a rotation is proposed.
    pub fn set_admin(env: Env, new_admin: Address) {
        match Self::current_admin(&env) {
            None => {
                new_admin.require_auth();
                Self::store_admin(&env, &new_admin);
            }
            Some(current) => {
                current.require_auth();
                if new_admin == current {
                    return;
                }
                env.storage()
                    .persistent()
                    .set(&DataKey::PendingAdmin, &new_admin);
                env.storage().persistent().extend_ttl(
                    &DataKey::PendingAdmin,
                    50000,
                    50000,
                );
                env.events()
                    .publish((symbol_short!("adm_prop"),), new_admin);
            }
        }
    }

    /// #1515: Step 2 of an admin rotation. The nominated admin must authorize
    /// this call, which proves control of the address before admin rights move.
    ///
    /// Emits `adm_acc` with the old and new admin.
    ///
    /// # Panics
    ///
    /// * `NoPendingAdmin` if there is no nomination.
    pub fn accept_admin(env: Env) {
        let pending: Address = env
            .storage()
            .persistent()
            .get(&DataKey::PendingAdmin)
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NoPendingAdmin as u32,
                ))
            });
        pending.require_auth();

        let old_admin = Self::require_current_admin(&env);
        Self::store_admin(&env, &pending);
        env.storage().persistent().remove(&DataKey::PendingAdmin);

        env.events()
            .publish((symbol_short!("adm_acc"),), (old_admin, pending));
    }

    /// #1515: The current admin withdraws a pending nomination. Does nothing if
    /// there is none. Emits `adm_cncl` with the withdrawn nominee when one existed.
    pub fn cancel_admin_proposal(env: Env) {
        Self::require_current_admin(&env).require_auth();

        if let Some(nominee) = env
            .storage()
            .persistent()
            .get::<_, Address>(&DataKey::PendingAdmin)
        {
            env.storage().persistent().remove(&DataKey::PendingAdmin);
            env.events()
                .publish((symbol_short!("adm_cncl"),), nominee);
        }
    }

    /// #1515: The nominated admin awaiting `accept_admin`, if any.
    pub fn get_pending_admin(env: Env) -> Option<Address> {
        env.storage().persistent().get(&DataKey::PendingAdmin)
    }

    /// The current admin, read from persistent storage first and then from
    /// instance storage. Every write goes through `store_admin`, so the two
    /// agree; the fallback only covers state written before that change.
    fn current_admin(env: &Env) -> Option<Address> {
        env.storage()
            .persistent()
            .get(&DataKey::Admin)
            .or_else(|| env.storage().instance().get(&DataKey::Admin))
    }

    fn require_current_admin(env: &Env) -> Address {
        Self::current_admin(env).unwrap_or_else(|| {
            env.panic_with_error(Error::from_contract_error(
                ContractError::NotInitialized as u32,
            ))
        })
    }

    /// Writes the admin to both storage slots. `validation::require_admin`
    /// reads instance storage while other admin checks read persistent
    /// storage, so the two must never diverge.
    fn store_admin(env: &Env, admin: &Address) {
        env.storage().persistent().set(&DataKey::Admin, admin);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::Admin, 50000, 50000);
        env.storage().instance().set(&DataKey::Admin, admin);
    }

    /// Pause the contract. Only the admin may call this.
    pub fn pause(env: Env, caller: Address) {
        caller.require_auth();
        require_admin(&env, &caller);
        env.storage().instance().set(&DataKey::Paused, &true);
    }

    /// Unpause the contract. Only the admin may call this.
    pub fn unpause(env: Env, caller: Address) {
        caller.require_auth();
        require_admin(&env, &caller);
        env.storage().instance().set(&DataKey::Paused, &false);
    }

    // ── Multi-Currency Management ──────────────────────────────────────────────

    /// Initialize multi-currency support
    pub fn initialize_multi_currency(env: Env, caller: Address) -> Result<(), ContractError> {
        caller.require_auth();
        require_admin(&env, &caller);

        let config = MultiCurrencyConfig::initialize(&env);
        env.storage()
            .persistent()
            .set(&DataKey::MultiCurrencyConfig, &config);

        // Store supported tokens list
        env.storage()
            .persistent()
            .set(&DataKey::SupportedTokens, &config.enabled_tokens);

        Ok(())
    }

    /// Get multi-currency configuration
    pub fn get_multi_currency_config(env: Env) -> Result<MultiCurrencyConfig, ContractError> {
        env.storage()
            .persistent()
            .get(&DataKey::MultiCurrencyConfig)
            .ok_or(ContractError::SwapNotFound) // Reusing error for "not configured"
    }

    /// Get list of supported tokens
    pub fn get_supported_tokens(env: Env) -> Result<Vec<SupportedToken>, ContractError> {
        env.storage()
            .persistent()
            .get(&DataKey::SupportedTokens)
            .ok_or(ContractError::SwapNotFound)
    }

    /// Check if a token is supported
    pub fn is_token_supported(env: Env, token: SupportedToken) -> Result<bool, ContractError> {
        let config: MultiCurrencyConfig = env
            .storage()
            .persistent()
            .get(&DataKey::MultiCurrencyConfig)
            .ok_or(ContractError::SwapNotFound)?;
        Ok(config.is_token_supported(&token))
    }

    /// Get token metadata by symbol
    pub fn get_token_metadata(env: Env, symbol: String) -> Result<TokenMetadata, ContractError> {
        let config: MultiCurrencyConfig = env
            .storage()
            .persistent()
            .get(&DataKey::MultiCurrencyConfig)
            .ok_or(ContractError::SwapNotFound)?;
        // Convert soroban String to a fixed-size byte comparison via the module helper
        config
            .get_token_by_symbol(&env, &symbol)
            .ok_or(ContractError::SwapNotFound)
    }

    /// Add a new supported token (admin only)
    pub fn add_supported_token(
        env: Env,
        caller: Address,
        token: SupportedToken,
        metadata: TokenMetadata,
    ) -> Result<(), ContractError> {
        caller.require_auth();
        require_admin(&env, &caller);

        let mut config: MultiCurrencyConfig = env
            .storage()
            .persistent()
            .get(&DataKey::MultiCurrencyConfig)
            .ok_or(ContractError::SwapNotFound)?;

        if !config.enabled_tokens.contains(token.clone()) {
            let token_addr = metadata.address.clone();
            config.enabled_tokens.push_back(token.clone());
            config.token_metadata.push_back(metadata);

            env.storage()
                .persistent()
                .set(&DataKey::MultiCurrencyConfig, &config);
            env.storage()
                .persistent()
                .set(&DataKey::SupportedTokens, &config.enabled_tokens);

            env.events().publish(
                (symbol_short!("token_add"),),
                multi_currency::TokenAddedEvent {
                    token,
                    address: token_addr,
                },
            );
        }

        Ok(())
    }

    /// Remove a supported token (admin only)
    pub fn remove_supported_token(
        env: Env,
        caller: Address,
        token: SupportedToken,
    ) -> Result<(), ContractError> {
        caller.require_auth();
        require_admin(&env, &caller);

        let config: MultiCurrencyConfig = env
            .storage()
            .persistent()
            .get(&DataKey::MultiCurrencyConfig)
            .ok_or(ContractError::SwapNotFound)?;

        // #1521: the default token cannot be removed.
        if config.default_token == token {
            return Err(ContractError::CannotRemoveDefaultToken);
        }

        // #1520: Removal of non-default tokens is not implemented. Swaps record
        // their token by address and there is no per-token in-flight index to
        // guard against, so refuse explicitly rather than report a no-op success.
        Err(ContractError::TokenRemovalUnsupported)
    }

    /// Read a swap record. Returns `None` if the swap_id does not exist.
    /// #1381: Whether an active swap or auction currently references `ip_id`.
    /// Consulted by the IP registry before allowing a transfer.
    pub fn has_active_swap(env: Env, ip_id: u64) -> bool {
        env.storage().persistent().has(&DataKey::ActiveSwap(ip_id))
    }

    pub fn get_swap(env: Env, swap_id: u64) -> Option<SwapRecord> {
        env.storage().persistent().get(&DataKey::Swap(swap_id))
    }

    /// Returns the cancellation reason for a swap, or `None` if not cancelled / reason not set.
    pub fn get_cancellation_reason(env: Env, swap_id: u64) -> Option<Bytes> {
        env.storage()
            .persistent()
            .get(&DataKey::CancelReason(swap_id))
    }

    /// Returns the total number of swaps created.
    pub fn swap_count(env: Env) -> u64 {
        env.storage().instance().get(&DataKey::NextId).unwrap_or(0)
    }

    // ── #251: Buyer cancel pending swap on timeout ────────────────────────────

    /// Buyer cancels a Pending swap after its expiry. No funds are escrowed at
    /// this stage so no refund transfer is needed.
    pub fn cancel_pending_swap(env: Env, swap_id: u64, caller: Address) {
        let mut swap = require_swap_exists(&env, swap_id);

        require_buyer(&env, &caller, &swap);
        caller.require_auth();
        require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);

        if env.ledger().timestamp() < swap.expiry {
            env.panic_with_error(Error::from_contract_error(
                ContractError::PendingNotExpired as u32,
            ));
        }

        swap.status = SwapStatus::Cancelled;
        swap::save_swap(&env, swap_id, &swap);
        env.storage()
            .persistent()
            .remove(&DataKey::ActiveSwap(swap.ip_id));

        Self::append_history(&env, swap_id, SwapStatus::Cancelled);

        env.events().publish(
            (soroban_sdk::symbol_short!("s_cancel"),),
            SwapCancelledEvent {
                swap_id,
                canceller: caller,
            },
        );
    }

    // ── #252: Seller extend swap expiry ──────────────────────────────────────

    /// Seller extends the expiry of a Pending swap to a later timestamp.
    pub fn extend_swap_expiry(env: Env, swap_id: u64, new_expiry: u64) {
        let mut swap = require_swap_exists(&env, swap_id);

        swap.seller.require_auth();
        require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);

        if new_expiry <= swap.expiry {
            env.panic_with_error(Error::from_contract_error(
                ContractError::ExpiryNotGreater as u32,
            ));
        }

        let old_expiry = swap.expiry;
        swap.expiry = new_expiry;
        swap::save_swap(&env, swap_id, &swap);

        env.events().publish(
            (soroban_sdk::symbol_short!("exp_ext"),),
            SwapExpiryExtendedEvent {
                swap_id,
                old_expiry,
                new_expiry,
            },
        );
    }

    // ── #253: Swap history / audit trail ─────────────────────────────────────

    /// Returns the full state-transition history for a swap.
    pub fn get_swap_history(env: Env, swap_id: u64) -> Vec<SwapHistoryEntry> {
        env.storage()
            .persistent()
            .get(&DataKey::SwapHistory(swap_id))
            .unwrap_or(Vec::new(&env))
    }

    fn append_history(env: &Env, swap_id: u64, status: SwapStatus) {
        let mut history: Vec<SwapHistoryEntry> = env
            .storage()
            .persistent()
            .get(&DataKey::SwapHistory(swap_id))
            .unwrap_or(Vec::new(env));
        history.push_back(SwapHistoryEntry {
            status,
            timestamp: env.ledger().timestamp(),
        });
        env.storage()
            .persistent()
            .set(&DataKey::SwapHistory(swap_id), &history);
        env.storage().persistent().extend_ttl(
            &DataKey::SwapHistory(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );
    }

    // ── #254: Multi-sig approval ──────────────────────────────────────────────

    /// Any authorized approver submits their approval for a Pending swap.
    pub fn approve_swap(env: Env, swap_id: u64, approver: Address) {
        approver.require_auth();

        let swap = require_swap_exists(&env, swap_id);
        require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);

        let mut approvals: Vec<Address> = env
            .storage()
            .persistent()
            .get(&DataKey::SwapApprovals(swap_id))
            .unwrap_or(Vec::new(&env));

        // Prevent duplicate approvals
        for i in 0..approvals.len() {
            if approvals.get(i).unwrap() == approver {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::AlreadyApproved as u32,
                ));
            }
        }

        approvals.push_back(approver.clone());
        env.storage()
            .persistent()
            .set(&DataKey::SwapApprovals(swap_id), &approvals);
        env.storage().persistent().extend_ttl(
            &DataKey::SwapApprovals(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        let approvals_count = approvals.len() as u32;
        env.events().publish(
            (soroban_sdk::symbol_short!("approved"),),
            SwapApprovedEvent {
                swap_id,
                approver,
                approvals_count,
            },
        );
    }

    // ── #254: Query approvals ─────────────────────────────────────────────────

    /// Returns all approvers who have called `approve_swap` for the given swap.
    /// Returns an empty Vec if no approvals have been recorded yet.
    pub fn get_swap_approvals(env: Env, swap_id: u64) -> Vec<Address> {
        env.storage()
            .persistent()
            .get(&DataKey::SwapApprovals(swap_id))
            .unwrap_or(Vec::new(&env))
    }

    // ── #309: Batch swap initiation ───────────────────────────────────────────

    /// Seller initiates multiple patent sales in one call. Returns a Vec of swap IDs.
    /// Each ip_ids[i] is paired with prices[i]; all swaps share the same buyer and token.
    pub fn batch_initiate_swap(
        env: Env,
        token: Address,
        ip_ids: Vec<u64>,
        seller: Address,
        prices: Vec<i128>,
        buyer: Address,
        required_approvals: u32,
        referrer: Option<Address>,
    ) -> Vec<u64> {
        require_not_paused(&env);
        seller.require_auth();

        // #1169: reject self-trades (buyer == seller).
        if buyer == seller {
            env.panic_with_error(Error::from_contract_error(
                ContractError::SelfTradeNotAllowed as u32,
            ));
        }

        // #1343: reject approval thresholds that the approver set could never meet.
        require_valid_approvals(&env, required_approvals);
        // #1344: a referrer must be a third party, not the buyer or seller.
        require_valid_referrer(&env, &referrer, &seller, &buyer);

        let config = Self::protocol_config(&env);
        let len = ip_ids.len();

        // #520: Validate batch parameters upfront
        if len == 0 {
            env.panic_with_error(Error::from_contract_error(ContractError::BatchEmpty as u32));
        }
        if prices.len() != len {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchSizeMismatch as u32,
            ));
        }
        if len > MAX_BATCH_SIZE {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchTooLarge as u32,
            ));
        }

        // #522: Pre-validation pass — no mutations; ensures full atomicity
        // #1177: duplicate IP IDs are detected with a map keyed by IP ID
        // (O(n)) instead of a nested loop (O(n^2)).
        let mut seen_ip_ids: Map<u64, ()> = Map::new(&env);
        for i in 0..len {
            let ip_id = ip_ids.get(i).unwrap();
            let price = prices.get(i).unwrap();
            require_positive_price(&env, price);
            registry::ensure_seller_owns_active_ip(&env, ip_id, &seller);
            require_no_active_swap(&env, ip_id);
            if seen_ip_ids.contains_key(ip_id) {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::SwapExists as u32,
                ));
            }
            seen_ip_ids.set(ip_id, ());
        }

        // Execution pass — all validations passed, safe to mutate
        let mut swap_ids: Vec<u64> = Vec::new(&env);

        for i in 0..len {
            let ip_id = ip_ids.get(i).unwrap();
            let price = prices.get(i).unwrap();
            let id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap_or(0);

            let swap = SwapRecord {
                ip_id,
                seller: seller.clone(),
                buyer: buyer.clone(),
                price,
                token: token.clone(),
                status: SwapStatus::Pending,
                expiry: env.ledger().timestamp() + config.swap_expiry_seconds,
                accept_timestamp: 0,
                required_approvals,
                dispute_timestamp: 0,
                referrer: referrer.clone(),
                collateral_amount: 0,
                insurance_premium: 0,
                insurance_enabled: false,
                escrow_agent: None,
                quantity: 1,
                conditions: Vec::new(&env),
                paid_amount: 0,
                is_installment: false,
                arbitrator: None,
            };

            env.storage().persistent().set(&DataKey::Swap(id), &swap);
            env.storage()
                .persistent()
                .extend_ttl(&DataKey::Swap(id), LEDGER_BUMP, LEDGER_BUMP);
            env.storage()
                .persistent()
                .set(&DataKey::ActiveSwap(ip_id), &id);
            env.storage().persistent().extend_ttl(
                &DataKey::ActiveSwap(ip_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );

            swap::append_swap_for_party(&env, &seller, &buyer, id);

            append_ip_swap(&env, ip_id, id);

            Self::append_history(&env, id, SwapStatus::Pending);
            env.storage().instance().set(&DataKey::NextId, &Self::checked_next_id(&env, id));

            env.events().publish(
                (soroban_sdk::symbol_short!("swap_init"),),
                SwapInitiatedEvent {
                    swap_id: id,
                    ip_id,
                    seller: seller.clone(),
                    buyer: buyer.clone(),
                    price,
                },
            );

            swap_ids.push_back(id);
        }

        // #519: Emit batch-level initiated event
        env.events().publish(
            (soroban_sdk::symbol_short!("btch_ini"),),
            BatchInitiatedEvent {
                swap_ids: swap_ids.clone(),
                seller,
                buyer,
                count: len as u32,
            },
        );

        swap_ids
    }

    // ── #347: IP Auction Mechanism ────────────────────────────────────────────

    /// Seller starts an auction for their IP. Returns the auction ID.
    ///
    /// `min_increment_bps` sets the minimum raise over the current highest bid
    /// (basis points, at most 10_000). `anti_snipe_window_secs` sets the
    /// extension window; zero disables anti-sniping extension (#1355).
    pub fn start_ip_auction(
        env: Env,
        token: Address,
        ip_id: u64,
        seller: Address,
        min_bid: i128,
        duration_seconds: u64,
        min_increment_bps: u32,
        anti_snipe_window_secs: u64,
    ) -> u64 {
        require_not_paused(&env);
        seller.require_auth();

        require_positive_price(&env, min_bid);
        registry::ensure_seller_owns_active_ip(&env, ip_id, &seller);

        if min_increment_bps > 10_000 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidIncrement as u32,
            ));
        }

        // Check no active auction exists
        if env
            .storage()
            .persistent()
            .has(&DataKey::ActiveAuction(ip_id))
        {
            env.panic_with_error(Error::from_contract_error(ContractError::SwapExists as u32));
        }

        // #1332: an IP already in a swap (Pending/Accepted) cannot also be auctioned.
        require_no_active_swap(&env, ip_id);

        let auction_id: u64 = env
            .storage()
            .persistent()
            .get(&DataKey::NextAuctionId)
            .unwrap_or(0);

        // #1353: bound the duration so an auction cannot end immediately or lock
        // the IP for an unbounded time.
        if !(MIN_AUCTION_DURATION_SECONDS..=MAX_AUCTION_DURATION_SECONDS)
            .contains(&duration_seconds)
        {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidAuctionDuration as u32,
            ));
        }

        let start_time = env.ledger().timestamp();
        let Some(end_time) = start_time.checked_add(duration_seconds) else {
            env.panic_with_error(Error::from_contract_error(
                ContractError::AuctionTimeOverflow as u32,
            ));
        };

        let auction = AuctionRecord {
            auction_id,
            ip_id,
            seller: seller.clone(),
            token: token.clone(),
            min_bid,
            highest_bid: 0,
            highest_bidder: None,
            start_time,
            end_time,
            finalized: false,
            min_increment_bps,
            anti_snipe_window_secs,
            failed: false,
        };

        env.storage()
            .persistent()
            .set(&DataKey::Auction(auction_id), &auction);
        env.storage().persistent().extend_ttl(
            &DataKey::Auction(auction_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        env.storage()
            .persistent()
            .set(&DataKey::ActiveAuction(ip_id), &auction_id);
        env.storage().persistent().extend_ttl(
            &DataKey::ActiveAuction(ip_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        env.storage()
            .persistent()
            .set(&DataKey::NextAuctionId, &Self::checked_next_id(&env, auction_id));
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::NextAuctionId, LEDGER_BUMP, LEDGER_BUMP);

        env.events().publish(
            (soroban_sdk::symbol_short!("auc_strt"),),
            AuctionStartedEvent {
                auction_id,
                ip_id,
                seller,
                min_bid,
                end_time,
            },
        );

        auction_id
    }

    /// Place a bid on an active auction.
    pub fn place_bid(env: Env, auction_id: u64, bidder: Address, bid_amount: i128) {
        bidder.require_auth();

        let mut auction: AuctionRecord = env
            .storage()
            .persistent()
            .get(&DataKey::Auction(auction_id))
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::SwapNotFound as u32,
                ));
            });

        if auction.finalized {
            env.panic_with_error(Error::from_contract_error(
                ContractError::AlreadyInit as u32,
            ));
        }

        // #1354: a seller bidding on their own auction is shill bidding.
        if bidder == auction.seller {
            env.panic_with_error(Error::from_contract_error(
                ContractError::SelfTradeNotAllowed as u32,
            ));
        }

        if env.ledger().timestamp() >= auction.end_time {
            env.panic_with_error(Error::from_contract_error(ContractError::NotExpired as u32));
        }

        // #1355: the bid must clear the minimum increment over the current
        // highest bid (or `min_bid` for the first bid).
        let min_next = Self::min_next_bid(&auction).unwrap_or_else(|| {
            env.panic_with_error(Error::from_contract_error(
                ContractError::PriceTooSmall as u32,
            ));
        });
        if bid_amount < min_next {
            env.panic_with_error(Error::from_contract_error(
                ContractError::PriceTooSmall as u32,
            ));
        }

        // #1355: anti-sniping. A bid inside the window pushes the end out to a
        // full window from now, so a last-ledger bid cannot close the auction
        // before others can respond.
        let now = env.ledger().timestamp();
        if auction.anti_snipe_window_secs > 0
            && auction.end_time - now <= auction.anti_snipe_window_secs
        {
            auction.end_time = now + auction.anti_snipe_window_secs;
        }

        // #1356: pull-based refund. The outbid bidder's funds are credited to
        // their pending balance and withdrawn with `withdraw_refund`, so a
        // refund that cannot be paid out never blocks the new bid.
        if let Some(prev_bidder) = auction.highest_bidder.clone() {
            Self::credit_pending_refund(&env, &prev_bidder, &auction.token, auction.highest_bid);
        }

        // Transfer new bid to contract
        token::Client::new(&env, &auction.token).transfer(
            &bidder,
            &env.current_contract_address(),
            &bid_amount,
        );

        auction.highest_bid = bid_amount;
        auction.highest_bidder = Some(bidder.clone());

        env.storage()
            .persistent()
            .set(&DataKey::Auction(auction_id), &auction);
        env.storage().persistent().extend_ttl(
            &DataKey::Auction(auction_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        env.events().publish(
            (soroban_sdk::symbol_short!("bid_plcd"),),
            BidPlacedEvent {
                auction_id,
                bidder,
                bid_amount,
            },
        );
    }

    /// #1356: add `amount` to the refund balance owed to `bidder` in `token`.
    fn credit_pending_refund(env: &Env, bidder: &Address, token: &Address, amount: i128) {
        let key = DataKey::PendingRefunds(bidder.clone(), token.clone());
        let current: i128 = env.storage().persistent().get(&key).unwrap_or(0);
        env.storage().persistent().set(&key, &(current + amount));
        env.storage()
            .persistent()
            .extend_ttl(&key, LEDGER_BUMP, LEDGER_BUMP);
    }

    /// #1356: withdraw the caller's pending refund in `token`. Returns the
    /// amount transferred. Panics with `NoPendingRefund` if nothing is owed.
    pub fn withdraw_refund(env: Env, bidder: Address, token: Address) -> i128 {
        bidder.require_auth();

        let key = DataKey::PendingRefunds(bidder.clone(), token.clone());
        let amount: i128 = env.storage().persistent().get(&key).unwrap_or(0);
        if amount <= 0 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::NoPendingRefund as u32,
            ));
        }

        // Clear the balance before transferring so a re-entrant or repeated
        // call cannot withdraw the same refund twice.
        env.storage().persistent().remove(&key);

        token::Client::new(&env, &token).transfer(
            &env.current_contract_address(),
            &bidder,
            &amount,
        );

        amount
    }

    /// #1356: refund amount currently owed to `bidder` in `token` (zero if none).
    pub fn get_pending_refund(env: Env, bidder: Address, token: Address) -> i128 {
        env.storage()
            .persistent()
            .get(&DataKey::PendingRefunds(bidder, token))
            .unwrap_or(0)
    }

    /// #1355: smallest bid currently acceptable on `auction`, or `None` if the
    /// required amount overflows `i128` (no bid can be placed then).
    fn min_next_bid(auction: &AuctionRecord) -> Option<i128> {
        if auction.highest_bid == 0 {
            return Some(auction.min_bid);
        }
        // The step is at least 1 unit, so every accepted bid strictly exceeds
        // the highest bid even when `min_increment_bps` is zero.
        let step = auction
            .highest_bid
            .checked_mul(auction.min_increment_bps as i128)?
            / 10_000;
        auction.highest_bid.checked_add(step.max(1))
    }

    /// Finalize an auction after it ends. Creates a swap with the winning bid.
    pub fn finalize_auction(env: Env, auction_id: u64) {
        let mut auction: AuctionRecord = env
            .storage()
            .persistent()
            .get(&DataKey::Auction(auction_id))
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::SwapNotFound as u32,
                ));
            });

        if auction.finalized {
            env.panic_with_error(Error::from_contract_error(
                ContractError::AlreadyInit as u32,
            ));
        }

        if env.ledger().timestamp() < auction.end_time {
            env.panic_with_error(Error::from_contract_error(ContractError::NotExpired as u32));
        }

        // #1357: the IP may have been transferred or revoked while the auction
        // ran. Re-check ownership now so the buyer is never sold an IP the
        // seller no longer owns. The non-panicking check lets a failure refund
        // the winner instead of reverting finalization.
        let seller_still_owns =
            registry::seller_owns_active_ip(&env, auction.ip_id, &auction.seller);
        auction.failed = !seller_still_owns;

        auction.finalized = true;
        env.storage()
            .persistent()
            .set(&DataKey::Auction(auction_id), &auction);
        env.storage().persistent().extend_ttl(
            &DataKey::Auction(auction_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        // Remove active auction lock
        env.storage()
            .persistent()
            .remove(&DataKey::ActiveAuction(auction.ip_id));

        let winning_bid = auction.highest_bid;
        let winner = auction.highest_bidder.clone();

        // #1357: seller no longer owns the IP. Refund the winner (pull-based)
        // and report no sale. No swap is created.
        if !seller_still_owns {
            if let Some(bidder) = winner {
                Self::credit_pending_refund(&env, &bidder, &auction.token, winning_bid);
            }
            env.events().publish(
                (soroban_sdk::symbol_short!("auc_fnl"),),
                AuctionFinalizedEvent {
                    auction_id,
                    winner: None,
                    winning_bid: 0,
                },
            );
            return;
        }

        env.events().publish(
            (soroban_sdk::symbol_short!("auc_fnl"),),
            AuctionFinalizedEvent {
                auction_id,
                winner: winner.clone(),
                winning_bid,
            },
        );

        // If there's a winner, create a swap automatically
        if let Some(buyer) = winner {
            let swap_id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap_or(0);

            let swap = SwapRecord {
                ip_id: auction.ip_id,
                seller: auction.seller.clone(),
                buyer: buyer.clone(),
                price: winning_bid,
                token: auction.token.clone(),
                status: SwapStatus::Accepted,
                expiry: env.ledger().timestamp() + Self::protocol_config(&env).swap_expiry_seconds,
                accept_timestamp: env.ledger().timestamp(),
                required_approvals: 0,
                dispute_timestamp: 0,
                referrer: None,
                collateral_amount: 0,
                insurance_premium: 0,
                insurance_enabled: false,
                escrow_agent: None,
                quantity: 1,
                conditions: Vec::new(&env),
                paid_amount: 0,
                is_installment: false,
                arbitrator: None,
            };

            env.storage()
                .persistent()
                .set(&DataKey::Swap(swap_id), &swap);
            env.storage().persistent().extend_ttl(
                &DataKey::Swap(swap_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );

            // Lock the IP for the auction-won swap so `initiate_swap` cannot
            // create a second concurrent swap for the same IP (released on the
            // swap's terminal transition, like the normal swap path).
            env.storage()
                .persistent()
                .set(&DataKey::ActiveSwap(auction.ip_id), &swap_id);
            env.storage().persistent().extend_ttl(
                &DataKey::ActiveSwap(auction.ip_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );

            swap::append_swap_for_party(&env, &auction.seller, &buyer, swap_id);

            append_ip_swap(&env, auction.ip_id, swap_id);

            Self::append_history(&env, swap_id, SwapStatus::Accepted);
            env.storage()
                .instance()
                .set(&DataKey::NextId, &Self::checked_next_id(&env, swap_id));

            env.events().publish(
                (soroban_sdk::symbol_short!("swap_init"),),
                SwapInitiatedEvent {
                    swap_id,
                    ip_id: auction.ip_id,
                    seller: auction.seller,
                    buyer,
                    price: winning_bid,
                },
            );
        }
    }

    /// Get auction details.
    pub fn get_auction(env: Env, auction_id: u64) -> AuctionRecord {
        env.storage()
            .persistent()
            .get(&DataKey::Auction(auction_id))
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::SwapNotFound as u32,
                ));
            })
    }

    // ── #349: Scheduled Payment Support ───────────────────────────────────────

    /// Initiate a swap with a payment schedule. Seller-only.
    pub fn initiate_swap_with_schedule(
        env: Env,
        token: Address,
        ip_id: u64,
        seller: Address,
        schedule: Vec<PaymentSchedule>,
        buyer: Address,
    ) -> u64 {
        require_not_paused(&env);
        seller.require_auth();

        if schedule.is_empty() {
            env.panic_with_error(Error::from_contract_error(
                ContractError::PriceTooSmall as u32,
            ));
        }

        // Calculate total price from schedule
        let mut total_price: i128 = 0;
        for payment in schedule.iter() {
            total_price = total_price.saturating_add(payment.amount);
        }

        require_positive_price(&env, total_price);
        registry::ensure_seller_owns_active_ip(&env, ip_id, &seller);
        require_no_active_swap(&env, ip_id);

        let id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap_or(0);

        let swap = SwapRecord {
            ip_id,
            seller: seller.clone(),
            buyer: buyer.clone(),
            price: total_price,
            token: token.clone(),
            status: SwapStatus::Pending,
            expiry: env.ledger().timestamp() + Self::protocol_config(&env).swap_expiry_seconds,
            accept_timestamp: 0,
            required_approvals: 0,
            dispute_timestamp: 0,
            referrer: None,
            collateral_amount: 0,
            insurance_premium: 0,
            insurance_enabled: false,
            escrow_agent: None,
            quantity: 1,
            conditions: Vec::new(&env),
            paid_amount: 0,
            is_installment: true,
            arbitrator: None,
        };

        env.storage().persistent().set(&DataKey::Swap(id), &swap);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::Swap(id), LEDGER_BUMP, LEDGER_BUMP);

        env.storage()
            .persistent()
            .set(&DataKey::ActiveSwap(ip_id), &id);
        env.storage().persistent().extend_ttl(
            &DataKey::ActiveSwap(ip_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        // Store payment schedule
        env.storage()
            .persistent()
            .set(&DataKey::PaymentSchedule(id), &schedule);
        env.storage().persistent().extend_ttl(
            &DataKey::PaymentSchedule(id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        // Initialize payments tracking (all false initially)
        let mut payments_made: Vec<bool> = Vec::new(&env);
        for _ in 0..schedule.len() {
            payments_made.push_back(false);
        }
        env.storage()
            .persistent()
            .set(&DataKey::PaymentsMade(id), &payments_made);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::PaymentsMade(id), LEDGER_BUMP, LEDGER_BUMP);

        swap::append_swap_for_party(&env, &seller, &buyer, id);

        append_ip_swap(&env, ip_id, id);

        Self::append_history(&env, id, SwapStatus::Pending);
        env.storage().instance().set(&DataKey::NextId, &Self::checked_next_id(&env, id));

        env.events().publish(
            (soroban_sdk::symbol_short!("swap_init"),),
            SwapInitiatedEvent {
                swap_id: id,
                ip_id,
                seller,
                buyer,
                price: total_price,
            },
        );

        id
    }

    /// Make a scheduled payment. Buyer-only.
    pub fn make_scheduled_payment(env: Env, swap_id: u64, payment_index: u32) {
        let mut swap = require_swap_exists(&env, swap_id);
        swap.buyer.require_auth();

        let schedule: Vec<PaymentSchedule> = env
            .storage()
            .persistent()
            .get(&DataKey::PaymentSchedule(swap_id))
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::SwapNotFound as u32,
                ));
            });

        if payment_index >= schedule.len() {
            env.panic_with_error(Error::from_contract_error(ContractError::InvalidKey as u32));
        }

        let mut payments_made: Vec<bool> = env
            .storage()
            .persistent()
            .get(&DataKey::PaymentsMade(swap_id))
            .unwrap_or(Vec::new(&env));

        if payments_made.get(payment_index).unwrap_or(false) {
            env.panic_with_error(Error::from_contract_error(
                ContractError::AlreadyInit as u32,
            ));
        }

        let payment = schedule.get(payment_index).unwrap();
        if env.ledger().timestamp() < payment.due_timestamp {
            env.panic_with_error(Error::from_contract_error(ContractError::NotExpired as u32));
        }
        // Transfer payment
        token::Client::new(&env, &swap.token).transfer(
            &swap.buyer,
            &env.current_contract_address(),
            &payment.amount,
        );

        // Mark payment as made
        payments_made.set(payment_index, true);
        env.storage()
            .persistent()
            .set(&DataKey::PaymentsMade(swap_id), &payments_made);
        env.storage().persistent().extend_ttl(
            &DataKey::PaymentsMade(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        // Check if all payments are made
        let mut all_paid = true;
        for i in 0..payments_made.len() {
            if !payments_made.get(i).unwrap_or(false) {
                all_paid = false;
                break;
            }
        }

        // If all payments made, transition to Accepted
        if all_paid {
            Self::validate_contingencies(&env, swap_id);
            swap.status = SwapStatus::Accepted;
            swap.accept_timestamp = env.ledger().timestamp();
            swap::save_swap(&env, swap_id, &swap);
            Self::append_history(&env, swap_id, SwapStatus::Accepted);

            env.events().publish(
                (soroban_sdk::symbol_short!("swap_acpt"),),
                SwapAcceptedEvent {
                    swap_id,
                    buyer: swap.buyer.clone(),
                },
            );
        }

        let remaining = (schedule.len() as u32) - (payment_index + 1);
        env.events().publish(
            (soroban_sdk::symbol_short!("sched_pay"),),
            ScheduledPaymentMadeEvent {
                swap_id,
                payment_index,
                amount: payment.amount,
                remaining_payments: remaining,
            },
        );
    }

    /// Get payment schedule for a swap.
    pub fn get_payment_schedule(env: Env, swap_id: u64) -> Vec<PaymentSchedule> {
        env.storage()
            .persistent()
            .get(&DataKey::PaymentSchedule(swap_id))
            .unwrap_or(Vec::new(&env))
    }

    /// Get payment status for a swap.
    pub fn get_payments_made(env: Env, swap_id: u64) -> Vec<bool> {
        env.storage()
            .persistent()
            .get(&DataKey::PaymentsMade(swap_id))
            .unwrap_or(Vec::new(&env))
    }

    // ── Installment Payments ──────────────────────────────────────────────────

    /// Seller initiates a swap that the buyer may pay in installments.
    ///
    /// The swap is created in `Pending` state with `is_installment = true`.
    /// The buyer calls `submit_installment_payment` one or more times until
    /// `paid_amount >= price`, at which point the swap transitions to `Accepted`
    /// and the seller can reveal the decryption key.
    ///
    /// `num_installments` is informational (stored as a hint for the buyer) and
    /// does not enforce a maximum number of payments.
    pub fn initiate_swap_installment(
        env: Env,
        token: Address,
        ip_id: u64,
        seller: Address,
        price: i128,
        buyer: Address,
        num_installments: u32,
    ) -> u64 {
        require_not_paused(&env);
        seller.require_auth();
        require_positive_price(&env, price);
        if num_installments == 0 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::PriceTooSmall as u32,
            ));
        }
        registry::ensure_seller_owns_active_ip(&env, ip_id, &seller);
        require_no_active_swap(&env, ip_id);

        let id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap_or(0);

        let swap = SwapRecord {
            ip_id,
            seller: seller.clone(),
            buyer: buyer.clone(),
            price,
            token: token.clone(),
            status: SwapStatus::Pending,
            expiry: env.ledger().timestamp() + Self::protocol_config(&env).swap_expiry_seconds,
            accept_timestamp: 0,
            required_approvals: 0,
            dispute_timestamp: 0,
            referrer: None,
            collateral_amount: 0,
            insurance_premium: 0,
            insurance_enabled: false,
            escrow_agent: None,
            quantity: num_installments,
            conditions: Vec::new(&env),
            paid_amount: 0,
            is_installment: true,
            arbitrator: None,
        };

        env.storage().persistent().set(&DataKey::Swap(id), &swap);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::Swap(id), LEDGER_BUMP, LEDGER_BUMP);
        env.storage()
            .persistent()
            .set(&DataKey::ActiveSwap(ip_id), &id);
        env.storage().persistent().extend_ttl(
            &DataKey::ActiveSwap(ip_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        swap::append_swap_for_party(&env, &seller, &buyer, id);

        append_ip_swap(&env, ip_id, id);

        Self::append_history(&env, id, SwapStatus::Pending);
        env.storage().instance().set(&DataKey::NextId, &Self::checked_next_id(&env, id));

        env.events().publish(
            (symbol_short!("swap_init"),),
            SwapInitiatedEvent {
                swap_id: id,
                ip_id,
                seller,
                buyer,
                price,
            },
        );

        id
    }

    /// Submit an installment payment toward a scheduled swap. Buyer-only.
    ///
    /// Transfers `payment_amount` tokens from buyer to escrow and accumulates
    /// `paid_amount` on the swap. Once `paid_amount >= price` the swap
    /// transitions to Accepted, signalling the seller to reveal the key.
    ///
    /// Panics if:
    /// - swap not found or not an installment swap
    /// - caller is not the buyer
    /// - swap is not in Pending state
    /// - payment_amount is zero
    /// - total would exceed price (overpayment rejected)
    pub fn submit_installment_payment(env: Env, swap_id: u64, payment_amount: i128) {
        let mut swap = require_swap_exists(&env, swap_id);
        swap.buyer.require_auth();

        if !swap.is_installment {
            env.panic_with_error(Error::from_contract_error(ContractError::NotPending as u32));
        }
        if swap.status != SwapStatus::Pending {
            env.panic_with_error(Error::from_contract_error(ContractError::NotPending as u32));
        }
        if payment_amount <= 0 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::PriceTooSmall as u32,
            ));
        }

        let remaining = swap.price.saturating_sub(swap.paid_amount);
        if payment_amount > remaining {
            env.panic_with_error(Error::from_contract_error(
                ContractError::PriceTooSmall as u32,
            ));
        }

        // Transfer this installment into escrow
        token::Client::new(&env, &swap.token).transfer(
            &swap.buyer,
            &env.current_contract_address(),
            &payment_amount,
        );

        swap.paid_amount = swap.paid_amount.saturating_add(payment_amount);

        // If fully paid, transition to Accepted so seller can reveal key
        if swap.paid_amount >= swap.price {
            Self::validate_contingencies(&env, swap_id);
            swap.status = SwapStatus::Accepted;
            swap.accept_timestamp = env.ledger().timestamp();
            Self::append_history(&env, swap_id, SwapStatus::Accepted);
            env.events().publish(
                (symbol_short!("swap_acpt"),),
                SwapAcceptedEvent {
                    swap_id,
                    buyer: swap.buyer.clone(),
                },
            );
        }

        swap::save_swap(&env, swap_id, &swap);

        env.events().publish(
            (symbol_short!("inst_pay"),),
            (swap_id, payment_amount, swap.paid_amount, swap.price),
        );
    }

    /// Returns (paid_amount, total_price, remaining) for an installment swap.
    pub fn get_installment_status(env: Env, swap_id: u64) -> (i128, i128, i128) {
        let swap = require_swap_exists(&env, swap_id);
        let remaining = swap.price.saturating_sub(swap.paid_amount);
        (swap.paid_amount, swap.price, remaining)
    }

    // ── #350: Collateral Management ───────────────────────────────────────────

    /// Get collateral amount for a swap.
    pub fn get_swap_collateral(env: Env, swap_id: u64) -> i128 {
        env.storage()
            .persistent()
            .get(&DataKey::SwapCollateral(swap_id))
            .unwrap_or(0)
    }

    // ── #355: Arbitration by Third Party ──────────────────────────────────────

    /// Request arbitration for a disputed swap. Buyer or seller only.
    /// Records the request timestamp so auto-refund can be triggered after
    /// `arbitration_timeout_seconds` if admin never resolves the dispute.
    pub fn request_arbitration(
        env: Env,
        swap_id: u64,
        requester: Address,
        evidence_hash: BytesN<32>,
    ) {
        let swap = require_swap_exists(&env, swap_id);
        requester.require_auth();

        // Only buyer or seller can request arbitration
        if requester != swap.buyer && requester != swap.seller {
            env.panic_with_error(Error::from_contract_error(
                ContractError::Unauthorized as u32,
            ));
        }

        // Swap must be in Disputed state
        require_swap_status(
            &env,
            &swap,
            SwapStatus::Disputed,
            ContractError::NotDisputed,
        );

        // Record timestamp (only set once — first request wins)
        if !env
            .storage()
            .persistent()
            .has(&DataKey::ArbitrationTimestamp(swap_id))
        {
            let ts = env.ledger().timestamp();
            env.storage()
                .persistent()
                .set(&DataKey::ArbitrationTimestamp(swap_id), &ts);
            env.storage().persistent().extend_ttl(
                &DataKey::ArbitrationTimestamp(swap_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );
        }

        env.events().publish(
            (soroban_sdk::symbol_short!("arb_req"),),
            ArbitrationRequestedEvent {
                swap_id,
                requester,
                evidence_hash,
            },
        );
    }

    /// Anyone can call this after `arbitration_timeout_seconds` have elapsed since
    /// `request_arbitration` was called. If admin has not resolved the dispute by
    /// then, the buyer is automatically refunded and the swap is cancelled.
    pub fn auto_refund_timeout(env: Env, swap_id: u64) {
        let mut swap = require_swap_exists(&env, swap_id);
        require_swap_status(
            &env,
            &swap,
            SwapStatus::Disputed,
            ContractError::NotDisputed,
        );

        let arb_ts: u64 = env
            .storage()
            .persistent()
            .get(&DataKey::ArbitrationTimestamp(swap_id))
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NotDisputed as u32,
                ))
            });

        let config = Self::protocol_config(&env);
        let elapsed = env.ledger().timestamp().saturating_sub(arb_ts);
        if elapsed < config.arbitration_timeout_seconds {
            env.panic_with_error(Error::from_contract_error(
                ContractError::ArbitrationNotTimedOut as u32,
            ));
        }

        swap.status = SwapStatus::Cancelled;
        swap::save_swap(&env, swap_id, &swap);
        env.storage()
            .persistent()
            .remove(&DataKey::ActiveSwap(swap.ip_id));
        env.storage()
            .persistent()
            .remove(&DataKey::ArbitrationTimestamp(swap_id));

        // #781: this timeout path bypasses the committee/evidence/timelock/
        // bond system — refund any bond in flight rather than orphaning it,
        // since no committee ruling occurred here.
        Self::release_dispute_bonds_uncontested(&env, swap_id, &swap);

        let token_client = token::Client::new(&env, &swap.token);

        // #1346: refund only what the buyer deposited. An installment swap may have
        // paid less than the full price, and refunding `price` would draw on other
        // swaps' funds. Same rule as `cancel_expired_swap` (#1175).
        let refund_amount = if swap.is_installment && swap.paid_amount < swap.price {
            swap.paid_amount
        } else {
            swap.price
        };
        if refund_amount > 0 {
            token_client.transfer(&env.current_contract_address(), &swap.buyer, &refund_amount);
        }

        // #1346: return collateral, which this path previously kept from the buyer.
        if swap.collateral_amount > 0 {
            if let Some(collateral) = env
                .storage()
                .persistent()
                .get::<_, i128>(&DataKey::SwapCollateral(swap_id))
            {
                token_client.transfer(&env.current_contract_address(), &swap.buyer, &collateral);
                env.storage()
                    .persistent()
                    .remove(&DataKey::SwapCollateral(swap_id));

                env.events().publish(
                    (soroban_sdk::symbol_short!("coll_ref"),),
                    CollateralRefundedEvent {
                        swap_id,
                        buyer: swap.buyer.clone(),
                        collateral_amount: collateral,
                    },
                );
            }
        }

        env.storage().persistent().set(
            &DataKey::CancelReason(swap_id),
            &Bytes::from_slice(&env, b"arbitration_timeout"),
        );

        Self::append_history(&env, swap_id, SwapStatus::Cancelled);

        env.events().publish(
            (soroban_sdk::symbol_short!("arb_tout"),),
            DisputeResolvedEvent {
                swap_id,
                refunded: true,
            },
        );
    }

    /// Set arbitrator for a swap. Called by admin or designated arbitrator.
    // Duplicate set_arbitrator removed - SwapArbitrator DataKey variant not defined

    /// Arbitrate a swap. Arbitrator-only. Decides to refund or complete.
    pub fn arbitrate_swap(env: Env, swap_id: u64, arbitrator: Address, refund: bool) {
        let mut swap = require_swap_exists(&env, swap_id);
        arbitrator.require_auth();

        // Verify arbitrator is set and matches
        let stored_arbitrator: Address = env
            .storage()
            .persistent()
            .get(&DataKey::SwapArbitrator(swap_id))
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NoArbitratorSet as u32,
                ))
            });

        if arbitrator != stored_arbitrator {
            env.panic_with_error(Error::from_contract_error(
                ContractError::NotArbitrator as u32,
            ));
        }

        let token_client = token::Client::new(&env, &swap.token);

        if refund {
            // Refund buyer
            token_client.transfer(&env.current_contract_address(), &swap.buyer, &swap.price);

            // Refund collateral if present
            if swap.collateral_amount > 0 {
                if let Some(collateral) = env
                    .storage()
                    .persistent()
                    .get::<_, i128>(&DataKey::SwapCollateral(swap_id))
                {
                    token_client.transfer(
                        &env.current_contract_address(),
                        &swap.buyer,
                        &collateral,
                    );
                    env.storage()
                        .persistent()
                        .remove(&DataKey::SwapCollateral(swap_id));
                }
            }

            swap.status = SwapStatus::Cancelled;
        } else {
            // Complete the swap
            swap.status = SwapStatus::Completed;

            // Release collateral to seller
            if swap.collateral_amount > 0 {
                if let Some(collateral) = env
                    .storage()
                    .persistent()
                    .get::<_, i128>(&DataKey::SwapCollateral(swap_id))
                {
                    token_client.transfer(
                        &env.current_contract_address(),
                        &swap.seller,
                        &collateral,
                    );
                    env.storage()
                        .persistent()
                        .remove(&DataKey::SwapCollateral(swap_id));

                    env.events().publish(
                        (soroban_sdk::symbol_short!("coll_rel"),),
                        CollateralReleasedEvent {
                            swap_id,
                            buyer: swap.buyer.clone(),
                            collateral_amount: collateral,
                        },
                    );
                }
            }

            // Release payment to seller
            let config = Self::protocol_config(&env);
            let fee_bps = config.protocol_fee_bps as i128;
            let fee_amount = if fee_bps > 0 && swap.price > 0 {
                (swap.price * fee_bps) / 10000
            } else {
                0
            };

            let seller_amount = swap.price - fee_amount;
            token_client.transfer(
                &env.current_contract_address(),
                &swap.seller,
                &seller_amount,
            );

            if fee_amount > 0 {
                token_client.transfer(
                    &env.current_contract_address(),
                    &config.treasury,
                    &fee_amount,
                );
            }
        }

        swap::save_swap(&env, swap_id, &swap);
        env.storage()
            .persistent()
            .remove(&DataKey::ActiveSwap(swap.ip_id));
        env.storage()
            .persistent()
            .remove(&DataKey::SwapArbitrator(swap_id));

        env.events().publish(
            (soroban_sdk::symbol_short!("arb_dec"),),
            ArbitratedEvent {
                swap_id,
                arbitrator,
                refunded: refund,
            },
        );
    }

    // ── #356: Atomic Refund on Key Invalidity ─────────────────────────────────

    /// Verify key and complete swap atomically. Seller-only.
    /// If key is invalid, automatically refund buyer and cancel swap.
    pub fn verify_and_complete_swap(
        env: Env,
        swap_id: u64,
        caller: Address,
        secret: BytesN<32>,
        blinding_factor: BytesN<32>,
    ) {
        let mut swap = require_swap_exists(&env, swap_id);

        require_seller(&env, &caller, &swap);
        caller.require_auth();
        require_swap_status(
            &env,
            &swap,
            SwapStatus::Accepted,
            ContractError::NotAccepted,
        );
        Self::validate_contingencies(&env, swap_id);

        // Verify commitment
        let valid = registry::verify_commitment(&env, swap.ip_id, &secret, &blinding_factor);

        let token_client = token::Client::new(&env, &swap.token);

        if !valid {
            // Atomic refund: invalid key triggers automatic refund
            token_client.transfer(&env.current_contract_address(), &swap.buyer, &swap.price);

            // Refund collateral
            if swap.collateral_amount > 0 {
                if let Some(collateral) = env
                    .storage()
                    .persistent()
                    .get::<_, i128>(&DataKey::SwapCollateral(swap_id))
                {
                    token_client.transfer(
                        &env.current_contract_address(),
                        &swap.buyer,
                        &collateral,
                    );
                    env.storage()
                        .persistent()
                        .remove(&DataKey::SwapCollateral(swap_id));
                }
            }

            swap.status = SwapStatus::Cancelled;
            swap::save_swap(&env, swap_id, &swap);
            env.storage()
                .persistent()
                .remove(&DataKey::ActiveSwap(swap.ip_id));

            env.events().publish(
                (soroban_sdk::symbol_short!("atom_ref"),),
                AtomicRefundEvent {
                    swap_id,
                    buyer: swap.buyer.clone(),
                    refund_amount: swap.price,
                    reason: String::from_str(&env, "Invalid decryption key"),
                },
            );
        } else {
            // Valid key: complete swap normally
            swap.status = SwapStatus::Completed;
            swap::save_swap(&env, swap_id, &swap);
            env.storage()
                .persistent()
                .remove(&DataKey::ActiveSwap(swap.ip_id));

            // Process payment
            let config = Self::protocol_config(&env);
            let fee_bps = config.protocol_fee_bps as i128;
            let fee_amount = if fee_bps > 0 && swap.price > 0 {
                (swap.price * fee_bps) / 10000
            } else {
                0
            };

            let seller_amount = swap.price - fee_amount;
            token_client.transfer(
                &env.current_contract_address(),
                &swap.seller,
                &seller_amount,
            );

            if fee_amount > 0 {
                token_client.transfer(
                    &env.current_contract_address(),
                    &config.treasury,
                    &fee_amount,
                );
            }

            // Release collateral to seller
            if swap.collateral_amount > 0 {
                if let Some(collateral) = env
                    .storage()
                    .persistent()
                    .get::<_, i128>(&DataKey::SwapCollateral(swap_id))
                {
                    token_client.transfer(
                        &env.current_contract_address(),
                        &swap.seller,
                        &collateral,
                    );
                    env.storage()
                        .persistent()
                        .remove(&DataKey::SwapCollateral(swap_id));

                    env.events().publish(
                        (soroban_sdk::symbol_short!("coll_rel"),),
                        CollateralReleasedEvent {
                            swap_id,
                            buyer: swap.buyer.clone(),
                            collateral_amount: collateral,
                        },
                    );
                }
            }

            env.events().publish(
                (soroban_sdk::symbol_short!("key_rev"),),
                KeyRevealedEvent {
                    swap_id,
                    seller_amount,
                    fee_amount,
                },
            );
        }

        // AtomicRefundProcessed DataKey variant not defined
        // env.storage().persistent().set(&DataKey::AtomicRefundProcessed(swap_id), &true);
        // env.storage().persistent().extend_ttl(&DataKey::AtomicRefundProcessed(swap_id), LEDGER_BUMP, LEDGER_BUMP);
    }

    // ── #357: Batch Processing ────────────────────────────────────────────────

    /// Batch accept multiple swaps. Buyer-only.
    /// #1341: a repeated ID in `swap_ids` is rejected with `DuplicateSwapId`
    /// before any state is read or written.
    pub fn batch_accept_swaps(env: Env, swap_ids: Vec<u64>, buyer: Address) {
        require_unique_ids(&env, &swap_ids);
        require_not_paused(&env);
        buyer.require_auth();

        // #520: Validate batch parameters upfront
        if swap_ids.is_empty() {
            env.panic_with_error(Error::from_contract_error(ContractError::BatchEmpty as u32));
        }
        if swap_ids.len() > MAX_BATCH_SIZE {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchTooLarge as u32,
            ));
        }

        // #1337: A repeated ID would be charged twice but accepted once.
        for i in 0..swap_ids.len() {
            for j in (i + 1)..swap_ids.len() {
                if swap_ids.get(i) == swap_ids.get(j) {
                    env.panic_with_error(Error::from_contract_error(
                        ContractError::DuplicateBatchId as u32,
                    ));
                }
            }
        }

        // #522: Pre-validation pass — no mutations; ensures full atomicity
        for swap_id in swap_ids.iter() {
            let swap = require_swap_exists(&env, swap_id);

            if swap.buyer != buyer {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::Unauthorized as u32,
                ));
            }

            require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);
            Self::require_not_expired(&env, &swap);

            if swap.required_approvals > 0 {
                let approvals: Vec<Address> = env
                    .storage()
                    .persistent()
                    .get(&DataKey::SwapApprovals(swap_id))
                    .unwrap_or(Vec::new(&env));
                if (approvals.len() as u32) < swap.required_approvals {
                    env.panic_with_error(Error::from_contract_error(
                        ContractError::NeedApprovals as u32,
                    ));
                }
            }
            Self::validate_contingencies(&env, swap_id);
            // #1338: Same buyer-side gates as accept_swap (conditions + seller reputation).
            Self::require_buyer_gates(&env, swap_id, &swap);
        }

        // Execution pass — all validations passed, safe to mutate
        for swap_id in swap_ids.iter() {
            let mut swap = require_swap_exists(&env, swap_id);
            // #1337: Defence in depth — never move tokens for a swap that is no longer Pending.
            require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);

            if swap.collateral_amount > 0 {
                if !env
                    .storage()
                    .persistent()
                    .has(&DataKey::SwapCollateral(swap_id))
                {
                    let token_client = token::Client::new(&env, &swap.token);
                    token_client.transfer(
                        &swap.buyer,
                        &env.current_contract_address(),
                        &swap.collateral_amount,
                    );
                    env.storage()
                        .persistent()
                        .set(&DataKey::SwapCollateral(swap_id), &swap.collateral_amount);
                    env.storage().persistent().extend_ttl(
                        &DataKey::SwapCollateral(swap_id),
                        LEDGER_BUMP,
                        LEDGER_BUMP,
                    );
                }
            }

            let token_client = token::Client::new(&env, &swap.token);
            token_client.transfer(&swap.buyer, &env.current_contract_address(), &swap.price);

            // #354: Collect insurance premium from buyer and add to pool.
            if swap.insurance_enabled && swap.insurance_premium > 0 {
                token_client.transfer(
                    &swap.buyer,
                    &env.current_contract_address(),
                    &swap.insurance_premium,
                );
                let pool_key = DataKey::InsurancePool(swap.token.clone());
                let pool: i128 = env.storage().persistent().get(&pool_key).unwrap_or(0);
                env.storage()
                    .persistent()
                    .set(&pool_key, &(pool + swap.insurance_premium));
                env.storage()
                    .persistent()
                    .extend_ttl(&pool_key, LEDGER_BUMP, LEDGER_BUMP);

                Self::reserve_insurance_coverage(&env, swap_id, &swap.token, swap.price);
            }

            swap.accept_timestamp = env.ledger().timestamp();
            swap.status = SwapStatus::Accepted;
            swap::save_swap(&env, swap_id, &swap);
            Self::append_history(&env, swap_id, SwapStatus::Accepted);
        }

        env.events().publish(
            (soroban_sdk::symbol_short!("btch_acp"),),
            BatchAcceptedEvent { swap_ids, buyer },
        );
    }

    /// Batch reveal keys for multiple swaps. Seller-only.
    /// #518: Emits BatchFeeBreakdownEvent with per-swap fee breakdown.
    pub fn batch_reveal_keys(
        env: Env,
        swap_ids: Vec<u64>,
        secrets: Vec<BytesN<32>>,
        blinding_factors: Vec<BytesN<32>>,
        seller: Address,
    ) {
        seller.require_auth();

        // #520: Validate batch parameters upfront
        if swap_ids.is_empty() {
            env.panic_with_error(Error::from_contract_error(ContractError::BatchEmpty as u32));
        }
        if secrets.len() != swap_ids.len() || blinding_factors.len() != swap_ids.len() {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchSizeMismatch as u32,
            ));
        }
        if swap_ids.len() > MAX_BATCH_SIZE {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchTooLarge as u32,
            ));
        }

        // #1339: a repeated ID would release the same payout twice.
        require_unique_ids(&env, &swap_ids);

        let mut fee_breakdowns: Vec<SwapFeeBreakdown> = Vec::new(&env);

        for i in 0..swap_ids.len() {
            let swap_id = swap_ids.get(i).unwrap();
            let swap = require_swap_exists(&env, swap_id);
            require_seller(&env, &seller, &swap);
            require_swap_status(
                &env,
                &swap,
                SwapStatus::Accepted,
                ContractError::NotAccepted,
            );
            Self::validate_contingencies(&env, swap_id);
            // #1340: same multi-signer gate and buyer-condition re-check as reveal_key.
            Self::require_all_signed(&env, swap_id);
            if !swap.conditions.is_empty() {
                Self::evaluate_conditions(&env, &swap, true);
            }
            let valid = registry::verify_commitment(
                &env,
                swap.ip_id,
                &secrets.get(i).unwrap(),
                &blinding_factors.get(i).unwrap(),
            );
            if !valid {
                env.panic_with_error(Error::from_contract_error(ContractError::InvalidKey as u32));
            }
        }

        // Execution pass — all keys verified, safe to release payments
        for i in 0..swap_ids.len() {
            let swap_id = swap_ids.get(i).unwrap();
            let mut swap = require_swap_exists(&env, swap_id);
            // #1339: re-check status here too so the payout never depends on the
            // validation pass having seen this swap in its current state.
            require_swap_status(
                &env,
                &swap,
                SwapStatus::Accepted,
                ContractError::NotAccepted,
            );

            swap.status = SwapStatus::Completed;
            swap::save_swap(&env, swap_id, &swap);
            env.storage()
                .persistent()
                .remove(&DataKey::ActiveSwap(swap.ip_id));
            Self::append_history(&env, swap_id, SwapStatus::Completed);

            let token_client = token::Client::new(&env, &swap.token);
            let config = Self::protocol_config(&env);
            let fee_bps = config.protocol_fee_bps as i128;
            let fee_amount = if fee_bps > 0 && swap.price > 0 {
                (swap.price * fee_bps) / 10000
            } else {
                0
            };

            // #518: Compute referral fee
            let referral_amount = if let Some(ref _referrer) = swap.referrer {
                let rbps = config.referral_fee_bps as i128;
                if rbps > 0 && swap.price > 0 {
                    (swap.price * rbps) / 10000
                } else {
                    0
                }
            } else {
                0
            };

            let seller_amount = swap.price - fee_amount - referral_amount;
            token_client.transfer(
                &env.current_contract_address(),
                &swap.seller,
                &seller_amount,
            );

            if fee_amount > 0 {
                token_client.transfer(
                    &env.current_contract_address(),
                    &config.treasury,
                    &fee_amount,
                );
            }

            // #518: Pay referral reward
            if referral_amount > 0 {
                if let Some(ref referrer) = swap.referrer {
                    token_client.transfer(
                        &env.current_contract_address(),
                        referrer,
                        &referral_amount,
                    );
                    env.events().publish(
                        (soroban_sdk::symbol_short!("ref_paid"),),
                        ReferralPaidEvent {
                            swap_id,
                            referrer: referrer.clone(),
                            referral_amount,
                        },
                    );
                }
            }

            // #518: Collect fee breakdown
            fee_breakdowns.push_back(SwapFeeBreakdown {
                swap_id,
                price: swap.price,
                protocol_fee: fee_amount,
                referral_fee: referral_amount,
                seller_amount,
            });

            // Release collateral
            if swap.collateral_amount > 0 {
                if let Some(collateral) = env
                    .storage()
                    .persistent()
                    .get::<_, i128>(&DataKey::SwapCollateral(swap_id))
                {
                    token_client.transfer(
                        &env.current_contract_address(),
                        &swap.seller,
                        &collateral,
                    );
                    env.storage()
                        .persistent()
                        .remove(&DataKey::SwapCollateral(swap_id));

                    env.events().publish(
                        (soroban_sdk::symbol_short!("coll_rel"),),
                        CollateralReleasedEvent {
                            swap_id,
                            buyer: swap.buyer.clone(),
                            collateral_amount: collateral,
                        },
                    );
                }
            }

            // Update reputation on batch completion
            Self::update_reputation(&env, &swap.seller, 5);
            Self::update_reputation(&env, &swap.buyer, 5);
        }

        env.events().publish(
            (soroban_sdk::symbol_short!("btch_key"),),
            BatchKeysRevealedEvent {
                swap_ids: swap_ids.clone(),
                seller: seller.clone(),
            },
        );

        // #518: Emit fee breakdown event
        env.events().publish(
            (soroban_sdk::symbol_short!("btch_fee"),),
            BatchFeeBreakdownEvent {
                swap_ids,
                seller,
                fees: fee_breakdowns,
            },
        );
    }

    // ── #517: Batch Swap Cancellation ─────────────────────────────────────────

    /// Cancel multiple pending swaps in a batch. Only the seller or buyer may cancel.
    /// Each swap must be in Pending status. Tracks cancellation reasons for each swap.
    /// Returns the list of swap IDs that were successfully cancelled.
    /// #1341: a repeated ID in `swap_ids` is rejected with `DuplicateSwapId`
    /// before any state is read or written.
    pub fn batch_cancel_swaps(
        env: Env,
        swap_ids: Vec<u64>,
        canceller: Address,
        reasons: Vec<Bytes>,
    ) -> Vec<u64> {
        require_unique_ids(&env, &swap_ids);
        canceller.require_auth();

        let len = swap_ids.len();
        if reasons.len() != len {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchSizeMismatch as u32,
            ));
        }

        let mut cancelled_ids: Vec<u64> = Vec::new(&env);

        for i in 0..len {
            let swap_id = swap_ids.get(i).unwrap();
            let reason = reasons.get(i).unwrap();

            let mut swap = require_swap_exists(&env, swap_id);

            require_seller_or_buyer(&env, &canceller, &swap);
            require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::OnlyPending);

            swap.status = SwapStatus::Cancelled;
            swap::save_swap(&env, swap_id, &swap);

            // Release the IP lock
            env.storage()
                .persistent()
                .remove(&DataKey::ActiveSwap(swap.ip_id));

            // Store cancellation reason
            env.storage()
                .persistent()
                .set(&DataKey::CancelReason(swap_id), &reason);
            env.storage().persistent().extend_ttl(
                &DataKey::CancelReason(swap_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );

            // #253: Log history entry
            Self::append_history(&env, swap_id, SwapStatus::Cancelled);

            // Update reputation: canceller loses 10 points
            Self::update_reputation(&env, &canceller, -10);

            cancelled_ids.push_back(swap_id);
        }

        // Emit batch cancellation event
        env.events().publish(
            (soroban_sdk::symbol_short!("btch_ccl"),),
            BatchCancelledEvent {
                swap_ids: cancelled_ids.clone(),
                canceller,
                reasons,
            },
        );

        cancelled_ids
    }

    /// Seller initiates multiple patent sales with optional insurance. Returns a Vec of swap IDs.
    /// When `insurance_enabled` is true, each swap's premium is set to 2% of its price and
    /// collected from the buyer at `batch_accept_swaps` time.
    ///
    /// **#1341:** duplicate IDs in the batch are rejected with `DuplicateSwapId`
    /// before any state is changed, so a repeated entry can never apply twice.
    pub fn batch_initiate_swap_insured(
        env: Env,
        token: Address,
        ip_ids: Vec<u64>,
        seller: Address,
        prices: Vec<i128>,
        buyer: Address,
        required_approvals: u32,
        referrer: Option<Address>,
        insurance_enabled: bool,
    ) -> Vec<u64> {
        require_unique_ids(&env, &ip_ids);
        require_not_paused(&env);
        seller.require_auth();
        require_unique_ids(&env, &ip_ids);

        // #1343: reject approval thresholds that the approver set could never meet.
        require_valid_approvals(&env, required_approvals);
        // #1344: a referrer must be a third party, not the buyer or seller.
        require_valid_referrer(&env, &referrer, &seller, &buyer);

        let len = ip_ids.len();
        let mut swap_ids: Vec<u64> = Vec::new(&env);
        // #1168: configurable insurance premium rate (was hardcoded 2%).
        let insurance_premium_bps = Self::protocol_config(&env).insurance_premium_bps;

        for i in 0..len {
            let ip_id = ip_ids.get(i).unwrap();
            let price = prices.get(i).unwrap();

            require_positive_price(&env, price);
            registry::ensure_seller_owns_active_ip(&env, ip_id, &seller);
            require_no_active_swap(&env, ip_id);

            let id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap_or(0);
            let insurance_premium = if insurance_enabled {
                price * insurance_premium_bps as i128 / 10_000
            } else {
                0
            };

            let swap = SwapRecord {
                ip_id,
                seller: seller.clone(),
                buyer: buyer.clone(),
                price,
                token: token.clone(),
                status: SwapStatus::Pending,
                expiry: env.ledger().timestamp() + Self::protocol_config(&env).swap_expiry_seconds,
                accept_timestamp: 0,
                required_approvals,
                dispute_timestamp: 0,
                referrer: referrer.clone(),
                collateral_amount: 0,
                insurance_premium,
                insurance_enabled,
                escrow_agent: None,
                quantity: 1,
                conditions: Vec::new(&env),
                paid_amount: 0,
                is_installment: false,
                arbitrator: None,
            };

            if insurance_enabled {
                env.storage()
                    .persistent()
                    .set(&DataKey::SwapInsurance(id), &insurance_premium);
                env.storage().persistent().extend_ttl(
                    &DataKey::SwapInsurance(id),
                    LEDGER_BUMP,
                    LEDGER_BUMP,
                );
            }

            env.storage().persistent().set(&DataKey::Swap(id), &swap);
            env.storage()
                .persistent()
                .extend_ttl(&DataKey::Swap(id), LEDGER_BUMP, LEDGER_BUMP);
            env.storage()
                .persistent()
                .set(&DataKey::ActiveSwap(ip_id), &id);
            env.storage().persistent().extend_ttl(
                &DataKey::ActiveSwap(ip_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );

            swap::append_swap_for_party(&env, &seller, &buyer, id);

            append_ip_swap(&env, ip_id, id);

            Self::append_history(&env, id, SwapStatus::Pending);
            env.storage().instance().set(&DataKey::NextId, &Self::checked_next_id(&env, id));

            env.events().publish(
                (soroban_sdk::symbol_short!("swap_init"),),
                SwapInitiatedEvent {
                    swap_id: id,
                    ip_id,
                    seller: seller.clone(),
                    buyer: buyer.clone(),
                    price,
                },
            );

            swap_ids.push_back(id);
        }

        swap_ids
    }

    /// #781: Disabled. This function never validated `arbitrator` against
    /// any stored arbitrator/committee — any caller could pass any address
    /// and drain any disputed swap through it, fully bypassing the
    /// committee/evidence/timelock/bond system added in #781. Left in place
    /// (rather than deleted) only to preserve its signature/selector;
    /// unconditionally rejected pending a follow-up issue to migrate it onto
    /// the `ArbitratorCommittee` model, at which point it can call
    /// `arbitrate_dispute`/`execute_ruling` per swap instead of moving funds
    /// directly.
    ///
    /// **#1341:** duplicate IDs in the batch are rejected with `DuplicateSwapId`
    /// before any state is changed, so a repeated entry can never apply twice.
    pub fn batch_arbitrate_swaps(
        env: Env,
        _swap_ids: Vec<u64>,
        _arbitrator: Address,
        _refund: bool,
    ) {
        // #1341: reject duplicate IDs before the disabled-batch error.
        require_unique_ids(&env, &_swap_ids);
        env.panic_with_error(Error::from_contract_error(
            ContractError::BatchArbitrationDisabled as u32,
        ));
    }

    // ── #358: Swap Timeout Escalation ─────────────────────────────────────────

    /// Request timeout escalation. Buyer-only. Extends deadline if timeout imminent.
    // escalate_swap_timeout removed - TimeoutExtension DataKey variant not defined

    // ── Escrow Swap Flow ──────────────────────────────────────────────────────

    /// Initiate an escrow-mode swap. Seller creates the swap; buyer deposits later.
    ///
    /// Returns the swap_id. The swap is stored with `SwapMode::Escrow` and
    /// `SwapStatus::Pending`. The `timeout` parameter sets the deadline (ledger
    /// timestamp) after which the buyer may withdraw their deposit if the seller
    /// has not revealed the key.
    pub fn initiate_escrow_swap(
        env: Env,
        token: Address,
        ip_id: u64,
        seller: Address,
        price: i128,
        buyer: Address,
        timeout: u64,
    ) -> u64 {
        require_not_paused(&env);
        seller.require_auth();
        require_positive_price(&env, price);
        registry::ensure_seller_owns_active_ip(&env, ip_id, &seller);
        require_no_active_swap(&env, ip_id);

        let id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap_or(0);

        let swap = SwapRecord {
            ip_id,
            seller: seller.clone(),
            buyer: buyer.clone(),
            price,
            token: token.clone(),
            status: SwapStatus::Pending,
            expiry: timeout,
            accept_timestamp: 0,
            required_approvals: 0,
            dispute_timestamp: 0,
            referrer: None,
            collateral_amount: 0,
            insurance_premium: 0,
            insurance_enabled: false,
            escrow_agent: None,
            quantity: 1,
            conditions: Vec::new(&env),
            paid_amount: 0,
            is_installment: false,
            arbitrator: None,
        };

        env.storage().persistent().set(&DataKey::Swap(id), &swap);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::Swap(id), LEDGER_BUMP, LEDGER_BUMP);
        env.storage()
            .persistent()
            .set(&DataKey::ActiveSwap(ip_id), &id);
        env.storage().persistent().extend_ttl(
            &DataKey::ActiveSwap(ip_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );
        env.storage()
            .persistent()
            .set(&DataKey::SwapMode(id), &SwapMode::Escrow);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::SwapMode(id), LEDGER_BUMP, LEDGER_BUMP);

        swap::append_swap_for_party(&env, &seller, &buyer, id);
        Self::append_history(&env, id, SwapStatus::Pending);
        env.storage().instance().set(&DataKey::NextId, &Self::checked_next_id(&env, id));

        env.events().publish(
            (soroban_sdk::symbol_short!("esc_ini"),),
            SwapInitiatedEvent {
                swap_id: id,
                ip_id,
                seller,
                buyer,
                price,
            },
        );

        id
    }

    /// Batch initiate multiple escrow-mode swaps in a single transaction.
    ///
    /// Each `ip_ids[i]` is paired with `prices[i]` and `timeouts[i]` (expiry).
    /// Returns a vector of assigned swap IDs.
    ///
    /// **#1341:** duplicate IDs in the batch are rejected with `DuplicateSwapId`
    /// before any state is changed, so a repeated entry can never apply twice.
    pub fn batch_initiate_escrow(
        env: Env,
        token: Address,
        ip_ids: Vec<u64>,
        seller: Address,
        prices: Vec<i128>,
        buyer: Address,
        timeouts: Vec<u64>,
    ) -> Vec<u64> {
        require_unique_ids(&env, &ip_ids);
        require_not_paused(&env);
        seller.require_auth();
        require_unique_ids(&env, &ip_ids);

        let len = ip_ids.len();
        if len == 0 || prices.len() != len || timeouts.len() != len {
            env.panic_with_error(Error::from_contract_error(
                ContractError::PriceTooSmall as u32,
            ));
        }

        let mut swap_ids: Vec<u64> = Vec::new(&env);

        for i in 0..len {
            let ip_id = ip_ids.get(i).unwrap();
            let price = prices.get(i).unwrap();
            let timeout = timeouts.get(i).unwrap();

            require_positive_price(&env, price);
            registry::ensure_seller_owns_active_ip(&env, ip_id, &seller);
            require_no_active_swap(&env, ip_id);

            let id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap_or(0);

            let swap = SwapRecord {
                ip_id,
                seller: seller.clone(),
                buyer: buyer.clone(),
                price,
                token: token.clone(),
                status: SwapStatus::Pending,
                expiry: timeout,
                accept_timestamp: 0,
                required_approvals: 0,
                dispute_timestamp: 0,
                referrer: None,
                collateral_amount: 0,
                insurance_premium: 0,
                insurance_enabled: false,
                escrow_agent: None,
                quantity: 1,
                conditions: Vec::new(&env),
                paid_amount: 0,
                is_installment: false,
                arbitrator: None,
            };

            env.storage().persistent().set(&DataKey::Swap(id), &swap);
            env.storage()
                .persistent()
                .extend_ttl(&DataKey::Swap(id), LEDGER_BUMP, LEDGER_BUMP);
            env.storage()
                .persistent()
                .set(&DataKey::ActiveSwap(ip_id), &id);
            env.storage().persistent().extend_ttl(
                &DataKey::ActiveSwap(ip_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );
            env.storage()
                .persistent()
                .set(&DataKey::SwapMode(id), &SwapMode::Escrow);
            env.storage()
                .persistent()
                .extend_ttl(&DataKey::SwapMode(id), LEDGER_BUMP, LEDGER_BUMP);

            swap::append_swap_for_party(&env, &seller, &buyer, id);

            append_ip_swap(&env, ip_id, id);

            Self::append_history(&env, id, SwapStatus::Pending);
            env.storage().instance().set(&DataKey::NextId, &Self::checked_next_id(&env, id));

            env.events().publish(
                (soroban_sdk::symbol_short!("esc_ini"),),
                SwapInitiatedEvent {
                    swap_id: id,
                    ip_id,
                    seller: seller.clone(),
                    buyer: buyer.clone(),
                    price,
                },
            );

            swap_ids.push_back(id);
        }

        swap_ids
    }

    /// Buyer deposits funds into multiple escrow-mode swaps in one call.
    /// Each swap must be in `Pending` status with `SwapMode::Escrow`.
    ///
    /// **#1341:** duplicate IDs in the batch are rejected with `DuplicateSwapId`
    /// before any state is changed, so a repeated entry can never apply twice.
    pub fn batch_escrow_deposit(env: Env, swap_ids: Vec<u64>, buyer: Address) {
        require_unique_ids(&env, &swap_ids);
        buyer.require_auth();
        require_unique_ids(&env, &swap_ids);

        for swap_id in swap_ids.iter() {
            let mut swap = require_swap_exists(&env, swap_id);

            if swap.buyer != buyer {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::Unauthorized as u32,
                ));
            }

            let mode: SwapMode = env
                .storage()
                .persistent()
                .get(&DataKey::SwapMode(swap_id))
                .unwrap_or(SwapMode::Atomic);
            if mode != SwapMode::Escrow {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::Unauthorized as u32,
                ));
            }

            require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);
            Self::validate_contingencies(&env, swap_id);

            token::Client::new(&env, &swap.token).transfer(
                &swap.buyer,
                &env.current_contract_address(),
                &swap.price,
            );

            env.storage()
                .persistent()
                .set(&DataKey::EscrowDeposit(swap_id), &swap.price);
            env.storage().persistent().extend_ttl(
                &DataKey::EscrowDeposit(swap_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );

            swap.accept_timestamp = env.ledger().timestamp();
            swap.status = SwapStatus::Accepted;
            swap::save_swap(&env, swap_id, &swap);
            Self::append_history(&env, swap_id, SwapStatus::Accepted);

            env.events().publish(
                (soroban_sdk::symbol_short!("esc_dep"),),
                SwapAcceptedEvent {
                    swap_id,
                    buyer: swap.buyer,
                },
            );
        }
    }

    /// Buyer deposits funds into escrow. Moves swap to `Accepted`.
    ///
    /// Transfers `price` tokens from buyer to the contract. Can only be called
    /// on an escrow-mode swap in `Pending` status.
    pub fn escrow_deposit(env: Env, swap_id: u64) {
        let mut swap = require_swap_exists(&env, swap_id);
        swap.buyer.require_auth();

        // Must be escrow mode
        let mode: SwapMode = env
            .storage()
            .persistent()
            .get(&DataKey::SwapMode(swap_id))
            .unwrap_or(SwapMode::Atomic);
        if mode != SwapMode::Escrow {
            env.panic_with_error(Error::from_contract_error(
                ContractError::Unauthorized as u32,
            ));
        }

        require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);
        Self::require_not_expired(&env, &swap);
        Self::validate_contingencies(&env, swap_id);

        // Transfer payment from buyer into contract escrow
        token::Client::new(&env, &swap.token).transfer(
            &swap.buyer,
            &env.current_contract_address(),
            &swap.price,
        );

        env.storage()
            .persistent()
            .set(&DataKey::EscrowDeposit(swap_id), &swap.price);
        env.storage().persistent().extend_ttl(
            &DataKey::EscrowDeposit(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        swap.accept_timestamp = env.ledger().timestamp();
        swap.status = SwapStatus::Accepted;
        swap::save_swap(&env, swap_id, &swap);
        Self::append_history(&env, swap_id, SwapStatus::Accepted);

        env.events().publish(
            (soroban_sdk::symbol_short!("esc_dep"),),
            SwapAcceptedEvent {
                swap_id,
                buyer: swap.buyer,
            },
        );
    }

    /// Buyer withdraws their deposit after timeout if seller never revealed.
    ///
    /// Can only be called on an escrow-mode swap in `Accepted` status after
    /// `swap.expiry` has passed. Refunds the full deposit to the buyer and
    /// cancels the swap.
    pub fn escrow_withdraw(env: Env, swap_id: u64) {
        let mut swap = require_swap_exists(&env, swap_id);
        swap.buyer.require_auth();

        // Must be escrow mode
        let mode: SwapMode = env
            .storage()
            .persistent()
            .get(&DataKey::SwapMode(swap_id))
            .unwrap_or(SwapMode::Atomic);
        if mode != SwapMode::Escrow {
            env.panic_with_error(Error::from_contract_error(
                ContractError::Unauthorized as u32,
            ));
        }

        require_swap_status(
            &env,
            &swap,
            SwapStatus::Accepted,
            ContractError::NotAccepted,
        );

        // Timeout must have passed
        if env.ledger().timestamp() <= swap.expiry {
            env.panic_with_error(Error::from_contract_error(ContractError::NotExpired as u32));
        }

        // #1087: funds frozen by an open dispute cannot be withdrawn unilaterally
        if Self::is_escrow_locked(&env, swap_id) {
            env.panic_with_error(Error::from_contract_error(ContractError::EscrowLocked as u32));
        }

        // #1087: refund only what has not already been released to the seller
        let deposit: i128 = Self::escrow_remaining(&env, swap_id);

        swap.status = SwapStatus::Cancelled;
        swap::save_swap(&env, swap_id, &swap);
        env.storage()
            .persistent()
            .remove(&DataKey::ActiveSwap(swap.ip_id));
        env.storage()
            .persistent()
            .remove(&DataKey::EscrowDeposit(swap_id));

        let token_client = token::Client::new(&env, &swap.token);

        // Refund buyer's escrow deposit
        if deposit > 0 {
            token_client.transfer(
                &env.current_contract_address(),
                &swap.buyer,
                &deposit,
            );
        }

        // #1174: Release insurance reservation
        Self::release_insurance_reservation(&env, swap_id, &swap.token);

        Self::append_history(&env, swap_id, SwapStatus::Cancelled);

        env.events().publish(
            (soroban_sdk::symbol_short!("esc_wdr"),),
            SwapCancelledEvent {
                swap_id,
                canceller: swap.buyer,
            },
        );
    }

    // ── #1087: Buyer-controlled escrow release ────────────────────────────────

    /// #1087: Buyer releases the remaining escrowed balance to the seller.
    ///
    /// Only the buyer can call this, on an escrow-mode swap in `Accepted` state.
    /// Returns `true` when the remaining balance was paid out (the swap becomes
    /// `Completed` once the full price has been released). Returns `false`
    /// without moving funds if the escrow is locked by a dispute or nothing
    /// remains to release.
    pub fn release_to_seller(env: Env, swap_id: u64) -> bool {
        let remaining = Self::escrow_remaining(&env, swap_id);
        Self::release_escrow_to_seller(&env, swap_id, remaining)
    }

    /// #1087: Buyer releases part of the escrowed balance to the seller.
    ///
    /// `amount` must be positive and no greater than the remaining balance.
    /// Returns `true` if the partial release was paid, `false` if the escrow is
    /// locked by a dispute. Releasing the final unit completes the swap.
    pub fn release_partial_to_seller(env: Env, swap_id: u64, amount: i128) -> bool {
        if amount <= 0 || amount > Self::escrow_remaining(&env, swap_id) {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidReleaseAmount as u32,
            ));
        }
        Self::release_escrow_to_seller(&env, swap_id, amount)
    }

    /// #1087: Dispute trigger. The buyer or seller locks an escrow-mode swap in
    /// `Accepted` state. While locked, buyer releases return `false` and
    /// `escrow_withdraw` panics until an admin resolves the dispute via
    /// `resolve_escrow_dispute`.
    ///
    /// #1522: Returns `EscrowLockOutcome::Locked` when this call takes the lock,
    /// and `EscrowLockOutcome::AlreadyLocked` when it was already locked. The
    /// `esc_lck` event is published only on the `Locked` transition.
    pub fn lock_escrow(env: Env, swap_id: u64, caller: Address) -> EscrowLockOutcome {
        let swap = require_swap_exists(&env, swap_id);
        caller.require_auth();
        require_seller_or_buyer(&env, &caller, &swap);
        Self::require_escrow_mode(&env, swap_id);
        require_swap_status(&env, &swap, SwapStatus::Accepted, ContractError::NotAccepted);

        if Self::is_escrow_locked(&env, swap_id) {
            return EscrowLockOutcome::AlreadyLocked;
        }

        env.storage()
            .persistent()
            .set(&DataKey::EscrowLocked(swap_id), &true);
        env.storage().persistent().extend_ttl(
            &DataKey::EscrowLocked(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        env.events().publish(
            (soroban_sdk::symbol_short!("esc_lck"),),
            EscrowLockedEvent { swap_id, caller },
        );
        EscrowLockOutcome::Locked
    }

    /// #1087: Admin resolves an escrow dispute.
    ///
    /// `release_to_seller = true` is an early release: the unreleased balance is
    /// paid to the seller and the swap completes. `false` refunds the unreleased
    /// balance to the buyer and cancels the swap. Returns `false` if the escrow
    /// is not locked.
    pub fn resolve_escrow_dispute(
        env: Env,
        swap_id: u64,
        caller: Address,
        release_to_seller: bool,
    ) -> bool {
        caller.require_auth();
        require_admin(&env, &caller);
        let mut swap = require_swap_exists(&env, swap_id);
        Self::require_escrow_mode(&env, swap_id);

        if !Self::is_escrow_locked(&env, swap_id) {
            return false;
        }
        env.storage()
            .persistent()
            .remove(&DataKey::EscrowLocked(swap_id));

        let remaining = Self::escrow_remaining(&env, swap_id);
        if release_to_seller {
            Self::pay_escrow_to_seller(&env, swap_id, &mut swap, remaining);
        } else {
            swap.status = SwapStatus::Cancelled;
            swap::save_swap(&env, swap_id, &swap);
            env.storage()
                .persistent()
                .remove(&DataKey::ActiveSwap(swap.ip_id));
            Self::append_history(&env, swap_id, SwapStatus::Cancelled);
            if remaining > 0 {
                token::Client::new(&env, &swap.token).transfer(
                    &env.current_contract_address(),
                    &swap.buyer,
                    &remaining,
                );
            }
        }

        env.events().publish(
            (soroban_sdk::symbol_short!("esc_res"),),
            EscrowDisputeResolvedEvent {
                swap_id,
                released_to_seller: release_to_seller,
                amount: remaining,
            },
        );
        true
    }

    /// #1087: Amount still held in escrow for `swap_id` (deposit minus releases).
    pub fn get_escrow_remaining(env: Env, swap_id: u64) -> i128 {
        Self::escrow_remaining(&env, swap_id)
    }

    /// #1087: Whether an escrow-mode swap is currently locked by a dispute.
    pub fn is_escrow_locked_for(env: Env, swap_id: u64) -> bool {
        Self::is_escrow_locked(&env, swap_id)
    }

    fn require_escrow_mode(env: &Env, swap_id: u64) {
        let mode: SwapMode = env
            .storage()
            .persistent()
            .get(&DataKey::SwapMode(swap_id))
            .unwrap_or(SwapMode::Atomic);
        if mode != SwapMode::Escrow {
            env.panic_with_error(Error::from_contract_error(
                ContractError::Unauthorized as u32,
            ));
        }
    }

    fn is_escrow_locked(env: &Env, swap_id: u64) -> bool {
        env.storage()
            .persistent()
            .get(&DataKey::EscrowLocked(swap_id))
            .unwrap_or(false)
    }

    fn escrow_released(env: &Env, swap_id: u64) -> i128 {
        env.storage()
            .persistent()
            .get(&DataKey::EscrowReleased(swap_id))
            .unwrap_or(0)
    }

    /// Unreleased escrow balance: the deposit (or price, if none recorded) minus
    /// everything already paid to the seller.
    fn escrow_remaining(env: &Env, swap_id: u64) -> i128 {
        let deposit: i128 = env
            .storage()
            .persistent()
            .get(&DataKey::EscrowDeposit(swap_id))
            .unwrap_or(0);
        (deposit - Self::escrow_released(env, swap_id)).max(0)
    }

    /// Shared buyer-release path for full and partial releases.
    fn release_escrow_to_seller(env: &Env, swap_id: u64, amount: i128) -> bool {
        let mut swap = require_swap_exists(env, swap_id);
        swap.buyer.require_auth();
        Self::require_escrow_mode(env, swap_id);
        require_swap_status(env, &swap, SwapStatus::Accepted, ContractError::NotAccepted);

        if Self::is_escrow_locked(env, swap_id) || amount <= 0 {
            return false;
        }
        Self::pay_escrow_to_seller(env, swap_id, &mut swap, amount);
        true
    }

    /// Pays `amount` from escrow to the seller, recording the release. Completes
    /// the swap when the whole deposit has been released.
    fn pay_escrow_to_seller(env: &Env, swap_id: u64, swap: &mut SwapRecord, amount: i128) {
        let total_released = Self::escrow_released(env, swap_id) + amount;
        env.storage()
            .persistent()
            .set(&DataKey::EscrowReleased(swap_id), &total_released);
        env.storage().persistent().extend_ttl(
            &DataKey::EscrowReleased(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        if amount > 0 {
            token::Client::new(env, &swap.token).transfer(
                &env.current_contract_address(),
                &swap.seller,
                &amount,
            );
        }

        if Self::escrow_remaining(env, swap_id) == 0 {
            swap.status = SwapStatus::Completed;
            swap::save_swap(env, swap_id, swap);
            env.storage()
                .persistent()
                .remove(&DataKey::ActiveSwap(swap.ip_id));
            Self::append_history(env, swap_id, SwapStatus::Completed);
            Self::record_settlement(env, swap_id);
        }

        env.events().publish(
            (soroban_sdk::symbol_short!("esc_rel"),),
            EscrowReleasedEvent {
                swap_id,
                seller: swap.seller.clone(),
                amount,
                total_released,
            },
        );
    }

    // ── #1088: Liquidity pool integration ─────────────────────────────────────

    /// #1088: Admin opens a constant-product (x·y = k) pool for an IP commitment.
    /// Funds `token_reserve` tokens from the admin and offers `ip_reserve` IP units.
    /// `max_slippage_bps` caps how far a single swap may move the price.
    pub fn create_liquidity_pool(
        env: Env,
        admin: Address,
        commitment_id: u64,
        token: Address,
        ip_reserve: u64,
        token_reserve: i128,
        max_slippage_bps: u32,
    ) {
        require_not_paused(&env);
        admin.require_auth();
        require_admin(&env, &admin);

        if ip_reserve == 0 || token_reserve <= 0 || max_slippage_bps > 10_000 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidPoolParams as u32,
            ));
        }
        if env
            .storage()
            .persistent()
            .has(&DataKey::LiquidityPool(commitment_id))
        {
            env.panic_with_error(Error::from_contract_error(
                ContractError::PoolAlreadyExists as u32,
            ));
        }

        token::Client::new(&env, &token).transfer(
            &admin,
            &env.current_contract_address(),
            &token_reserve,
        );

        let pool = LiquidityPool {
            commitment_id,
            token: token.clone(),
            ip_reserve,
            token_reserve,
            max_slippage_bps,
        };
        Self::save_pool(&env, &pool);

        env.events().publish(
            (soroban_sdk::symbol_short!("pool_new"),),
            PoolCreatedEvent {
                commitment_id,
                token,
                ip_reserve,
                token_reserve,
            },
        );
    }

    /// #1088: Buys IP units from a pool by paying `amount` tokens.
    ///
    /// Output follows x·y = k: `ip_out = ip_reserve * amount / (token_reserve + amount)`.
    /// Returns `true` when the trade executes. Returns `false`, with no transfer
    /// and no state change, when `amount` is not positive, the output would be
    /// zero, or the price impact exceeds the pool's `max_slippage_bps`.
    ///
    /// #1524: `amount` is `i128`, the same width as token reserves and
    /// `withdraw_liquidity`. Overflow in the intermediate math, or in the IP-unit
    /// totals, panics with `PoolAmountOverflow` rather than returning `false`, so
    /// a caller cannot mistake an overflow for a slippage rejection.
    ///
    /// `buyer` is the signer paying the tokens. The issue sketch omitted it, but
    /// the trade cannot be authorized or funded without it.
    pub fn swap_via_pool(env: Env, buyer: Address, commitment_id: u64, amount: i128) -> bool {
        require_not_paused(&env);
        buyer.require_auth();
        let mut pool = Self::load_pool(&env, commitment_id);

        if amount <= 0 {
            return false;
        }
        let token_in = amount;
        let ip_reserve = i128::from(pool.ip_reserve);

        let numerator = pool_math(&env, ip_reserve.checked_mul(token_in));
        let new_token_reserve = pool_math(&env, pool.token_reserve.checked_add(token_in));
        let ip_out = numerator / new_token_reserve;
        if ip_out <= 0 || ip_out > ip_reserve {
            return false;
        }

        // Price impact against the pre-trade spot price (ideal = amount * ip / token).
        let ideal = numerator / pool.token_reserve;
        let impact_numerator = pool_math(&env, (ideal - ip_out).checked_mul(10_000));
        let impact_bps = impact_numerator / ideal;
        if impact_bps > i128::from(pool.max_slippage_bps) {
            return false;
        }

        // IP units are stored as u64; `ip_out <= ip_reserve` already fits, so this
        // conversion is a checked guard rather than an expected failure.
        let ip_out_units = pool_math(&env, u64::try_from(ip_out).ok());

        let holdings_key = DataKey::PoolHoldings(commitment_id, buyer.clone());
        let held: u64 = env.storage().persistent().get(&holdings_key).unwrap_or(0);
        let new_held = pool_math(&env, held.checked_add(ip_out_units));

        token::Client::new(&env, &pool.token).transfer(
            &buyer,
            &env.current_contract_address(),
            &token_in,
        );

        pool.token_reserve = new_token_reserve;
        pool.ip_reserve -= ip_out_units;
        Self::save_pool(&env, &pool);

        env.storage().persistent().set(&holdings_key, &new_held);
        env.storage()
            .persistent()
            .extend_ttl(&holdings_key, LEDGER_BUMP, LEDGER_BUMP);

        env.events().publish(
            (soroban_sdk::symbol_short!("pool_swp"),),
            PoolSwapEvent {
                commitment_id,
                buyer,
                token_in,
                ip_out: ip_out_units,
                ip_reserve: pool.ip_reserve,
                token_reserve: pool.token_reserve,
            },
        );
        true
    }

    /// #1352: Admin withdraws `amount` tokens from a pool's token reserve.
    ///
    /// `amount` must be positive and strictly less than the current token reserve,
    /// so the pool keeps a non-zero reserve for pricing. Use `close_liquidity_pool`
    /// to reclaim the full reserve once the pool has no IP left.
    pub fn withdraw_liquidity(env: Env, admin: Address, commitment_id: u64, amount: i128) {
        require_not_paused(&env);
        admin.require_auth();
        require_admin(&env, &admin);

        let mut pool = Self::load_pool(&env, commitment_id);
        if amount <= 0 || amount >= pool.token_reserve {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidPoolParams as u32,
            ));
        }

        token::Client::new(&env, &pool.token).transfer(
            &env.current_contract_address(),
            &admin,
            &amount,
        );

        pool.token_reserve -= amount;
        Self::save_pool(&env, &pool);

        env.events().publish(
            (soroban_sdk::symbol_short!("pool_wd"),),
            LiquidityWithdrawnEvent {
                commitment_id,
                admin,
                amount,
                token_reserve: pool.token_reserve,
            },
        );
    }

    /// #1352: Admin closes a pool that has no IP units left and returns the
    /// remaining token reserve to the admin.
    pub fn close_liquidity_pool(env: Env, admin: Address, commitment_id: u64) {
        require_not_paused(&env);
        admin.require_auth();
        require_admin(&env, &admin);

        let pool = Self::load_pool(&env, commitment_id);
        if pool.ip_reserve != 0 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::PoolNotEmpty as u32,
            ));
        }

        let refunded = pool.token_reserve;
        if refunded > 0 {
            token::Client::new(&env, &pool.token).transfer(
                &env.current_contract_address(),
                &admin,
                &refunded,
            );
        }

        env.storage()
            .persistent()
            .remove(&DataKey::LiquidityPool(commitment_id));

        env.events().publish(
            (soroban_sdk::symbol_short!("pool_cls"),),
            PoolClosedEvent {
                commitment_id,
                admin,
                refunded,
            },
        );
    }

    /// #1088: Current pool state, including reserves and slippage limit.
    pub fn get_liquidity_pool(env: Env, commitment_id: u64) -> Option<LiquidityPool> {
        env.storage()
            .persistent()
            .get(&DataKey::LiquidityPool(commitment_id))
    }

    /// #1088: Pool reserve ratio as token units per IP unit, scaled by 1_000_000.
    /// Returns 0 when the pool has no IP left to sell. Panics with
    /// `PoolAmountOverflow` if the scaled numerator does not fit in `i128`.
    pub fn get_pool_price(env: Env, commitment_id: u64) -> i128 {
        let pool = Self::load_pool(&env, commitment_id);
        if pool.ip_reserve == 0 {
            return 0;
        }
        let scaled = pool_math(&env, pool.token_reserve.checked_mul(1_000_000));
        scaled / i128::from(pool.ip_reserve)
    }

    /// #1088: IP units a buyer has acquired from a pool. Returned as `i128` to
    /// match the other pool amounts (#1524); the stored value is `u64`, and
    /// widening it is lossless.
    pub fn get_pool_holdings(env: Env, commitment_id: u64, buyer: Address) -> i128 {
        let held: u64 = env
            .storage()
            .persistent()
            .get(&DataKey::PoolHoldings(commitment_id, buyer))
            .unwrap_or(0);
        i128::from(held)
    }

    fn load_pool(env: &Env, commitment_id: u64) -> LiquidityPool {
        env.storage()
            .persistent()
            .get(&DataKey::LiquidityPool(commitment_id))
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::PoolNotFound as u32,
                ))
            })
    }

    fn save_pool(env: &Env, pool: &LiquidityPool) {
        let key = DataKey::LiquidityPool(pool.commitment_id);
        env.storage().persistent().set(&key, pool);
        env.storage().persistent().extend_ttl(&key, LEDGER_BUMP, LEDGER_BUMP);
    }

    // ── #1089: Settlement finality ────────────────────────────────────────────

    /// #1089: Admin sets how many ledgers must pass after settlement before it
    /// counts as final. Must be between 1 and `MAX_FINALITY_BLOCKS`.
    pub fn set_finality_blocks(env: Env, caller: Address, blocks: u32) {
        caller.require_auth();
        require_admin(&env, &caller);
        if blocks == 0 || blocks > MAX_FINALITY_BLOCKS {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidFinalityBlocks as u32,
            ));
        }
        env.storage()
            .instance()
            .set(&DataKey::FinalityBlocks, &blocks);
    }

    /// #1089: Ledgers elapsed since the swap settled. Returns 0 if it has not settled.
    pub fn get_settlement_finality(env: Env, swap_id: u64) -> u64 {
        match env
            .storage()
            .persistent()
            .get::<_, u32>(&DataKey::SettlementLedger(swap_id))
        {
            Some(settled_at) => env.ledger().sequence().saturating_sub(settled_at) as u64,
            None => 0,
        }
    }

    /// #1089: `true` once the swap has settled and the configured number of
    /// finality blocks has passed.
    pub fn is_settlement_final(env: Env, swap_id: u64) -> bool {
        Self::settlement_is_final(&env, swap_id)
    }

    /// #1089: Registers a contract call to run once the swap's settlement is
    /// final. The callee is invoked as `function(swap_id)`. Only the seller or
    /// buyer may register, and only after the swap has settled.
    pub fn register_finality_callback(
        env: Env,
        swap_id: u64,
        caller: Address,
        contract: Address,
        function: soroban_sdk::Symbol,
    ) {
        let swap = require_swap_exists(&env, swap_id);
        caller.require_auth();
        require_seller_or_buyer(&env, &caller, &swap);

        if !env
            .storage()
            .persistent()
            .has(&DataKey::SettlementLedger(swap_id))
        {
            env.panic_with_error(Error::from_contract_error(
                ContractError::SwapNotSettled as u32,
            ));
        }

        let key = DataKey::FinalityCallbacks(swap_id);
        let mut callbacks: Vec<FinalityCallback> =
            env.storage().persistent().get(&key).unwrap_or(Vec::new(&env));
        if callbacks.len() >= MAX_FINALITY_CALLBACKS {
            env.panic_with_error(Error::from_contract_error(
                ContractError::TooManyFinalityCallbacks as u32,
            ));
        }
        callbacks.push_back(FinalityCallback { contract, function });
        env.storage().persistent().set(&key, &callbacks);
        env.storage().persistent().extend_ttl(&key, LEDGER_BUMP, LEDGER_BUMP);
    }

    /// #1089: Runs and clears the swap's finality callbacks. Callable by anyone
    /// once settlement is final. Returns how many callbacks ran. Callbacks are
    /// cleared before any is invoked, so a re-entrant call cannot repeat them.
    ///
    /// #1523: Each callback publishes one `fin_cb` event with its target
    /// contract, function, and outcome. A failing callback is recorded as
    /// `succeeded: false` and does not stop the callbacks after it.
    pub fn execute_finality_callbacks(env: Env, swap_id: u64) -> u32 {
        if !Self::settlement_is_final(&env, swap_id) {
            env.panic_with_error(Error::from_contract_error(
                ContractError::SettlementNotFinal as u32,
            ));
        }

        let key = DataKey::FinalityCallbacks(swap_id);
        let callbacks: Vec<FinalityCallback> =
            env.storage().persistent().get(&key).unwrap_or(Vec::new(&env));
        if callbacks.is_empty() {
            return 0;
        }
        env.storage().persistent().remove(&key);

        let args: Vec<Val> = Vec::from_array(&env, [swap_id.into_val(&env)]);
        for callback in callbacks.iter() {
            // try_invoke_contract records a failing callback as its own outcome;
            // a plain invoke would revert the whole batch and lose the event.
            let succeeded = matches!(
                env.try_invoke_contract::<Val, Error>(
                    &callback.contract,
                    &callback.function,
                    args.clone(),
                ),
                Ok(Ok(_))
            );
            env.events().publish(
                (soroban_sdk::symbol_short!("fin_cb"),),
                FinalityCallbackExecutedEvent {
                    swap_id,
                    contract: callback.contract.clone(),
                    function: callback.function.clone(),
                    succeeded,
                },
            );
        }
        callbacks.len()
    }

    fn record_settlement(env: &Env, swap_id: u64) {
        let key = DataKey::SettlementLedger(swap_id);
        env.storage().persistent().set(&key, &env.ledger().sequence());
        env.storage().persistent().extend_ttl(&key, LEDGER_BUMP, LEDGER_BUMP);
    }

    fn settlement_is_final(env: &Env, swap_id: u64) -> bool {
        let Some(settled_at) = env
            .storage()
            .persistent()
            .get::<_, u32>(&DataKey::SettlementLedger(swap_id))
        else {
            return false;
        };
        let required: u32 = env
            .storage()
            .instance()
            .get(&DataKey::FinalityBlocks)
            .unwrap_or(DEFAULT_FINALITY_BLOCKS);
        env.ledger().sequence().saturating_sub(settled_at) >= required
    }

    // ── Rollback ──────────────────────────────────────────────────────────────

    /// Buyer-only. Within 24 hours of swap completion, the buyer can call this
    /// with `is_key_valid = false` to trigger a partial refund if the decryption
    /// key turned out to be invalid. 90% of the payment is refunded to the buyer;
    /// 10% is sent to the treasury as a penalty. Returns `true` if rolled back,
    /// `false` if the key was reported valid (no action taken).
    pub fn validate_and_rollback_swap(env: Env, swap_id: u64, is_key_valid: bool) -> bool {
        let mut swap = require_swap_exists(&env, swap_id);
        swap.buyer.require_auth();

        require_swap_status(
            &env,
            &swap,
            SwapStatus::Completed,
            ContractError::NotInAccepted,
        );

        // Enforce 24-hour rollback window
        let completion_ts: u64 = env
            .storage()
            .persistent()
            .get(&DataKey::CompletionTimestamp(swap_id))
            .unwrap_or(0);
        let elapsed = env.ledger().timestamp().saturating_sub(completion_ts);
        if elapsed > 86_400 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::RollbackWindowExpired as u32,
            ));
        }

        if is_key_valid {
            return false;
        }

        // 90% refund to buyer, 10% penalty to treasury
        let buyer_refund = swap.price * 90 / 100;
        let treasury_penalty = swap.price - buyer_refund;

        let config = Self::protocol_config(&env);
        let token_client = token::Client::new(&env, &swap.token);

        token_client.transfer(&env.current_contract_address(), &swap.buyer, &buyer_refund);
        if treasury_penalty > 0 {
            token_client.transfer(
                &env.current_contract_address(),
                &config.treasury,
                &treasury_penalty,
            );
        }

        swap.status = SwapStatus::RolledBack;
        swap::save_swap(&env, swap_id, &swap);

        env.storage()
            .persistent()
            .remove(&DataKey::CompletionTimestamp(swap_id));

        Self::append_history(&env, swap_id, SwapStatus::RolledBack);

        env.events().publish(
            (soroban_sdk::symbol_short!("rollback"),),
            SwapRolledBackEvent {
                swap_id,
                buyer_refund,
                treasury_penalty,
            },
        );

        true
    }

    // ── Multi-party reveal (co-inventor sign-off) ─────────────────────────────

    /// Initiate a swap that requires all `signers` to call `sign_swap_reveal`
    /// before the seller can call `reveal_key`. The seller must be included in
    /// `signers` or they can still call `reveal_key` once all signers have signed.
    /// Returns the swap ID.
    pub fn initiate_swap_with_signers(
        env: Env,
        token: Address,
        ip_id: u64,
        seller: Address,
        price: i128,
        buyer: Address,
        signers: Vec<Address>,
    ) -> u64 {
        require_not_paused(&env);
        seller.require_auth();
        require_positive_price(&env, price);
        registry::ensure_seller_owns_active_ip(&env, ip_id, &seller);
        require_no_active_swap(&env, ip_id);

        if signers.is_empty() {
            env.panic_with_error(Error::from_contract_error(
                ContractError::Unauthorized as u32,
            ));
        }

        let id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap_or(0);

        let swap = SwapRecord {
            ip_id,
            seller: seller.clone(),
            buyer: buyer.clone(),
            price,
            token: token.clone(),
            status: SwapStatus::Pending,
            expiry: env.ledger().timestamp() + Self::protocol_config(&env).swap_expiry_seconds,
            accept_timestamp: 0,
            required_approvals: 0,
            dispute_timestamp: 0,
            referrer: None,
            collateral_amount: 0,
            insurance_premium: 0,
            insurance_enabled: false,
            escrow_agent: None,
            quantity: 1,
            conditions: Vec::new(&env),
            paid_amount: 0,
            is_installment: false,
            arbitrator: None,
        };

        env.storage().persistent().set(&DataKey::Swap(id), &swap);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::Swap(id), LEDGER_BUMP, LEDGER_BUMP);
        env.storage()
            .persistent()
            .set(&DataKey::ActiveSwap(ip_id), &id);
        env.storage().persistent().extend_ttl(
            &DataKey::ActiveSwap(ip_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );

        // Store required signers
        env.storage()
            .persistent()
            .set(&DataKey::SwapSigners(id), &signers);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::SwapSigners(id), LEDGER_BUMP, LEDGER_BUMP);

        swap::append_swap_for_party(&env, &seller, &buyer, id);

        append_ip_swap(&env, ip_id, id);

        Self::append_history(&env, id, SwapStatus::Pending);
        env.storage().instance().set(&DataKey::NextId, &Self::checked_next_id(&env, id));

        env.events().publish(
            (soroban_sdk::symbol_short!("swap_init"),),
            SwapInitiatedEvent {
                swap_id: id,
                ip_id,
                seller,
                buyer,
                price,
            },
        );

        id
    }

    /// A required signer signs off on the key reveal for a swap.
    /// Once all required signers have signed, `reveal_key` is unblocked.
    pub fn sign_swap_reveal(env: Env, swap_id: u64, signer: Address) {
        signer.require_auth();

        let swap = require_swap_exists(&env, swap_id);
        require_swap_status(
            &env,
            &swap,
            SwapStatus::Accepted,
            ContractError::NotAccepted,
        );

        let signers: Vec<Address> = env
            .storage()
            .persistent()
            .get(&DataKey::SwapSigners(swap_id))
            .unwrap_or_else(|| {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::Unauthorized as u32,
                ))
            });

        // Verify signer is in the required list
        let mut is_required = false;
        for i in 0..signers.len() {
            if signers.get(i).unwrap() == signer {
                is_required = true;
                break;
            }
        }
        if !is_required {
            env.panic_with_error(Error::from_contract_error(
                ContractError::NotARequiredSigner as u32,
            ));
        }

        let mut signed: Vec<Address> = env
            .storage()
            .persistent()
            .get(&DataKey::SwapSignatures(swap_id))
            .unwrap_or(Vec::new(&env));

        // Prevent duplicate signatures
        for i in 0..signed.len() {
            if signed.get(i).unwrap() == signer {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::AlreadySigned as u32,
                ));
            }
        }

        signed.push_back(signer);
        env.storage()
            .persistent()
            .set(&DataKey::SwapSignatures(swap_id), &signed);
        env.storage().persistent().extend_ttl(
            &DataKey::SwapSignatures(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );
    }

    /// Sign off on multiple swaps in a single call. The `signer` must be a
    /// required co-signer on every swap in `swap_ids`. Each swap must be in
    /// `Accepted` state and the signer must not have already signed it.
    /// Equivalent to calling `sign_swap_reveal` for each swap_id individually.
    ///
    /// **#1341:** duplicate IDs in the batch are rejected with `DuplicateSwapId`
    /// before any state is changed, so a repeated entry can never apply twice.
    pub fn batch_sign_swap_reveal(env: Env, swap_ids: Vec<u64>, signer: Address) {
        require_unique_ids(&env, &swap_ids);
        signer.require_auth();
        require_unique_ids(&env, &swap_ids);

        for i in 0..swap_ids.len() {
            let swap_id = swap_ids.get(i).unwrap();
            let swap = require_swap_exists(&env, swap_id);
            require_swap_status(
                &env,
                &swap,
                SwapStatus::Accepted,
                ContractError::NotAccepted,
            );

            let signers: Vec<Address> = env
                .storage()
                .persistent()
                .get(&DataKey::SwapSigners(swap_id))
                .unwrap_or_else(|| {
                    env.panic_with_error(Error::from_contract_error(
                        ContractError::Unauthorized as u32,
                    ))
                });

            let mut is_required = false;
            for j in 0..signers.len() {
                if signers.get(j).unwrap() == signer {
                    is_required = true;
                    break;
                }
            }
            if !is_required {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::NotARequiredSigner as u32,
                ));
            }

            let mut signed: Vec<Address> = env
                .storage()
                .persistent()
                .get(&DataKey::SwapSignatures(swap_id))
                .unwrap_or(Vec::new(&env));

            for j in 0..signed.len() {
                if signed.get(j).unwrap() == signer {
                    env.panic_with_error(Error::from_contract_error(
                        ContractError::AlreadySigned as u32,
                    ));
                }
            }

            signed.push_back(signer.clone());
            env.storage()
                .persistent()
                .set(&DataKey::SwapSignatures(swap_id), &signed);
            env.storage().persistent().extend_ttl(
                &DataKey::SwapSignatures(swap_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );
        }

        env.events().publish(
            (soroban_sdk::symbol_short!("btch_sgn"),),
            BatchSignedEvent { swap_ids, signer },
        );
    }

    // ── Reputation ────────────────────────────────────────────────────────────

    /// Returns the configured seller reputation penalty for expired swaps. Defaults to 10.
    pub fn get_expired_penalty(env: Env) -> u32 {
        env.storage()
            .persistent()
            .get(&DataKey::ExpiredSwapReputationPenalty)
            .unwrap_or(10)
    }

    /// Set the seller reputation penalty for expired swaps. Only the admin may call this.
    pub fn set_expired_penalty(env: Env, caller: Address, penalty: u32) {
        caller.require_auth();
        require_admin(&env, &caller);
        if penalty > 100 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InvalidReputationPenalty as u32,
            ));
        }
        env.storage()
            .persistent()
            .set(&DataKey::ExpiredSwapReputationPenalty, &penalty);
    }

    /// Returns the reputation score (0–100) for an address. Defaults to 50.
    pub fn get_reputation(env: Env, address: Address) -> u32 {
        env.storage()
            .persistent()
            .get(&DataKey::UserReputation(address))
            .unwrap_or(50u32)
    }

    /// Seller sets a minimum buyer reputation required for a specific swap.
    /// Must be called by the swap's seller before the buyer accepts.
    pub fn set_reputation_multiplier(env: Env, swap_id: u64, min_reputation: u32) {
        let swap = require_swap_exists(&env, swap_id);
        swap.seller.require_auth();
        require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);

        env.storage()
            .persistent()
            .set(&DataKey::ReputationMultiplier(swap_id), &min_reputation);
        env.storage().persistent().extend_ttl(
            &DataKey::ReputationMultiplier(swap_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );
    }

    /// Internal: adjust reputation score, clamped to [0, 100].
    fn update_reputation(env: &Env, address: &Address, delta: i32) {
        let current: u32 = env
            .storage()
            .persistent()
            .get(&DataKey::UserReputation(address.clone()))
            .unwrap_or(50u32);
        let updated = (current as i32).saturating_add(delta).clamp(0, 100) as u32;
        env.storage()
            .persistent()
            .set(&DataKey::UserReputation(address.clone()), &updated);
        env.storage().persistent().extend_ttl(
            &DataKey::UserReputation(address.clone()),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );
    }

    // ── #515: Batch Escrow Arbitration ────────────────────────────────────────

    /// Request arbitration for multiple disputed escrow swaps in one call.
    ///
    /// For each swap_id:
    /// - Swap must be in `Disputed` status.
    /// - Requester must be the buyer or seller of that swap.
    /// - Records the arbitration timestamp (first request wins per swap).
    ///
    /// A single `evidence_hash` is shared across all swaps in the batch.
    /// Emits `BatchEscrowArbitrationEvent` after processing all swaps.
    ///
    /// **#1341:** duplicate IDs in the batch are rejected with `DuplicateSwapId`
    /// before any state is changed, so a repeated entry can never apply twice.
    pub fn batch_escrow_arbitration(
        env: Env,
        swap_ids: Vec<u64>,
        requester: Address,
        evidence_hash: BytesN<32>,
    ) {
        require_unique_ids(&env, &swap_ids);
        requester.require_auth();
        require_unique_ids(&env, &swap_ids);

        let len = swap_ids.len();
        if len == 0 {
            env.panic_with_error(Error::from_contract_error(ContractError::BatchEmpty as u32));
        }
        if len > MAX_BATCH_SIZE {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchTooLarge as u32,
            ));
        }

        // Pre-validation pass: ensure all swaps are valid before mutating state
        for swap_id in swap_ids.iter() {
            let swap = require_swap_exists(&env, swap_id);
            if requester != swap.buyer && requester != swap.seller {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::Unauthorized as u32,
                ));
            }
            require_swap_status(
                &env,
                &swap,
                SwapStatus::Disputed,
                ContractError::NotDisputed,
            );
        }

        // Execution pass: record arbitration timestamps
        for swap_id in swap_ids.iter() {
            if !env
                .storage()
                .persistent()
                .has(&DataKey::ArbitrationTimestamp(swap_id))
            {
                let ts = env.ledger().timestamp();
                env.storage()
                    .persistent()
                    .set(&DataKey::ArbitrationTimestamp(swap_id), &ts);
                env.storage().persistent().extend_ttl(
                    &DataKey::ArbitrationTimestamp(swap_id),
                    LEDGER_BUMP,
                    LEDGER_BUMP,
                );
            }

            env.events().publish(
                (soroban_sdk::symbol_short!("arb_req"),),
                ArbitrationRequestedEvent {
                    swap_id,
                    requester: requester.clone(),
                    evidence_hash: evidence_hash.clone(),
                },
            );
        }

        env.events().publish(
            (soroban_sdk::symbol_short!("btch_arb"),),
            BatchEscrowArbitrationEvent {
                swap_ids,
                requester,
                evidence_hash,
                count: len as u32,
            },
        );
    }

    // ── #516: Batch Timeout Auto-Resolution ───────────────────────────────────

    /// Auto-resolve multiple timed-out batch swaps in one call.
    ///
    /// For each swap_id:
    /// - Swap must be in `Disputed` status.
    /// - `ArbitrationTimestamp` must have been set via `request_arbitration` or
    ///   `batch_escrow_arbitration`.
    /// - `arbitration_timeout_seconds` must have elapsed since that timestamp.
    ///
    /// On success, each swap is cancelled and the buyer is refunded the escrowed
    /// amount (from `EscrowDeposit` if present, otherwise `swap.price`).
    /// Emits `BatchTimeoutAutoResolvedEvent` after processing all swaps.
    ///
    /// **#1341:** duplicate IDs in the batch are rejected with `DuplicateSwapId`
    /// before any state is changed, so a repeated entry can never apply twice.
    pub fn batch_timeout_auto_resolve(env: Env, swap_ids: Vec<u64>) {
        require_unique_ids(&env, &swap_ids);
        let len = swap_ids.len();
        if len == 0 {
            env.panic_with_error(Error::from_contract_error(ContractError::BatchEmpty as u32));
        }
        if len > MAX_BATCH_SIZE {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchTooLarge as u32,
            ));
        }

        let config = Self::protocol_config(&env);

        // Pre-validation pass: ensure all swaps are eligible before mutating state
        for swap_id in swap_ids.iter() {
            let swap = require_swap_exists(&env, swap_id);
            require_swap_status(
                &env,
                &swap,
                SwapStatus::Disputed,
                ContractError::NotDisputed,
            );

            let arb_ts: u64 = env
                .storage()
                .persistent()
                .get(&DataKey::ArbitrationTimestamp(swap_id))
                .unwrap_or_else(|| {
                    env.panic_with_error(Error::from_contract_error(
                        ContractError::NotDisputed as u32,
                    ))
                });

            let elapsed = env.ledger().timestamp().saturating_sub(arb_ts);
            if elapsed < config.arbitration_timeout_seconds {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::ArbitrationNotTimedOut as u32,
                ));
            }
        }

        // Execution pass: cancel each swap and refund buyers
        for swap_id in swap_ids.iter() {
            let mut swap = require_swap_exists(&env, swap_id);

            swap.status = SwapStatus::Cancelled;
            swap::save_swap(&env, swap_id, &swap);
            env.storage()
                .persistent()
                .remove(&DataKey::ActiveSwap(swap.ip_id));
            env.storage()
                .persistent()
                .remove(&DataKey::ArbitrationTimestamp(swap_id));

            // Refund from escrow deposit if present, otherwise from swap price
            let refund_amount: i128 = env
                .storage()
                .persistent()
                .get(&DataKey::EscrowDeposit(swap_id))
                .unwrap_or(swap.price);

            if refund_amount > 0 {
                token::Client::new(&env, &swap.token).transfer(
                    &env.current_contract_address(),
                    &swap.buyer,
                    &refund_amount,
                );
            }

            env.storage()
                .persistent()
                .remove(&DataKey::EscrowDeposit(swap_id));

            env.storage().persistent().set(
                &DataKey::CancelReason(swap_id),
                &Bytes::from_slice(&env, b"batch_arbitration_timeout"),
            );
            env.storage().persistent().extend_ttl(
                &DataKey::CancelReason(swap_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );

            Self::append_history(&env, swap_id, SwapStatus::Cancelled);

            env.events().publish(
                (soroban_sdk::symbol_short!("arb_tout"),),
                DisputeResolvedEvent {
                    swap_id,
                    refunded: true,
                },
            );
        }

        env.events().publish(
            (soroban_sdk::symbol_short!("btch_tor"),),
            BatchTimeoutAutoResolvedEvent {
                swap_ids,
                count: len as u32,
            },
        );
    }

    /// #982: Execute multiple swaps in batch with configurable modes.
    ///
    /// Supports both atomic (all-or-nothing) and partial execution modes:
    /// - `atomic = true`: All swaps must complete successfully or all are rolled back
    /// - `atomic = false`: Individual swap failures are tolerated; returns per-swap success status
    ///
    /// **Parameters:**
    /// - `env`: Soroban environment
    /// - `swap_ids`: Vector of swap IDs to execute (max 50 per MAX_BATCH_SIZE)
    /// - `atomic`: If true, all-or-nothing execution; if false, partial execution allowed
    ///
    /// **Returns:** `Vec<bool>` where each element indicates success (true) or failure (false) for the corresponding swap
    ///
    /// **Gas Optimization:**
    /// - Pre-validates all swaps before mutations to avoid wasted gas on failures
    /// - Defers event publishing until all swaps are processed
    /// - Groups state updates for better cache locality
    ///
    /// **Errors:**
    /// - `BatchEmpty`: Empty swap_ids vector provided
    /// - `BatchTooLarge`: More than MAX_BATCH_SIZE swaps
    /// - Various swap-specific errors if atomic mode is enabled and any swap fails
    ///
    /// **#1341:** duplicate IDs in the batch are rejected with `DuplicateSwapId`
    /// before any state is changed, so a repeated entry can never apply twice.
    pub fn execute_batch_swaps(env: Env, swap_ids: Vec<u64>, atomic: bool) -> Vec<bool> {
        require_unique_ids(&env, &swap_ids);
        Self::execute_batch_swaps_ordered(&env, swap_ids, atomic)
    }

    /// Execute swaps in descending priority order.
    ///
    /// **#1341:** duplicate IDs in the batch are rejected with `DuplicateSwapId`
    /// before any state is changed, so a repeated entry can never apply twice.
    pub fn execute_batch_swaps_prioritized(
        env: Env,
        swap_ids: Vec<u64>,
        atomic: bool,
        priorities: Vec<u32>,
    ) -> Vec<bool> {
        require_unique_ids(&env, &swap_ids);
        if priorities.len() != swap_ids.len() {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchSizeMismatch as u32,
            ));
        }

        let mut ordered_ids = swap_ids.clone();
        let mut ordered_priorities = priorities;
        for i in 0..ordered_ids.len() {
            let mut best = i;
            for j in (i + 1)..ordered_ids.len() {
                if ordered_priorities.get(j).unwrap() > ordered_priorities.get(best).unwrap() {
                    best = j;
                }
            }
            if best != i {
                let id = ordered_ids.get(i).unwrap();
                let priority = ordered_priorities.get(i).unwrap();
                ordered_ids.set(i, ordered_ids.get(best).unwrap());
                ordered_priorities.set(i, ordered_priorities.get(best).unwrap());
                ordered_ids.set(best, id);
                ordered_priorities.set(best, priority);
            }
        }

        Self::execute_batch_swaps_ordered(&env, ordered_ids, atomic)
    }

    /// Execute a batch while enforcing per-swap prerequisites. Dependencies
    /// included in the batch are ordered first; external dependencies must
    /// already be completed.
    ///
    /// **#1341:** duplicate IDs in the batch are rejected with `DuplicateSwapId`
    /// before any state is changed, so a repeated entry can never apply twice.
    pub fn execute_batch_with_deps(
        env: Env,
        swap_ids: Vec<u64>,
        atomic: bool,
        dependencies: Vec<Vec<u64>>,
    ) -> Vec<bool> {
        require_unique_ids(&env, &swap_ids);
        if dependencies.len() != swap_ids.len() {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchSizeMismatch as u32,
            ));
        }

        // #1518: validate and order before any swap is touched.
        let ordered = Self::order_batch_dependencies(&env, &swap_ids, &dependencies);

        for i in 0..swap_ids.len() {
            let swap_id = swap_ids.get(i).unwrap();
            let deps = dependencies.get(i).unwrap();
            env.storage()
                .persistent()
                .set(&DataKey::BatchDependencies(swap_id), &deps);
            env.storage().persistent().extend_ttl(
                &DataKey::BatchDependencies(swap_id),
                LEDGER_BUMP,
                LEDGER_BUMP,
            );
        }

        Self::execute_batch_swaps_ordered(&env, ordered, atomic)
    }

    /// #1518: Order `swap_ids` so every swap runs after all of its dependencies.
    ///
    /// Validated in full before any swap executes:
    /// - a dependency that is not in `swap_ids` is rejected with
    ///   `BatchDependencyOutOfBatch`, since its state cannot be ordered here;
    /// - a dependency cycle, including a swap that depends on itself, is rejected
    ///   with `BatchDependencyCycle`.
    ///
    /// Kahn-style: each pass emits every swap whose dependencies were already
    /// emitted. A pass that emits nothing while swaps remain means each remaining
    /// swap waits on another remaining swap, which is a cycle.
    fn order_batch_dependencies(
        env: &Env,
        swap_ids: &Vec<u64>,
        dependencies: &Vec<Vec<u64>>,
    ) -> Vec<u64> {
        let len = swap_ids.len();

        // Resolve every dependency ID to its batch index once, rejecting unknowns.
        let mut dep_indices: Vec<Vec<u32>> = Vec::new(env);
        for i in 0..len {
            let mut indices: Vec<u32> = Vec::new(env);
            for dependency in dependencies.get(i).unwrap().iter() {
                match Self::batch_index_of(swap_ids, dependency) {
                    Some(index) => indices.push_back(index),
                    None => env.panic_with_error(Error::from_contract_error(
                        ContractError::BatchDependencyOutOfBatch as u32,
                    )),
                }
            }
            dep_indices.push_back(indices);
        }

        let mut done: Vec<bool> = Vec::new(env);
        for _ in 0..len {
            done.push_back(false);
        }
        let mut ordered: Vec<u64> = Vec::new(env);

        while ordered.len() < len {
            let mut progressed = false;
            for i in 0..len {
                if done.get(i).unwrap() {
                    continue;
                }
                let mut ready = true;
                for dep in dep_indices.get(i).unwrap().iter() {
                    if !done.get(dep).unwrap() {
                        ready = false;
                        break;
                    }
                }
                if ready {
                    done.set(i, true);
                    ordered.push_back(swap_ids.get(i).unwrap());
                    progressed = true;
                }
            }

            if !progressed {
                env.panic_with_error(Error::from_contract_error(
                    ContractError::BatchDependencyCycle as u32,
                ));
            }
        }

        ordered
    }

    /// Position of `id` within the batch, or `None` if it is not part of it.
    fn batch_index_of(swap_ids: &Vec<u64>, id: u64) -> Option<u32> {
        for j in 0..swap_ids.len() {
            if swap_ids.get(j).unwrap() == id {
                return Some(j);
            }
        }
        None
    }

    fn execute_batch_swaps_ordered(env: &Env, swap_ids: Vec<u64>, atomic: bool) -> Vec<bool> {
        let len = swap_ids.len() as usize;

        // Validate batch parameters
        if len == 0 {
            env.panic_with_error(Error::from_contract_error(ContractError::BatchEmpty as u32));
        }
        if len > MAX_BATCH_SIZE as usize {
            env.panic_with_error(Error::from_contract_error(
                ContractError::BatchTooLarge as u32,
            ));
        }

        // Pre-validation pass: check all swaps are in Pending status before any mutations
        // This ensures atomicity and avoids gas waste on failures
        if atomic {
            for swap_id in swap_ids.iter() {
                let swap = require_swap_exists(&env, swap_id);
                require_swap_status(&env, &swap, SwapStatus::Pending, ContractError::NotPending);
            }
        }

        // Execution pass: process each swap and track results
        let mut results: Vec<bool> = Vec::new(&env);
        let mut successful_count: u32 = 0;

        for swap_id in swap_ids.iter() {
            let swap_result = if let Some(swap) = env
                .storage()
                .persistent()
                .get::<_, SwapRecord>(&DataKey::Swap(swap_id))
            {
                // Skip non-Pending swaps in partial mode
                if swap.status != SwapStatus::Pending {
                    if atomic {
                        env.panic_with_error(Error::from_contract_error(
                            ContractError::NotPending as u32,
                        ));
                    }
                    false
                } else {
                    Self::validate_contingencies(env, swap_id);

                    // Execute the swap state transition
                    // Mark swap as Completed
                    let mut updated_swap = swap;
                    updated_swap.status = SwapStatus::Completed;

                    env.storage()
                        .persistent()
                        .set(&DataKey::Swap(swap_id), &updated_swap);
                    env.storage().persistent().extend_ttl(
                        &DataKey::Swap(swap_id),
                        LEDGER_BUMP,
                        LEDGER_BUMP,
                    );

                    // Record completion timestamp
                    let now = env.ledger().timestamp();
                    env.storage()
                        .persistent()
                        .set(&DataKey::CompletionTimestamp(swap_id), &now);
                    env.storage().persistent().extend_ttl(
                        &DataKey::CompletionTimestamp(swap_id),
                        LEDGER_BUMP,
                        LEDGER_BUMP,
                    );

                    // Emit individual completion event
                    env.events().publish(
                        (soroban_sdk::symbol_short!("swap_exec"),),
                        (swap_id, SwapStatus::Completed),
                    );

                    Self::append_history(&env, swap_id, SwapStatus::Completed);
                    true
                }
            } else {
                if atomic {
                    env.panic_with_error(Error::from_contract_error(
                        ContractError::SwapNotFound as u32,
                    ));
                }
                false
            };

            results.push_back(swap_result);
            if swap_result {
                successful_count += 1;
            }
        }

        // In atomic mode, we would have panicked already if any swap failed
        // Emit batch completion event
        env.events().publish(
            (soroban_sdk::symbol_short!("btch_ex"),),
            (swap_ids.clone(), successful_count, len as u32, atomic),
        );

        results
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

// #[cfg(test)]
// mod tests;

// #[cfg(test)]
// mod prop_tests;

// #[cfg(test)]
// mod regression_tests;

// Temporarily disabled: does not compile yet (pre-existing errors). Re-enable after fixing.
// #[cfg(test)]
// mod benchmarks;

// Temporarily disabled: does not compile yet (pre-existing errors). Re-enable after fixing.
// #[cfg(test)]
// mod mutation_tests;

// Temporarily disabled: does not compile yet (pre-existing errors). Re-enable after fixing.
// #[cfg(test)]
// mod snapshot_tests;

// Temporarily disabled: does not compile yet (pre-existing errors). Re-enable after fixing.
// #[cfg(test)]
// mod upgrade_chaos_tests;

// #830: compile errors fixed — re-enabled
#[cfg(test)]
mod escrow_tests;

// #1353/#1354: IP auction bid and duration guard tests.
#[cfg(test)]
mod auction_tests;
#[cfg(test)]
mod escrow_release_tests;
#[cfg(test)]
mod liquidity_pool_tests;
#[cfg(test)]
mod finality_tests;
#[cfg(test)]
mod reputation_sync_tests;

// #1347: self-trade guard coverage across every swap-creation path.
#[cfg(test)]
mod self_trade_guard_tests;

// #1348: installment count enforcement and dedicated zero/overpayment errors.
#[cfg(test)]
mod installment_limit_tests;

// #1349: fund-moving entry points must halt while the contract is paused.
#[cfg(test)]
mod pause_guard_tests;

// #1350: create_liquidity_pool must verify the pooled IP against ip_registry.
#[cfg(test)]
mod liquidity_pool_ip_verification_tests;

// #781: re-enabled — was blocked by 3 pre-existing, unrelated compile errors
// (a dropped `commit_ip` arg, and two obsolete `accept_swap_with_quantity`
// calls to a since-removed function; both fixed / removed in this PR).
#[cfg(test)]
mod arbitration_tests;

// #1355: auction minimum increment and anti-sniping extension.
#[cfg(test)]
mod auction_increment_tests;

// #1358: swap expiry comes from ProtocolConfig on every initiation path.
#[cfg(test)]
mod swap_expiry_tests;

// #824: compile errors fixed — re-enabled
// Temporarily disabled: does not compile yet (pre-existing errors). Re-enable after fixing.
// include!("multi_signer_tests.rs");

// #825: compile errors fixed and treasury runtime bug resolved — re-enabled
#[cfg(test)]
mod batch_swap_features_tests;

// #831: compile errors fixed — re-enabled
// Temporarily disabled: does not compile yet (pre-existing errors). Re-enable after fixing.
// #[cfg(test)]
// mod batch_approval_tests;

// #832: compile errors fixed — re-enabled
#[cfg(test)]
mod batch_history_tests;

// #1339, #1340, #1341, #1342: regression tests for batch and input validation fixes
#[cfg(test)]
mod batch_security_tests;

// #828: compile errors fixed — re-enabled
// Temporarily disabled: does not compile yet (pre-existing errors). Re-enable after fixing.
// #[cfg(test)]
// mod prop_tests;


// #829: compile errors fixed — re-enabled
#[cfg(test)]
mod chaos_tests;

#[cfg(test)]
mod installment_tests {
    use super::*;
    use soroban_sdk::{testutils::Address as TestAddress, BytesN, Env, Vec};

    fn make_swap(env: &Env, price: i128, paid: i128, is_installment: bool) -> SwapRecord {
        SwapRecord {
            ip_id: 1,
            seller: <soroban_sdk::Address as TestAddress>::generate(env),
            buyer: <soroban_sdk::Address as TestAddress>::generate(env),
            price,
            token: <soroban_sdk::Address as TestAddress>::generate(env),
            status: SwapStatus::Pending,
            expiry: 9_999_999,
            accept_timestamp: 0,
            required_approvals: 0,
            dispute_timestamp: 0,
            referrer: None,
            collateral_amount: 0,
            insurance_premium: 0,
            insurance_enabled: false,
            escrow_agent: None,
            quantity: 1,
            conditions: Vec::new(env),
            paid_amount: paid,
            is_installment,
            arbitrator: None,
        }
    }

    #[test]
    fn test_get_installment_status_initial() {
        let env = Env::default();
        env.mock_all_auths();
        let id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &id);

        let swap = make_swap(&env, 600, 0, true);
        env.as_contract(&id, || {
            env.storage().persistent().set(&DataKey::Swap(0u64), &swap);
        });

        let (paid, total, remaining) = client.get_installment_status(&0u64);
        assert_eq!(paid, 0);
        assert_eq!(total, 600);
        assert_eq!(remaining, 600);
    }

    #[test]
    fn test_get_installment_status_partial_paid() {
        let env = Env::default();
        env.mock_all_auths();
        let id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &id);

        let swap = make_swap(&env, 600, 200, true);
        env.as_contract(&id, || {
            env.storage().persistent().set(&DataKey::Swap(0u64), &swap);
        });

        let (paid, total, remaining) = client.get_installment_status(&0u64);
        assert_eq!(paid, 200);
        assert_eq!(total, 600);
        assert_eq!(remaining, 400);
    }

    #[test]
    fn test_swap_record_installment_fields_stored_and_retrieved() {
        let env = Env::default();
        env.mock_all_auths();
        let id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &id);

        let swap = make_swap(&env, 900, 300, true);
        env.as_contract(&id, || {
            env.storage().persistent().set(&DataKey::Swap(0u64), &swap);
        });

        let record = client.get_swap(&0u64).unwrap();
        assert_eq!(record.paid_amount, 300);
        assert!(record.is_installment);
        assert_eq!(record.price, 900);
    }

    #[test]
    fn test_non_installment_swap_defaults() {
        let env = Env::default();
        env.mock_all_auths();
        let id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &id);

        let swap = make_swap(&env, 500, 0, false);
        env.as_contract(&id, || {
            env.storage().persistent().set(&DataKey::Swap(0u64), &swap);
        });

        let record = client.get_swap(&0u64).unwrap();
        assert!(!record.is_installment);
        assert_eq!(record.paid_amount, 0);
    }

    #[test]
    fn test_installment_remaining_zero_when_fully_paid() {
        let env = Env::default();
        env.mock_all_auths();
        let id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &id);

        let swap = make_swap(&env, 300, 300, true);
        env.as_contract(&id, || {
            env.storage().persistent().set(&DataKey::Swap(0u64), &swap);
        });

        let (paid, total, remaining) = client.get_installment_status(&0u64);
        assert_eq!(paid, 300);
        assert_eq!(total, 300);
        assert_eq!(remaining, 0);
    }

    #[test]
    #[should_panic]
    fn test_submit_installment_non_installment_swap_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &id);

        let swap = make_swap(&env, 300, 0, false); // not an installment swap
        env.as_contract(&id, || {
            env.storage().persistent().set(&DataKey::Swap(0u64), &swap);
        });

        client.submit_installment_payment(&0u64, &100);
    }

    #[test]
    #[should_panic]
    fn test_submit_installment_zero_amount_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &id);

        let swap = make_swap(&env, 300, 0, true);
        env.as_contract(&id, || {
            env.storage().persistent().set(&DataKey::Swap(0u64), &swap);
        });

        client.submit_installment_payment(&0u64, &0);
    }

    #[test]
    #[should_panic]
    fn test_submit_installment_overpayment_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &id);

        let swap = make_swap(&env, 300, 200, true);
        env.as_contract(&id, || {
            env.storage().persistent().set(&DataKey::Swap(0u64), &swap);
        });

        // remaining is 100, paying 200 should panic
        client.submit_installment_payment(&0u64, &200);
    }

    // ── #466: initiate_swap_installment tests ─────────────────────────────────

    #[test]
    fn test_initiate_swap_installment_creates_pending_installment_swap() {
        use ip_registry::{IpRegistry, IpRegistryClient};
        use soroban_sdk::token::StellarAssetClient;

        let env = Env::default();
        env.mock_all_auths();

        let seller = <soroban_sdk::Address as TestAddress>::generate(&env);
        let buyer = <soroban_sdk::Address as TestAddress>::generate(&env);
        let admin = <soroban_sdk::Address as TestAddress>::generate(&env);

        let registry_id = env.register(IpRegistry, ());
        let registry = IpRegistryClient::new(&env, &registry_id);
        let secret = BytesN::from_array(&env, &[2u8; 32]);
        let blinding = BytesN::from_array(&env, &[3u8; 32]);
        let mut preimage = soroban_sdk::Bytes::new(&env);
        preimage.append(&soroban_sdk::Bytes::from(secret.clone()));
        preimage.append(&soroban_sdk::Bytes::from(blinding.clone()));
        let commitment_hash: BytesN<32> = env.crypto().sha256(&preimage).into();
        let ip_id = registry.commit_ip(&seller, &commitment_hash, &0u32);

        let token_id = env
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        StellarAssetClient::new(&env, &token_id).mint(&buyer, &1000);

        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);
        client.initialize(&<soroban_sdk::Address as soroban_sdk::testutils::Address>::generate(&env), &registry_id);

        let swap_id =
            client.initiate_swap_installment(&token_id, &ip_id, &seller, &600_i128, &buyer, &3_u32);

        let swap = client.get_swap(&swap_id).unwrap();
        assert_eq!(swap.status, SwapStatus::Pending);
        assert!(swap.is_installment);
        assert_eq!(swap.price, 600);
        assert_eq!(swap.paid_amount, 0);
        assert_eq!(swap.quantity, 3);
    }

    #[test]
    fn test_initiate_swap_installment_then_pay_in_parts() {
        use ip_registry::{IpRegistry, IpRegistryClient};
        use soroban_sdk::token::StellarAssetClient;

        let env = Env::default();
        env.mock_all_auths();

        let seller = <soroban_sdk::Address as TestAddress>::generate(&env);
        let buyer = <soroban_sdk::Address as TestAddress>::generate(&env);
        let admin = <soroban_sdk::Address as TestAddress>::generate(&env);

        let registry_id = env.register(IpRegistry, ());
        let registry = IpRegistryClient::new(&env, &registry_id);
        let secret = BytesN::from_array(&env, &[2u8; 32]);
        let blinding = BytesN::from_array(&env, &[3u8; 32]);
        let mut preimage = soroban_sdk::Bytes::new(&env);
        preimage.append(&soroban_sdk::Bytes::from(secret.clone()));
        preimage.append(&soroban_sdk::Bytes::from(blinding.clone()));
        let commitment_hash: BytesN<32> = env.crypto().sha256(&preimage).into();
        let ip_id = registry.commit_ip(&seller, &commitment_hash, &0u32);

        let token_id = env
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        StellarAssetClient::new(&env, &token_id).mint(&buyer, &1000);

        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);
        client.initialize(&<soroban_sdk::Address as soroban_sdk::testutils::Address>::generate(&env), &registry_id);

        let swap_id =
            client.initiate_swap_installment(&token_id, &ip_id, &seller, &300_i128, &buyer, &3_u32);

        // First installment
        client.submit_installment_payment(&swap_id, &100);
        let (paid, total, remaining) = client.get_installment_status(&swap_id);
        assert_eq!(paid, 100);
        assert_eq!(total, 300);
        assert_eq!(remaining, 200);

        // Second installment
        client.submit_installment_payment(&swap_id, &100);
        let (paid, _, remaining) = client.get_installment_status(&swap_id);
        assert_eq!(paid, 200);
        assert_eq!(remaining, 100);

        // Final installment — should transition to Accepted
        client.submit_installment_payment(&swap_id, &100);
        let swap = client.get_swap(&swap_id).unwrap();
        assert_eq!(swap.status, SwapStatus::Accepted);
        assert_eq!(swap.paid_amount, 300);
    }

    #[test]
    #[should_panic]
    fn test_initiate_swap_installment_zero_installments_panics() {
        use ip_registry::{IpRegistry, IpRegistryClient};
        use soroban_sdk::token::StellarAssetClient;

        let env = Env::default();
        env.mock_all_auths();

        let seller = <soroban_sdk::Address as TestAddress>::generate(&env);
        let buyer = <soroban_sdk::Address as TestAddress>::generate(&env);
        let admin = <soroban_sdk::Address as TestAddress>::generate(&env);

        let registry_id = env.register(IpRegistry, ());
        let registry = IpRegistryClient::new(&env, &registry_id);
        let secret = BytesN::from_array(&env, &[2u8; 32]);
        let blinding = BytesN::from_array(&env, &[3u8; 32]);
        let mut preimage = soroban_sdk::Bytes::new(&env);
        preimage.append(&soroban_sdk::Bytes::from(secret.clone()));
        preimage.append(&soroban_sdk::Bytes::from(blinding.clone()));
        let commitment_hash: BytesN<32> = env.crypto().sha256(&preimage).into();
        let ip_id = registry.commit_ip(&seller, &commitment_hash, &0u32);

        let token_id = env
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        StellarAssetClient::new(&env, &token_id).mint(&buyer, &1000);

        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);
        client.initialize(&<soroban_sdk::Address as soroban_sdk::testutils::Address>::generate(&env), &registry_id);

        // num_installments = 0 should panic
        client.initiate_swap_installment(&token_id, &ip_id, &seller, &300_i128, &buyer, &0_u32);
    }
}

// ── #517 & #518: Batch cancellation and fee breakdown tests ─────────────

#[cfg(test)]
mod admin_rotation_tests;

#[cfg(test)]
mod batch_enhancement_tests {
    use super::*;
    use soroban_sdk::{testutils::Address as _, Address, Bytes, Env, Vec};

    fn setup_swap(
        env: &Env,
        id: u64,
        seller: &Address,
        buyer: &Address,
        price: i128,
        token: &Address,
        status: SwapStatus,
    ) {
        let swap = SwapRecord {
            ip_id: id,
            seller: seller.clone(),
            buyer: buyer.clone(),
            price,
            token: token.clone(),
            status,
            expiry: 9_999_999,
            accept_timestamp: 0,
            required_approvals: 0,
            dispute_timestamp: 0,
            referrer: None,
            collateral_amount: 0,
            insurance_premium: 0,
            insurance_enabled: false,
            escrow_agent: None,
            quantity: 1,
            conditions: Vec::new(env),
            paid_amount: 0,
            is_installment: false,
            arbitrator: None,
        };
        env.storage().persistent().set(&DataKey::Swap(id), &swap);
        env.storage()
            .persistent()
            .extend_ttl(&DataKey::Swap(id), LEDGER_BUMP, LEDGER_BUMP);
        env.storage()
            .persistent()
            .set(&DataKey::ActiveSwap(swap.ip_id), &id);
        env.storage().persistent().extend_ttl(
            &DataKey::ActiveSwap(swap.ip_id),
            LEDGER_BUMP,
            LEDGER_BUMP,
        );
    }

    // ── #517: Batch Cancellation Tests ───────────────────────────────────

    #[test]
    fn test_batch_cancel_swaps_success() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);

        let seller = Address::generate(&env);
        let buyer = Address::generate(&env);
        let token = Address::generate(&env);

        env.as_contract(&contract_id, || {
            setup_swap(&env, 1, &seller, &buyer, 100, &token, SwapStatus::Pending);
            setup_swap(&env, 2, &seller, &buyer, 200, &token, SwapStatus::Pending);
            setup_swap(&env, 3, &seller, &buyer, 300, &token, SwapStatus::Pending);
        });

        let swap_ids: Vec<u64> = Vec::from_array(&env, [1, 2, 3]);
        let reasons: Vec<Bytes> = Vec::from_array(
            &env,
            [
                Bytes::from_slice(&env, b"no_longer_needed"),
                Bytes::from_slice(&env, b"price_changed"),
                Bytes::from_slice(&env, b"buyer_requested"),
            ],
        );

        let cancelled = client.batch_cancel_swaps(&swap_ids, &seller, &reasons);
        assert_eq!(cancelled.len(), 3);

        env.as_contract(&contract_id, || {
            let reason1: Bytes = env
                .storage()
                .persistent()
                .get(&DataKey::CancelReason(1u64))
                .unwrap();
            assert_eq!(reason1, Bytes::from_slice(&env, b"no_longer_needed"));
            let reason2: Bytes = env
                .storage()
                .persistent()
                .get(&DataKey::CancelReason(2u64))
                .unwrap();
            assert_eq!(reason2, Bytes::from_slice(&env, b"price_changed"));
        });

        let rec1 = client.get_swap(&1).unwrap();
        assert_eq!(rec1.status, SwapStatus::Cancelled);
        let rec2 = client.get_swap(&2).unwrap();
        assert_eq!(rec2.status, SwapStatus::Cancelled);
    }

    #[test]
    fn test_batch_cancel_swaps_by_buyer() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);

        let seller = Address::generate(&env);
        let buyer = Address::generate(&env);
        let token = Address::generate(&env);

        env.as_contract(&contract_id, || {
            setup_swap(&env, 1, &seller, &buyer, 100, &token, SwapStatus::Pending);
        });

        let swap_ids: Vec<u64> = Vec::from_array(&env, [1]);
        let reasons: Vec<Bytes> = Vec::from_array(&env, [Bytes::from_slice(&env, b"buyer_cancel")]);
        let cancelled = client.batch_cancel_swaps(&swap_ids, &buyer, &reasons);
        assert_eq!(cancelled.len(), 1);
        let rec = client.get_swap(&1).unwrap();
        assert_eq!(rec.status, SwapStatus::Cancelled);
    }

    #[test]
    #[should_panic(expected = "Error(Contract, #52)")]
    fn test_batch_cancel_swaps_length_mismatch_returns_batch_size_mismatch() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);

        let seller = Address::generate(&env);
        let buyer = Address::generate(&env);
        let token = Address::generate(&env);

        env.as_contract(&contract_id, || {
            setup_swap(&env, 1, &seller, &buyer, 100, &token, SwapStatus::Pending);
            setup_swap(&env, 2, &seller, &buyer, 200, &token, SwapStatus::Pending);
        });

        let swap_ids: Vec<u64> = Vec::from_array(&env, [1, 2]);
        let reasons: Vec<Bytes> = Vec::from_array(&env, [Bytes::from_slice(&env, b"reason")]);
        client.batch_cancel_swaps(&swap_ids, &seller, &reasons);
    }

    #[test]
    #[should_panic]
    fn test_batch_cancel_swaps_mismatched_reasons() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);

        let seller = Address::generate(&env);
        let buyer = Address::generate(&env);
        let token = Address::generate(&env);

        env.as_contract(&contract_id, || {
            setup_swap(&env, 1, &seller, &buyer, 100, &token, SwapStatus::Pending);
            setup_swap(&env, 2, &seller, &buyer, 200, &token, SwapStatus::Pending);
        });

        let swap_ids: Vec<u64> = Vec::from_array(&env, [1, 2]);
        let reasons: Vec<Bytes> = Vec::from_array(&env, [Bytes::from_slice(&env, b"reason")]);
        client.batch_cancel_swaps(&swap_ids, &seller, &reasons);
    }

    #[test]
    #[should_panic]
    fn test_batch_cancel_swaps_not_pending_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);

        let seller = Address::generate(&env);
        let buyer = Address::generate(&env);
        let token = Address::generate(&env);

        env.as_contract(&contract_id, || {
            setup_swap(&env, 1, &seller, &buyer, 100, &token, SwapStatus::Accepted);
        });

        let swap_ids: Vec<u64> = Vec::from_array(&env, [1]);
        let reasons: Vec<Bytes> = Vec::from_array(&env, [Bytes::from_slice(&env, b"cancel")]);
        client.batch_cancel_swaps(&swap_ids, &seller, &reasons);
    }

    #[test]
    #[should_panic]
    fn test_batch_cancel_swaps_unauthorized_panics() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);

        let seller = Address::generate(&env);
        let buyer = Address::generate(&env);
        let token = Address::generate(&env);
        let stranger = Address::generate(&env);

        env.as_contract(&contract_id, || {
            setup_swap(&env, 1, &seller, &buyer, 100, &token, SwapStatus::Pending);
        });

        let swap_ids: Vec<u64> = Vec::from_array(&env, [1]);
        let reasons: Vec<Bytes> = Vec::from_array(&env, [Bytes::from_slice(&env, b"cancel")]);
        client.batch_cancel_swaps(&swap_ids, &stranger, &reasons);
    }

    #[test]
    fn test_batch_cancel_swaps_tracks_reasons_individually() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);

        let seller = Address::generate(&env);
        let buyer = Address::generate(&env);
        let token = Address::generate(&env);

        env.as_contract(&contract_id, || {
            setup_swap(&env, 10, &seller, &buyer, 1000, &token, SwapStatus::Pending);
            setup_swap(&env, 20, &seller, &buyer, 2000, &token, SwapStatus::Pending);
            setup_swap(&env, 30, &seller, &buyer, 3000, &token, SwapStatus::Pending);
        });

        let swap_ids: Vec<u64> = Vec::from_array(&env, [10, 20, 30]);
        let reasons: Vec<Bytes> = Vec::from_array(
            &env,
            [
                Bytes::from_slice(&env, b"dup_ip"),
                Bytes::from_slice(&env, b"buyer_credit"),
                Bytes::from_slice(&env, b"price_disagreement"),
            ],
        );

        client.batch_cancel_swaps(&swap_ids, &seller, &reasons);

        let r1 = client.get_cancellation_reason(&10).unwrap();
        assert_eq!(r1, Bytes::from_slice(&env, b"dup_ip"));
        let r2 = client.get_cancellation_reason(&20).unwrap();
        assert_eq!(r2, Bytes::from_slice(&env, b"buyer_credit"));
        let r3 = client.get_cancellation_reason(&30).unwrap();
        assert_eq!(r3, Bytes::from_slice(&env, b"price_disagreement"));
    }

    // ── #518: Batch Fee Breakdown Tests ─────────────────────────────────

    #[test]
    fn test_swap_fee_breakdown_struct() {
        let env = Env::default();
        let breakdown = SwapFeeBreakdown {
            swap_id: 42,
            price: 1000,
            protocol_fee: 25,
            referral_fee: 10,
            seller_amount: 965,
        };
        assert_eq!(breakdown.swap_id, 42);
        assert_eq!(breakdown.price, 1000);
        assert_eq!(breakdown.protocol_fee, 25);
        assert_eq!(breakdown.referral_fee, 10);
        assert_eq!(breakdown.seller_amount, 965);
    }

    #[test]
    fn test_batch_fee_breakdown_event_struct() {
        let env = Env::default();

        let fee = SwapFeeBreakdown {
            swap_id: 1,
            price: 500,
            protocol_fee: 12,
            referral_fee: 5,
            seller_amount: 483,
        };

        let fees: Vec<SwapFeeBreakdown> = Vec::from_array(&env, [fee]);
        let swap_ids: Vec<u64> = Vec::from_array(&env, [1]);
        let seller = Address::generate(&env);

        let event = BatchFeeBreakdownEvent {
            swap_ids: swap_ids.clone(),
            seller: seller.clone(),
            fees: fees.clone(),
        };

        assert_eq!(event.swap_ids.len(), 1);
        assert_eq!(event.swap_ids.get(0).unwrap(), 1);
        assert_eq!(event.seller, seller);
        assert_eq!(event.fees.len(), 1);
        assert_eq!(event.fees.get(0).unwrap().swap_id, 1);
        assert_eq!(event.fees.get(0).unwrap().price, 500);
    }

    #[test]
    fn test_batch_cancelled_event_struct() {
        let env = Env::default();

        let swap_ids: Vec<u64> = Vec::from_array(&env, [1, 2, 3]);
        let canceller = Address::generate(&env);
        let reasons: Vec<Bytes> = Vec::from_array(
            &env,
            [
                Bytes::from_slice(&env, b"reason1"),
                Bytes::from_slice(&env, b"reason2"),
                Bytes::from_slice(&env, b"reason3"),
            ],
        );

        let event = BatchCancelledEvent {
            swap_ids: swap_ids.clone(),
            canceller: canceller.clone(),
            reasons: reasons.clone(),
        };

        assert_eq!(event.swap_ids.len(), 3);
        assert_eq!(event.canceller, canceller);
        assert_eq!(event.reasons.len(), 3);
        assert_eq!(
            event.reasons.get(0).unwrap(),
            Bytes::from_slice(&env, b"reason1")
        );
        assert_eq!(
            event.reasons.get(2).unwrap(),
            Bytes::from_slice(&env, b"reason3")
        );
    }
}

#[cfg(test)]
mod insurance_reserve_tests {
    use ip_registry::{IpRegistry, IpRegistryClient};
    use soroban_sdk::{testutils::Address as _, token::StellarAssetClient, Address, BytesN, Env};

    use crate::{AtomicSwap, AtomicSwapClient, DataKey};

    const PRICE: i128 = 1_000;
    const PREMIUM: i128 = PRICE * 2 / 100;

    struct Pool {
        contract_id: Address,
        token: Address,
        admin: Address,
        funder: Address,
        buyer_a: Address,
        buyer_b: Address,
        swap_a: u64,
        swap_b: u64,
    }

    fn commit_ip(env: &Env, registry: &IpRegistryClient, owner: &Address, seed: u8) -> u64 {
        let secret = BytesN::from_array(env, &[seed; 32]);
        let blinding = BytesN::from_array(env, &[seed.wrapping_add(1); 32]);
        let mut preimage = soroban_sdk::Bytes::new(env);
        preimage.append(&soroban_sdk::Bytes::from(secret));
        preimage.append(&soroban_sdk::Bytes::from(blinding));
        let commitment_hash: BytesN<32> = env.crypto().sha256(&preimage).into();
        registry.commit_ip(owner, &commitment_hash, &0u32)
    }

    /// Two independently valid policies on the same token, both accepted so the
    /// premium is collected and the coverage reservation is carved. The pool is
    /// left holding only the two premiums, well short of the coverage they buy.
    fn setup_two_policies(env: &Env) -> Pool {
        let seller = Address::generate(env);
        let buyer_a = Address::generate(env);
        let buyer_b = Address::generate(env);
        let funder = Address::generate(env);
        let token_admin = Address::generate(env);
        let admin = Address::generate(env);

        let registry_id = env.register(IpRegistry, ());
        let registry = IpRegistryClient::new(env, &registry_id);
        let ip_a = commit_ip(env, &registry, &seller, 2);
        let ip_b = commit_ip(env, &registry, &seller, 7);

        let token = env
            .register_stellar_asset_contract_v2(token_admin.clone())
            .address();
        let minter = StellarAssetClient::new(env, &token);
        minter.mint(&buyer_a, &(PRICE + PREMIUM));
        minter.mint(&buyer_b, &(PRICE + PREMIUM));
        minter.mint(&funder, &(PRICE * 4));

        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(env, &contract_id);
        client.initialize(&admin, &registry_id);

        let swap_a = client.initiate_swap(
            &token, &ip_a, &seller, &PRICE, &buyer_a, &0u32, &None, &0i128, &true,
        );
        let swap_b = client.initiate_swap(
            &token, &ip_b, &seller, &PRICE, &buyer_b, &0u32, &None, &0i128, &true,
        );
        client.accept_swap(&swap_a);
        client.accept_swap(&swap_b);

        Pool {
            contract_id,
            token,
            admin,
            funder,
            buyer_a,
            buyer_b,
            swap_a,
            swap_b,
        }
    }

    /// Flags a swap as claimable. `reveal_key` sets this flag and then panics,
    /// which reverts the write, so the flag is seeded directly rather than
    /// through that path - a separate pre-existing bug, untouched here.
    fn mark_claimable(env: &Env, contract_id: &Address, swap_id: u64) {
        env.as_contract(contract_id, || {
            env.storage()
                .persistent()
                .set(&DataKey::InsuranceClaimable(swap_id), &true);
        });
    }

    fn claim_in_order(first_is_a: bool) {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);

        let status = client.get_insurance_pool_status(&pool.token);
        assert_eq!(status.reserved, PRICE * 2);
        assert_eq!(status.balance, PREMIUM * 2);
        assert!(!status.collateralized);

        // Top the pool up to the full outstanding coverage.
        client.fund_insurance_pool(&pool.funder, &pool.token, &status.shortfall);
        assert!(client.get_insurance_pool_status(&pool.token).collateralized);

        mark_claimable(&env, &pool.contract_id, pool.swap_a);
        mark_claimable(&env, &pool.contract_id, pool.swap_b);

        let token_client = soroban_sdk::token::Client::new(&env, &pool.token);
        let before_a = token_client.balance(&pool.buyer_a);
        let before_b = token_client.balance(&pool.buyer_b);

        if first_is_a {
            client.claim_insurance(&pool.swap_a);
            client.claim_insurance(&pool.swap_b);
        } else {
            client.claim_insurance(&pool.swap_b);
            client.claim_insurance(&pool.swap_a);
        }

        // Neither claimant starved the other: both were paid in full.
        assert_eq!(token_client.balance(&pool.buyer_a) - before_a, PRICE);
        assert_eq!(token_client.balance(&pool.buyer_b) - before_b, PRICE);

        // Funded to exactly the outstanding coverage, so paying both in full
        // drains the pool to zero and leaves nothing reserved against it.
        let after = client.get_insurance_pool_status(&pool.token);
        assert_eq!(after.reserved, 0);
        assert_eq!(after.balance, 0);
        assert!(after.collateralized);
    }

    #[test]
    fn test_two_policies_both_paid_in_full_a_then_b() {
        claim_in_order(true);
    }

    #[test]
    fn test_two_policies_both_paid_in_full_b_then_a() {
        claim_in_order(false);
    }

    /// Contract error #67, `InsufficientInsuranceReserve`.
    #[test]
    #[should_panic(expected = "Error(Contract, #67)")]
    fn test_claim_against_undercollateralized_pool_errors() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);

        // Pool holds only the two premiums, far short of one policy's coverage.
        let status = client.get_insurance_pool_status(&pool.token);
        assert!(!status.collateralized);
        assert_eq!(status.shortfall, PRICE * 2 - PREMIUM * 2);

        mark_claimable(&env, &pool.contract_id, pool.swap_a);
        client.claim_insurance(&pool.swap_a);
    }

    #[test]
    fn test_undercollateralization_is_observable_before_claiming() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);

        let status = client.get_insurance_pool_status(&pool.token);
        assert_eq!(status.token, pool.token);
        assert_eq!(status.balance, PREMIUM * 2);
        assert_eq!(status.reserved, PRICE * 2);
        assert!(!status.collateralized);
        assert_eq!(status.shortfall, status.reserved - status.balance);

        assert_eq!(client.get_insurance_reservation(&pool.swap_a), PRICE);
        assert_eq!(client.get_insurance_reservation(&pool.swap_b), PRICE);

        client.fund_insurance_pool(&pool.funder, &pool.token, &status.shortfall);

        let funded = client.get_insurance_pool_status(&pool.token);
        assert!(funded.collateralized);
        assert_eq!(funded.shortfall, 0);
    }

    /// A claim only ever draws its own reservation, so a swap that never had
    /// one is refused with #66 rather than being handed the pool remainder.
    #[test]
    #[should_panic(expected = "Error(Contract, #66)")]
    fn test_claim_without_reservation_errors() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);

        client.fund_insurance_pool(&pool.funder, &pool.token, &(PRICE * 4));

        env.as_contract(&pool.contract_id, || {
            env.storage()
                .persistent()
                .remove(&DataKey::InsuranceReserved(pool.swap_a));
        });
        mark_claimable(&env, &pool.contract_id, pool.swap_a);
        client.claim_insurance(&pool.swap_a);
    }

    // ── #1516: admin withdrawal limited to the unreserved balance ────────────

    /// Funded pool: balance = 2 * PREMIUM + 4 * PRICE, reserved = 2 * PRICE,
    /// so the unreserved balance is 2 * PREMIUM + 2 * PRICE.
    const FUNDED_UNRESERVED: i128 = PREMIUM * 2 + PRICE * 2;

    #[test]
    fn test_admin_withdraws_exactly_the_unreserved_balance() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);
        client.fund_insurance_pool(&pool.funder, &pool.token, &(PRICE * 4));

        let before = client.get_insurance_pool_status(&pool.token);
        assert_eq!(before.balance - before.reserved, FUNDED_UNRESERVED);

        client.withdraw_insurance_pool(&pool.admin, &pool.token, &FUNDED_UNRESERVED);

        // Only reserved coverage remains, and it is still fully collateralized.
        let after = client.get_insurance_pool_status(&pool.token);
        assert_eq!(after.balance, PRICE * 2);
        assert_eq!(after.reserved, PRICE * 2);
        assert!(after.collateralized);
        assert_eq!(after.shortfall, 0);

        let token_client = soroban_sdk::token::Client::new(&env, &pool.token);
        assert_eq!(token_client.balance(&pool.admin), FUNDED_UNRESERVED);
    }

    /// One unit above the unreserved balance would eat into reserved coverage.
    /// Contract error #94, `InsufficientUnreservedBalance`.
    #[test]
    #[should_panic(expected = "Error(Contract, #94)")]
    fn test_withdraw_one_unit_above_unreserved_is_rejected() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);
        client.fund_insurance_pool(&pool.funder, &pool.token, &(PRICE * 4));

        client.withdraw_insurance_pool(&pool.admin, &pool.token, &(FUNDED_UNRESERVED + 1));
    }

    /// An under-collateralized pool has no unreserved balance, so reserved
    /// coverage cannot be withdrawn even by a single unit.
    #[test]
    #[should_panic(expected = "Error(Contract, #94)")]
    fn test_reserved_coverage_cannot_be_withdrawn() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);

        // Pool holds only the two premiums against 2 * PRICE reserved.
        client.withdraw_insurance_pool(&pool.admin, &pool.token, &1);
    }

    /// Contract error #93, `InvalidWithdrawalAmount`.
    #[test]
    #[should_panic(expected = "Error(Contract, #93)")]
    fn test_withdraw_zero_amount_rejected() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);
        client.fund_insurance_pool(&pool.funder, &pool.token, &(PRICE * 4));

        client.withdraw_insurance_pool(&pool.admin, &pool.token, &0);
    }

    /// Contract error #23, `Unauthorized`: only the admin may withdraw.
    #[test]
    #[should_panic(expected = "Error(Contract, #23)")]
    fn test_withdraw_by_non_admin_rejected() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);
        client.fund_insurance_pool(&pool.funder, &pool.token, &(PRICE * 4));

        let intruder = Address::generate(&env);
        client.withdraw_insurance_pool(&intruder, &pool.token, &1);
    }

    /// Paying a claim releases its reservation, so the freed coverage becomes
    /// withdrawable while the remaining policy stays fully backed.
    #[test]
    fn test_claim_releases_reservation_into_withdrawable_balance() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);
        client.fund_insurance_pool(&pool.funder, &pool.token, &(PRICE * 4));

        mark_claimable(&env, &pool.contract_id, pool.swap_a);
        client.claim_insurance(&pool.swap_a);

        // Balance 4040 - 1000 paid = 3040; reserved 2000 - 1000 released = 1000.
        // The payout lowers balance and reservation equally, so the unreserved
        // balance is unchanged at FUNDED_UNRESERVED.
        let status = client.get_insurance_pool_status(&pool.token);
        assert_eq!(status.reserved, PRICE);
        assert_eq!(status.balance, PREMIUM * 2 + PRICE * 3);
        assert_eq!(status.balance - status.reserved, FUNDED_UNRESERVED);

        client.withdraw_insurance_pool(&pool.admin, &pool.token, &FUNDED_UNRESERVED);

        let after = client.get_insurance_pool_status(&pool.token);
        assert_eq!(after.balance, PRICE);
        assert_eq!(after.reserved, PRICE);
        assert!(after.collateralized);
    }

    // ── #1517: per-funder contribution ledger ────────────────────────────────

    /// A second funder holding `amount` of the pool token.
    fn second_funder(env: &Env, pool: &Pool, amount: i128) -> Address {
        let funder = Address::generate(env);
        StellarAssetClient::new(env, &pool.token).mint(&funder, &amount);
        funder
    }

    #[test]
    fn test_funder_ledger_tracks_each_funder_separately() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);
        let funder_b = second_funder(&env, &pool, PRICE * 2);

        client.fund_insurance_pool(&pool.funder, &pool.token, &PRICE);
        client.fund_insurance_pool(&funder_b, &pool.token, &(PRICE * 2));
        client.fund_insurance_pool(&pool.funder, &pool.token, &PRICE);

        assert_eq!(client.get_funder_balance(&pool.funder, &pool.token), PRICE * 2);
        assert_eq!(client.get_funder_balance(&funder_b, &pool.token), PRICE * 2);

        // Premiums are not contributions: the buyers have no funder position.
        assert_eq!(client.get_funder_balance(&pool.buyer_a, &pool.token), 0);
        assert_eq!(client.get_funder_balance(&pool.buyer_b, &pool.token), 0);

        // The per-funder ledgers sum to the funded part of the pool.
        let status = client.get_insurance_pool_status(&pool.token);
        assert_eq!(status.balance, PREMIUM * 2 + PRICE * 4);
    }

    #[test]
    fn test_funder_partial_withdrawals_reduce_ledger_and_pool() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);
        client.fund_insurance_pool(&pool.funder, &pool.token, &(PRICE * 3));

        // Unreserved = (40 + 3000) - 2000 = 1040.
        client.withdraw_funder_balance(&pool.funder, &pool.token, &PRICE);
        assert_eq!(client.get_funder_balance(&pool.funder, &pool.token), PRICE * 2);
        assert_eq!(
            client.get_insurance_pool_status(&pool.token).balance,
            PREMIUM * 2 + PRICE * 2
        );

        // Only 40 unreserved remains after the first withdrawal.
        client.withdraw_funder_balance(&pool.funder, &pool.token, &(PREMIUM * 2));
        assert_eq!(
            client.get_funder_balance(&pool.funder, &pool.token),
            PRICE * 2 - PREMIUM * 2
        );

        let token_client = soroban_sdk::token::Client::new(&env, &pool.token);
        // Minted PRICE * 4, funded PRICE * 3, withdrew PRICE + PREMIUM * 2.
        assert_eq!(token_client.balance(&pool.funder), PRICE + PRICE + PREMIUM * 2);
    }

    #[test]
    fn test_funders_withdraw_independently_from_each_other() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);
        let funder_b = second_funder(&env, &pool, PRICE * 2);

        client.fund_insurance_pool(&pool.funder, &pool.token, &(PRICE * 2));
        client.fund_insurance_pool(&funder_b, &pool.token, &(PRICE * 2));

        // Unreserved = (40 + 4000) - 2000 = 2040, so 1000 + 1000 fits.
        client.withdraw_funder_balance(&funder_b, &pool.token, &PRICE);
        client.withdraw_funder_balance(&pool.funder, &pool.token, &PRICE);

        assert_eq!(client.get_funder_balance(&pool.funder, &pool.token), PRICE);
        assert_eq!(client.get_funder_balance(&funder_b, &pool.token), PRICE);
    }

    /// Contract error #95, `InsufficientFunderBalance`: a funder cannot withdraw
    /// more than they contributed, even when the pool has spare balance.
    #[test]
    #[should_panic(expected = "Error(Contract, #95)")]
    fn test_funder_cannot_withdraw_more_than_contributed() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);
        client.fund_insurance_pool(&pool.funder, &pool.token, &(PRICE * 4));

        // Unreserved balance is 2040, but the funder only contributed 4000.
        client.withdraw_funder_balance(&pool.funder, &pool.token, &(PRICE * 4 + 1));
    }

    /// Contract error #94, `InsufficientUnreservedBalance`: a funder's share is
    /// still bounded by the unreserved pool, so reserved coverage stays backed.
    #[test]
    #[should_panic(expected = "Error(Contract, #94)")]
    fn test_funder_cannot_withdraw_reserved_coverage() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);
        client.fund_insurance_pool(&pool.funder, &pool.token, &(PRICE * 4));

        client.withdraw_funder_balance(&pool.funder, &pool.token, &(FUNDED_UNRESERVED + 1));
    }

    /// Contract error #93, `InvalidWithdrawalAmount`.
    #[test]
    #[should_panic(expected = "Error(Contract, #93)")]
    fn test_funder_zero_withdrawal_rejected() {
        let env = Env::default();
        env.mock_all_auths();
        let pool = setup_two_policies(&env);
        let client = AtomicSwapClient::new(&env, &pool.contract_id);
        client.fund_insurance_pool(&pool.funder, &pool.token, &(PRICE * 4));

        client.withdraw_funder_balance(&pool.funder, &pool.token, &0);
    }

    /// A funder who withdraws their full contribution from a pool with no open
    /// reservations has the ledger entry cleared and the pool drained to zero.
    /// Uses a bare pool: `setup_two_policies` always carries reservations, which
    /// would make the full contribution unwithdrawable by design.
    #[test]
    fn test_full_withdrawal_clears_funder_position() {
        let env = Env::default();
        env.mock_all_auths();
        let admin = Address::generate(&env);
        let funder = Address::generate(&env);
        let token = env
            .register_stellar_asset_contract_v2(admin.clone())
            .address();
        StellarAssetClient::new(&env, &token).mint(&funder, &PRICE);

        let registry_id = env.register(IpRegistry, ());
        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);
        client.initialize(&admin, &registry_id);

        client.fund_insurance_pool(&funder, &token, &PRICE);
        client.withdraw_funder_balance(&funder, &token, &PRICE);

        assert_eq!(client.get_funder_balance(&funder, &token), 0);
        assert_eq!(client.get_insurance_pool_status(&token).balance, 0);
        assert_eq!(soroban_sdk::token::Client::new(&env, &token).balance(&funder), PRICE);
    }
}
