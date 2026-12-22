use soroban_sdk::{contracttype, Address, Bytes, BytesN, String, Vec};

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum SwapContingency {
    MarketPrice(MarketPriceContingency),
    OracleEvent(OracleEventContingency),
    TimeWindow(TimeWindowContingency),
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct MarketPriceContingency {
    pub token: Address,
    pub min_price: i128,
    pub max_price: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct OracleEventContingency {
    pub token: Address,
    pub price: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct TimeWindowContingency {
    pub start: u64,
    pub end: u64,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SwapContingencyRecord {
    pub id: u64,
    pub previous_id: Option<u64>,
    pub condition: SwapContingency,
}

// ── TTL ───────────────────────────────────────────────────────────────────────

/// Minimum ledger TTL bump applied to every persistent storage write.
/// ~1 year at ~5s per ledger: 365 * 24 * 3600 / 5 ≈ 6_307_200 ledgers.
#[allow(dead_code)]
pub const LEDGER_BUMP: u32 = 6_307_200;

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
    /// Maps ip_id → Vec<u64> of all swap IDs ever created for that IP.
    IpSwaps(u64),
    /// Whether the contract is paused (blocks initiate_swap and accept_swap).
    Paused,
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
    /// #349: Maps swap_id → Vec<PaymentSchedule> for scheduled payments.
    PaymentSchedule(u64),
    /// #349: Maps swap_id → Vec<bool> tracking which payments have been made.
    PaymentsMade(u64),
    /// #350: Maps swap_id → collateral amount held in escrow.
    SwapCollateral(u64),
    /// #355: Maps swap_id → arbitrator Address for dispute resolution.
    SwapArbitrator(u64),
    /// #356: Maps swap_id → bool indicating if atomic refund was processed.
    AtomicRefundProcessed(u64),
    /// #358: Maps swap_id → new expiry timestamp for timeout escalation.
    TimeoutExtension(u64),
    /// #523: Maps batch fingerprint → Vec<u64> of swap IDs for idempotent batch results.
    BatchSwapResult(BytesN<32>),
}

// ── Types ─────────────────────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, PartialEq, Debug)]
pub enum SwapStatus {
    Pending,
    Accepted,
    Completed,
    Disputed,
    Cancelled,
    RolledBack,
}

// SwapRecord is defined in lib.rs (not a contracttype due to Vec<SwapCondition> field)

// ── Events ────────────────────────────────────────────────────────────────────

/// Payload published when a swap is successfully initiated.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SwapInitiatedEvent {
    pub swap_id: u64,
    pub ip_id: u64,
    pub seller: Address,
    pub buyer: Address,
    pub price: i128,
}

/// Payload published when a swap is successfully accepted.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SwapAcceptedEvent {
    pub swap_id: u64,
    pub buyer: Address,
}

/// Payload published when a swap is successfully cancelled.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SwapCancelledEvent {
    pub swap_id: u64,
    pub canceller: Address,
}

/// Payload published when a swap is successfully revealed and the swap completes.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct KeyRevealedEvent {
    pub swap_id: u64,
    pub seller_amount: i128,
    pub fee_amount: i128,
}

/// Payload published when protocol fee is deducted on swap completion.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ProtocolFeeEvent {
    pub swap_id: u64,
    pub fee_amount: i128,
    pub treasury: Address,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct DisputeRaisedEvent {
    pub swap_id: u64,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct DisputeResolvedEvent {
    pub swap_id: u64,
    pub refunded: bool,
}

// ProtocolConfig is defined in lib.rs (needs to be in same file as contractimpl)

// ── #311: Referral Paid Event ─────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ReferralPaidEvent {
    pub swap_id: u64,
    pub referrer: Address,
    pub referral_amount: i128,
}

// ── #253: Swap History ────────────────────────────────────────────────────────

/// A single state-transition entry in the swap audit trail.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SwapHistoryEntry {
    pub status: SwapStatus,
    pub timestamp: u64,
}

// ── #252: Expiry Extension Event ──────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SwapExpiryExtendedEvent {
    pub swap_id: u64,
    pub old_expiry: u64,
    pub new_expiry: u64,
}

// ── #254: Swap Approved Event ─────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SwapApprovedEvent {
    pub swap_id: u64,
    pub approver: Address,
    pub approvals_count: u32,
}

// ── #314: Arbitration Events ──────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ArbitratorSetEvent {
    pub swap_id: u64,
    pub arbitrator: Address,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ArbitratedEvent {
    pub swap_id: u64,
    pub arbitrator: Address,
    pub refunded: bool,
}

// ── #781: M-of-N Arbitrator Committee, Time-Locked Ruling, Dispute Bond ────────

/// A designated committee of `signers`, `threshold` of whom must jointly
/// authorize a ruling. Replaces the single trusted `Address` previously stored
/// under `DataKey::SwapArbitrator`.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ArbitratorCommittee {
    pub signers: Vec<Address>,
    pub threshold: u32,
}

/// A ruling entered by the committee but not yet executed. `evidence_hashes` is
/// a snapshot of `DisputeEvidence` read from storage at ruling-entry time (not
/// supplied by the signers), so outside observers can verify the ruling
/// actually references submitted evidence.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct PendingRuling {
    pub refund: bool,
    pub ruled_at: u64,
    pub evidence_hashes: Vec<BytesN<32>>,
    pub ruled_by: Vec<Address>,
}

/// Non-refundable dispute bonds deposited by the buyer and/or seller on their
/// first evidence submission for a swap. Zero means that party has not
/// submitted evidence (or hasn't been charged yet).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct DisputeBonds {
    pub buyer_bond: i128,
    pub seller_bond: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ArbitratorCommitteeSetEvent {
    pub swap_id: u64,
    pub signers: Vec<Address>,
    pub threshold: u32,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct RulingEnteredEvent {
    pub swap_id: u64,
    pub refund: bool,
    pub ruled_at: u64,
    pub evidence_hashes: Vec<BytesN<32>>,
    pub ruled_by: Vec<Address>,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct RulingCancelledEvent {
    pub swap_id: u64,
    pub cancelled_by: Vec<Address>,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct RulingExecutedEvent {
    pub swap_id: u64,
    pub refund: bool,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct DisputeBondDepositedEvent {
    pub swap_id: u64,
    pub submitter: Address,
    pub bond_amount: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct DisputeBondForfeitedEvent {
    pub swap_id: u64,
    pub submitter: Address,
    pub bond_amount: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct DisputeBondRefundedEvent {
    pub swap_id: u64,
    pub submitter: Address,
    pub bond_amount: i128,
}

// ── #360: Admin Rollback Event ───────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct AdminRollbackEvent {
    pub swap_id: u64,
    pub reason: soroban_sdk::Bytes,
    pub buyer_refund: i128,
    pub seller_refund: i128,
    pub timestamp: u64,
}

// ── #313: Dispute Evidence Event ──────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct DisputeEvidenceSubmittedEvent {
    pub swap_id: u64,
    pub submitter: Address,
    pub evidence_hash: BytesN<32>,
}

#[contracttype]
#[derive(Clone)]
pub struct BatchSignedEvent {
    pub swap_ids: soroban_sdk::Vec<u64>,
    pub signer: Address,
}

// ── #347: Auction Types ───────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone)]
pub struct AuctionRecord {
    pub auction_id: u64,
    pub ip_id: u64,
    pub seller: Address,
    pub token: Address,
    pub min_bid: i128,
    pub highest_bid: i128,
    pub highest_bidder: Option<Address>,
    pub start_time: u64,
    pub end_time: u64,
    pub finalized: bool,
    /// #1355: Minimum raise over the current highest bid, in basis points
    /// (100 = 1%). Fixed at auction start. A bid must exceed the highest bid by
    /// at least this share, and by at least 1 unit.
    pub min_increment_bps: u32,
    /// #1355: A valid bid placed while `end_time - now <= anti_snipe_window_secs`
    /// moves `end_time` to `now + anti_snipe_window_secs`. Zero disables extension.
    pub anti_snipe_window_secs: u64,
    /// #1357: Set when finalization found the seller no longer owned the IP
    /// (transferred or revoked during the auction). No swap is created and the
    /// winning bid is credited back as a pending refund.
    pub failed: bool,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct AuctionStartedEvent {
    pub auction_id: u64,
    pub ip_id: u64,
    pub seller: Address,
    pub min_bid: i128,
    pub end_time: u64,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct BidPlacedEvent {
    pub auction_id: u64,
    pub bidder: Address,
    pub bid_amount: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct AuctionFinalizedEvent {
    pub auction_id: u64,
    pub winner: Option<Address>,
    pub winning_bid: i128,
}

// ── #349: Payment Schedule Types ──────────────────────────────────────────────

#[contracttype]
#[derive(Clone)]
pub struct PaymentSchedule {
    pub due_timestamp: u64,
    pub amount: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledPaymentMadeEvent {
    pub swap_id: u64,
    pub payment_index: u32,
    pub amount: i128,
    pub remaining_payments: u32,
}

// ── #350: Collateral Types ────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct CollateralDepositedEvent {
    pub swap_id: u64,
    pub buyer: Address,
    pub collateral_amount: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct CollateralReleasedEvent {
    pub swap_id: u64,
    pub buyer: Address,
    pub collateral_amount: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct CollateralRefundedEvent {
    pub swap_id: u64,
    pub buyer: Address,
    pub collateral_amount: i128,
}

// ── #355: Arbitration Request Event ───────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct ArbitrationRequestedEvent {
    pub swap_id: u64,
    pub requester: Address,
    pub evidence_hash: BytesN<32>,
}

// ── #356: Atomic Refund Event ─────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct AtomicRefundEvent {
    pub swap_id: u64,
    pub buyer: Address,
    pub refund_amount: i128,
    pub reason: soroban_sdk::String,
}

// ── #357: Batch Processing Events ─────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct BatchAcceptedEvent {
    pub swap_ids: Vec<u64>,
    pub buyer: Address,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct BatchKeysRevealedEvent {
    pub swap_ids: Vec<u64>,
    pub seller: Address,
}

/// #517: Payload published when a batch of swaps is cancelled.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct BatchCancelledEvent {
    pub swap_ids: Vec<u64>,
    pub canceller: Address,
    pub reasons: soroban_sdk::Vec<soroban_sdk::Bytes>,
}

/// #518: Per-swap fee breakdown entry for batch reveals.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SwapFeeBreakdown {
    pub swap_id: u64,
    pub price: i128,
    pub protocol_fee: i128,
    pub referral_fee: i128,
    pub seller_amount: i128,
}

/// #518: Payload published when batch keys are revealed with fee breakdown.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct BatchFeeBreakdownEvent {
    pub swap_ids: Vec<u64>,
    pub seller: Address,
    pub fees: soroban_sdk::Vec<SwapFeeBreakdown>,
}

// ── #358: Timeout Escalation Event ────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct TimeoutEscalationRequestedEvent {
    pub swap_id: u64,
    pub buyer: Address,
    pub new_expiry: u64,
}

// ── #352: Renegotiation Types ─────────────────────────────────────────────────

#[contracttype]
#[derive(Clone)]
pub struct RenegotiationOffer {
    pub new_price: i128,
    pub proposer: Address,
    pub timestamp: u64,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct RenegotiationProposedEvent {
    pub swap_id: u64,
    pub new_price: i128,
    pub proposer: Address,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct RenegotiationAcceptedEvent {
    pub swap_id: u64,
    pub new_price: i128,
    pub buyer: Address,
}

// ── #354: Insurance Types ─────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct InsurancePayoutEvent {
    pub swap_id: u64,
    pub buyer: Address,
    pub payout_amount: i128,
}

/// Solvency snapshot for one token's insurance pool.
///
/// `collateralized` is the invariant the contract cares about: while it holds,
/// every outstanding policy can be paid in full regardless of claim order.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct InsurancePoolStatus {
    /// Token the pool is denominated in.
    pub token: Address,
    /// Actual balance credited to the pool.
    pub balance: i128,
    /// Sum of coverage reserved by all outstanding policies.
    pub reserved: i128,
    /// True while `balance >= reserved`.
    pub collateralized: bool,
    /// `reserved - balance` when under-collateralized, else 0.
    pub shortfall: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct InsurancePoolFundedEvent {
    pub token: Address,
    pub funder: Address,
    pub amount: i128,
    pub new_balance: i128,
}

/// #1516: emitted when unreserved insurance pool funds leave the pool.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct InsurancePoolWithdrawnEvent {
    pub token: Address,
    pub recipient: Address,
    pub amount: i128,
    pub new_balance: i128,
}

// ── Rollback Event ────────────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SwapRolledBackEvent {
    pub swap_id: u64,
    pub buyer_refund: i128,
    pub treasury_penalty: i128,
}

// ── #519: Batch Swap Events ───────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct BatchInitiatedEvent {
    pub swap_ids: Vec<u64>,
    pub seller: Address,
    pub buyer: Address,
    pub count: u32,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct BatchRollbackEvent {
    pub swap_ids: Vec<u64>,
    pub caller: Address,
    pub count: u32,
}

// ── #515: Batch Escrow Arbitration Event ─────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct BatchEscrowArbitrationEvent {
    pub swap_ids: Vec<u64>,
    pub requester: Address,
    pub evidence_hash: BytesN<32>,
    pub count: u32,
}

// ── #516: Batch Timeout Auto-Resolve Event ────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct BatchTimeoutAutoResolvedEvent {
    pub swap_ids: Vec<u64>,
    pub count: u32,
}

// ── #980: Escrow Arbitrator Decision ───────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum ArbitratorDecision {
    /// Release funds to buyer (IP ownership transfer fails or is disputed)
    RefundToBuyer,
    /// Release funds to seller (IP ownership transfer is valid)
    ConfirmToSeller,
    /// Partial refund: both parties get a split amount
    PartialRefund(i128), // i128 is the amount refunded to buyer, rest to seller
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct EscrowSwapResolvedEvent {
    pub swap_id: u64,
    pub arbiter: Address,
    pub decision: ArbitratorDecision,
    pub timestamp: u64,
}

// ── #981: Swap Metadata and Deal Terms ─────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SwapMetadata {
    /// Versioned structured deal terms for compliance and transparency
    pub terms: Bytes,
    /// Version number for tracking deal term updates
    pub version: u32,
    /// Metadata blob containing deal context and conditions
    pub metadata: Bytes,
    /// Unix timestamp when metadata was set
    pub created_at: u64,
    /// Optional: reference URI for the full deal document
    pub terms_uri: Option<String>,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SwapMetadataUpdatedEvent {
    pub swap_id: u64,
    pub version: u32,
    pub terms_hash: BytesN<32>,
    pub timestamp: u64,
}

// ── #982: Batch Execution ─────────────────────────────────────────────────────

/// Execution mode for batch swaps - determines atomicity semantics.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub enum BatchExecutionMode {
    /// Atomic: all-or-nothing. Fails if any swap fails.
    Atomic,
    /// Partial: best-effort. Executes all possible swaps, skips failures.
    Partial,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct BatchSwapExecutedEvent {
    pub batch_id: BytesN<32>,
    pub swap_ids: Vec<u64>,
    pub successful: u32,
    pub failed: u32,
    pub timestamp: u64,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct BatchExecutionFailedEvent {
    pub batch_id: BytesN<32>,
    pub failed_swap_ids: Vec<u64>,
    pub reason: String,
}

// ── #1087: Buyer Escrow Release Events ────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct EscrowReleasedEvent {
    pub swap_id: u64,
    pub seller: Address,
    pub amount: i128,
    pub total_released: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct EscrowLockedEvent {
    pub swap_id: u64,
    pub caller: Address,
}

/// #1522: Outcome of `lock_escrow`. `AlreadyLocked` is returned when the escrow
/// was locked before the call, so callers can tell it apart from a new lock.
/// The `esc_lck` event is published only for `Locked`.
#[contracttype]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscrowLockOutcome {
    Locked,
    AlreadyLocked,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct EscrowDisputeResolvedEvent {
    pub swap_id: u64,
    pub released_to_seller: bool,
    pub amount: i128,
}

// ── #1088: Liquidity Pool Types ───────────────────────────────────────────────

/// Constant-product (x·y = k) pool for trading one IP commitment against a token.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct LiquidityPool {
    pub commitment_id: u64,
    pub token: Address,
    /// IP units held by the pool.
    pub ip_reserve: u64,
    /// Token units held by the pool.
    pub token_reserve: i128,
    /// Maximum price impact, in basis points, a single swap may cause.
    pub max_slippage_bps: u32,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct PoolCreatedEvent {
    pub commitment_id: u64,
    pub token: Address,
    pub ip_reserve: u64,
    pub token_reserve: i128,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct PoolSwapEvent {
    pub commitment_id: u64,
    pub buyer: Address,
    pub token_in: i128,
    pub ip_out: u64,
    pub ip_reserve: u64,
    pub token_reserve: i128,
}

/// #1352: emitted when the admin withdraws part of a pool's token reserve.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct LiquidityWithdrawnEvent {
    pub commitment_id: u64,
    pub admin: Address,
    pub amount: i128,
    pub token_reserve: i128,
}

/// #1352: emitted when the admin closes an empty pool and reclaims its reserve.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct PoolClosedEvent {
    pub commitment_id: u64,
    pub admin: Address,
    pub refunded: i128,
}

// ── #1089: Settlement Finality Types ──────────────────────────────────────────

/// A contract call executed once a swap's settlement is final. The callee
/// receives the swap id as its only argument.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct FinalityCallback {
    pub contract: Address,
    pub function: soroban_sdk::Symbol,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct FinalityCallbackExecutedEvent {
    pub swap_id: u64,
    pub contract: Address,
    pub function: soroban_sdk::Symbol,
    /// #1523: `true` if the callback returned normally, `false` if it failed.
    /// A failed callback does not stop the remaining callbacks from running.
    pub succeeded: bool,
}
