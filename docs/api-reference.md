# IP Registry API Reference

## Pagination

Collection endpoints return bounded pages instead of unbounded result sets.
`GET /v1/ip/owner/{owner}` accepts `limit` (default 50, maximum 200) and
`offset` (default 0), and returns `ip_ids`, `total_count`, and `has_more`.
`GET /v1/ip/owner/{owner}/cursor` accepts the same `limit` and an opaque
`cursor` returned as `next_cursor`; use the cursor endpoint when walking a
large collection to avoid repeatedly skipping earlier rows. A zero limit is
treated as one item, and malformed cursors return `400 Bad Request`.

Complete API documentation for the IP Registry smart contract.

---

## `commit_ip`

Timestamp a new IP commitment on-chain.

### Signature

```rust
pub fn commit_ip(env: Env, owner: Address, commitment_hash: BytesN<32>) -> u64
```

### Parameters

| Parameter | Type | Description |
|---|---|---|
| `env` | `Env` | Soroban environment (injected automatically) |
| `owner` | `Address` | The address that owns the IP. Must authorize the transaction. |
| `commitment_hash` | `BytesN<32>` | 32-byte cryptographic hash: `sha256(secret \|\| blinding_factor)` |

### Returns

`u64` — The unique IP ID assigned to this commitment. IDs start at 1 and increment sequentially.

### Panics

| Error | Code | Condition |
|---|---|---|
| `ZeroCommitmentHash` | 2 | `commitment_hash` is all zeros |
| `CommitmentAlreadyRegistered` | 3 | `commitment_hash` already exists on-chain |
| Auth error | — | `owner` does not authorize the transaction |

### Authorization

Requires `owner.require_auth()` — the transaction must be signed by the owner's private key.

### Example (Rust SDK)

```rust
let owner = Address::from_string("GABC...");
let secret = BytesN::from_array(&env, &[/* 32 bytes */]);
let blinding_factor = BytesN::from_array(&env, &[/* 32 random bytes */]);

let mut preimage = Bytes::new(&env);
preimage.append(&secret.into());
preimage.append(&blinding_factor.into());
let commitment_hash: BytesN<32> = env.crypto().sha256(&preimage).into();

let ip_id = registry.commit_ip(&owner, &commitment_hash);
```

### Example (REST API)

**POST** `/ip/commit`

**Request Body:**
```json
{
  "owner": "GABC...",
  "commitment_hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
}
```

**Response (200 OK):**
```json
1
```

---

## `batch_commit_ip`

Commit multiple IP hashes from the same owner in a single transaction. Reduces gas fees.

> ⚠️ **Not yet implemented** — REST API handler is stubbed (see handlers.rs:752). Contract functionality exists but RPC integration is pending.

### Signature

```rust
pub fn batch_commit_ip(env: Env, owner: Address, hashes: Vec<BytesN<32>>) -> Vec<u64>
```

### Parameters

| Parameter | Type | Description |
|---|---|---|
| `env` | `Env` | Soroban environment |
| `owner` | `Address` | Owner address (requires auth) |
| `hashes` | `Vec<BytesN<32>>` | Vector of commitment hashes to register |

### Returns

`Vec<u64>` — Vector of assigned sequential IP IDs.

### Panics

Same as `commit_ip` — panics if any hash is zero or already registered.

### Example (Rust SDK)

```rust
let hashes = Vec::from_array(&env, [hash1, hash2, hash3]);
let ip_ids = registry.batch_commit_ip(&owner, &hashes);
// ip_ids = [1, 2, 3]
```

### Example (REST API)

**POST** `/ip/batch`

**Request Body:**
```json
{
  "owner": "GABC...",
  "hashes": [
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "5feceb66ffc86f38d952786c6d696c79c2dbc239dd4e91b46729d73a27fb57e9"
  ]
}
```

**Response (200 OK):**
```json
[1, 2]
```

---

## `batch_commit_ip_anonymous`

Commit multiple IP hashes anonymously in a single transaction. The contract stores a blinded owner identifier alongside each commitment; the on-chain `owner` field is set to the contract address to avoid exposing the submitter.

### Signature

```rust
pub fn batch_commit_ip_anonymous(
    env: Env,
    blinded_owner: BytesN<32>,
    commitment_hashes: Vec<BytesN<32>>,
) -> Vec<u64>
```

### Parameters

| Parameter | Type | Description |
|---|---|---|
| `env` | `Env` | Soroban environment |
| `blinded_owner` | `BytesN<32>` | Off-chain blinded owner identifier (e.g. `sha256(owner \|\| nonce)`). Stored per commitment for later ownership proof. |
| `commitment_hashes` | `Vec<BytesN<32>>` | Non-empty vector of commitment hashes to register anonymously. |

### Returns

`Vec<u64>` — Assigned sequential IP IDs in the same order as the input hashes.

### Panics

| Error | Code | Condition |
|---|---|---|
| `ZeroCommitmentHash` | 2 | `commitment_hashes` is empty, or any hash is all zeros |
| `CommitmentAlreadyRegistered` | 3 | Any hash is already registered (including duplicates within the same batch) |

### Auth Model

No caller authorization is required. The submitter's identity is intentionally not recorded on-chain.

### Events

One event is emitted per commitment hash:

- **Topics:** `(symbol_short!("ip_commit_anon"), contract_address)`
- **Data:** `(ip_id: u64, timestamp: u64, blinded_owner: BytesN<32>)`

### Storage

Per commitment hash, two persistent storage keys are written:

| Key | Value | Purpose |
|---|---|---|
| `CommitmentOwner(hash)` | contract address | Global duplicate guard |
| `AnonymousOwner(hash)` | `blinded_owner` | Ownership proof pointer |

Anonymous commits do **not** populate `OwnerIps` — they will not appear in `list_ip_by_owner` for any address.

### Example (Rust SDK)

```rust
// Construct blinded owner: sha256(real_owner_bytes || random_nonce)
let mut preimage = Bytes::new(&env);
preimage.append(&owner_bytes);
preimage.append(&nonce_bytes);
let blinded_owner: BytesN<32> = env.crypto().sha256(&preimage).into();

let hashes = Vec::from_array(&env, [hash1, hash2]);
let ip_ids = registry.batch_commit_ip_anonymous(&blinded_owner, &hashes);
// ip_ids = [1, 2]
```

### Example (REST API)

**POST** `/ip/batch/anonymous`

**Request Body:**
```json
{
  "blinded_owner": "a1b2c3d4...",
  "commitment_hashes": [
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "5feceb66ffc86f38d952786c6d696c79c2dbc239dd4e91b46729d73a27fb57e9"
  ]
}
```

**Response (200 OK):**
```json
[1, 2]
```

---

## `get_anonymous_owner`

Retrieve the blinded owner identifier stored for an anonymous commitment.

### Signature

```rust
pub fn get_anonymous_owner(env: Env, commitment_hash: BytesN<32>) -> Option<BytesN<32>>
```

### Parameters

| Parameter | Type | Description |
|---|---|---|
| `env` | `Env` | Soroban environment |
| `commitment_hash` | `BytesN<32>` | The commitment hash to look up |

### Returns

`Option<BytesN<32>>` — The blinded owner identifier if the hash was registered via `batch_commit_ip_anonymous`, or `None` if no anonymous owner record exists (e.g. the hash was committed via `commit_ip`).

### Panics

This function does not panic.

### Example (Rust SDK)

```rust
let blinded = registry.get_anonymous_owner(&commitment_hash);
match blinded {
    Some(b) => println!("Blinded owner: {:?}", b),
    None => println!("Not an anonymous commitment"),
}
```

---


## `get_ip`

Retrieve an IP record by ID.

> ⚠️ **Not yet implemented** — REST API handler is stubbed (see handlers.rs:117). Contract functionality exists but RPC integration is pending.

### Signature

```rust
pub fn get_ip(env: Env, ip_id: u64) -> IpRecord
```

### Parameters

| Parameter | Type | Description |
|---|---|---|
| `env` | `Env` | Soroban environment |
| `ip_id` | `u64` | The unique identifier of the IP to retrieve |

### Returns

`IpRecord` struct:

```rust
pub struct IpRecord {
    pub ip_id: u64,
    pub owner: Address,
    pub commitment_hash: BytesN<32>,
    pub timestamp: u64,
    pub revoked: bool,
}
```

| Field | Type | Description |
|---|---|---|
| `ip_id` | `u64` | Unique identifier |
| `owner` | `Address` | Current owner's address |
| `commitment_hash` | `BytesN<32>` | The cryptographic commitment |
| `timestamp` | `u64` | Ledger timestamp when IP was committed |
| `revoked` | `bool` | Whether the IP has been revoked |

### Panics

| Error | Code | Condition |
|---|---|---|
| `IpNotFound` | 1 | IP record does not exist |

### Example (Rust SDK)

```rust
let record = registry.get_ip(&ip_id);
println!("Owner: {}", record.owner);
println!("Timestamp: {}", record.timestamp);
```

### Example (REST API)

**GET** `/ip/1`

**Response (200 OK):**
```json
{
  "ip_id": 1,
  "owner": "GABC...",
  "commitment_hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
  "timestamp": 1713994200,
  "revoked": false
}
```

---

## `verify_commitment`

Verify that a secret and blinding factor match a stored commitment hash.

> ⚠️ **Not yet implemented** — REST API handler is stubbed (see handlers.rs:167). Contract functionality exists but RPC integration is pending.

### Signature

```rust
pub fn verify_commitment(
    env: Env,
    ip_id: u64,
    secret: BytesN<32>,
    blinding_factor: BytesN<32>,
) -> bool
```

### Parameters

| Parameter | Type | Description |
|---|---|---|
| `env` | `Env` | Soroban environment |
| `ip_id` | `u64` | The IP to verify |
| `secret` | `BytesN<32>` | The 32-byte secret used to create the commitment |
| `blinding_factor` | `BytesN<32>` | The 32-byte blinding factor used to create the commitment |

### Returns

`bool` — `true` if `sha256(secret || blinding_factor)` matches the stored commitment hash, `false` otherwise.

### Panics

| Error | Code | Condition |
|---|---|---|
| `IpNotFound` | 1 | IP record does not exist |

### Example (Rust SDK)

```rust
let is_valid = registry.verify_commitment(&ip_id, &secret, &blinding_factor);
if is_valid {
    println!("Commitment verified!");
}
```

### Example (REST API)

**POST** `/ip/verify`

**Request Body:**
```json
{
  "ip_id": 1,
  "secret": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
  "blinding_factor": "5feceb66ffc86f38d952786c6d696c79c2dbc239dd4e91b46729d73a27fb57e9"
}
```

**Response (200 OK):**
```json
{
  "valid": true
}
```

---

## `list_ip_by_owner`

List all IP IDs owned by an address.

### Signature

```rust
pub fn list_ip_by_owner(env: Env, owner: Address) -> Vec<u64>
```

### Parameters

| Parameter | Type | Description |
|---|---|---|
| `env` | `Env` | Soroban environment |
| `owner` | `Address` | The address to list IPs for |

### Returns

`Vec<u64>` — Vector of all IP IDs owned by the address. Returns an empty vector if the address has no IPs.

### Panics

This function does not panic.

### Example (Rust SDK)

```rust
let ip_ids = registry.list_ip_by_owner(&owner);
for ip_id in ip_ids.iter() {
    let record = registry.get_ip(&ip_id);
    println!("IP {}: {}", ip_id, record.commitment_hash);
}
```

### Example (REST API)

**GET** `/ip/owner/GABC...`

**Response (200 OK):**
```json
{
  "ip_ids": [1, 2, 5]
}
```

---

## `transfer_ip`

Transfer IP ownership to a new address.

> ⚠️ **Not yet implemented** — REST API handler is stubbed (see handlers.rs:138). Contract functionality exists but RPC integration is pending.

### Signature

```rust
pub fn transfer_ip(env: Env, ip_id: u64, new_owner: Address)
```

### Parameters

| Parameter | Type | Description |
|---|---|---|
| `env` | `Env` | Soroban environment |
| `ip_id` | `u64` | The IP to transfer |
| `new_owner` | `Address` | The address that will become the new owner |

### Returns

This function does not return a value.

### Panics

| Error | Code | Condition |
|---|---|---|
| `IpNotFound` | 1 | IP record does not exist |
| Auth error | — | Current owner does not authorize the transaction |

### Authorization

Requires `record.owner.require_auth()` — the current owner must sign the transaction.

### Example (Rust SDK)

```rust
registry.transfer_ip(&ip_id, &new_owner);
```

### Example (REST API)

**POST** `/ip/transfer`

**Request Body:**
```json
{
  "ip_id": 1,
  "new_owner": "GDEF..."
}
```

**Response (200 OK):**
```json
{}
```

---

## `revoke_ip`

Revoke an IP record, marking it as invalid. Revoked IPs cannot be swapped.

### Signature

```rust
pub fn revoke_ip(env: Env, ip_id: u64)
```

### Parameters

| Parameter | Type | Description |
|---|---|---|
| `env` | `Env` | Soroban environment |
| `ip_id` | `u64` | The IP to revoke |

### Returns

This function does not return a value.

### Panics

| Error | Code | Condition |
|---|---|---|
| `IpNotFound` | 1 | IP record does not exist |
| `IpAlreadyRevoked` | 4 | IP is already revoked |
| Auth error | — | Owner does not authorize the transaction |

### Authorization

Requires `record.owner.require_auth()` — only the current owner can revoke.

### Example (Rust SDK)

```rust
registry.revoke_ip(&ip_id);
```

### Example (REST API)

**POST** `/ip/revoke` (Note: Custom endpoint for revocation)

**Request Body:**
```json
{
  "ip_id": 1
}
```

**Response (200 OK):**
```json
{}
```

---

## `is_ip_owner`

Check if an address owns a specific IP.

### Signature

```rust
pub fn is_ip_owner(env: Env, ip_id: u64, address: Address) -> bool
```

### Parameters

| Parameter | Type | Description |
|---|---|---|
| `env` | `Env` | Soroban environment |
| `ip_id` | `u64` | The IP to check |
| `address` | `Address` | The address to check for ownership |

### Returns

`bool` — `true` if the address owns the IP, `false` otherwise. Returns `false` if the IP does not exist.

### Panics

This function does not panic.

### Example

```rust
if registry.is_ip_owner(&ip_id, &address) {
    println!("Address owns this IP");
}
```

---

## Error Codes

| Error | Code | Description |
|---|---|---|
| `IpNotFound` | 1 | IP record does not exist |
| `ZeroCommitmentHash` | 2 | Commitment hash is all zeros |
| `CommitmentAlreadyRegistered` | 3 | Commitment hash already registered |
| `IpAlreadyRevoked` | 4 | IP is already revoked |
| `UnauthorizedUpgrade` | 5 | Caller is not admin (upgrade only) |
| `NotInitialized` | 36 | An admin-gated function was called before `initialize` set a real admin |
| `AlreadyInitialized` | 37 | `initialize` was called on a contract that already has an admin |
| `IncompatibleUpgrade` | 38 | `validate_upgrade`'s candidate manifest is missing a function/storage key/error code the current contract relies on, or renumbers an existing error code |

---

## Events

### `ip_commit`

Emitted when a new IP is committed.

**Topics:** `(symbol_short!("ip_commit"), owner: Address)`  
**Data:** `(ip_id: u64, timestamp: u64)`

---

## Storage Keys

| Key | Type | Description |
|---|---|---|
| `IpRecord(u64)` | Persistent | Stores IP record by ID |
| `OwnerIps(Address)` | Persistent | Maps owner → Vec of IP IDs |
| `NextId` | Persistent | Next available IP ID (monotonic counter) |
| `CommitmentOwner(BytesN<32>)` | Persistent | Maps commitment hash → owner (duplicate detection) |
| `Admin` | Persistent | Admin address gating admin-only functions; set once via `initialize(admin)` (never auto-derived), rotatable in two steps via `propose_admin(new_admin)` then `accept_admin()` (signed by the nominee); `cancel_admin_proposal()` withdraws a nomination |

---

## TTL Management

Every persistent storage write extends the entry's TTL using `LEDGER_BUMP` for both
the threshold and extension duration: 6,307,200 ledgers (about one year at 5 seconds
per ledger). See the [persistent storage TTL policy](soroban-resource-limits.md#persistent-storage-ttl-policy-1147)
for enforcement details.

---

## Related Documentation

- [Commitment Scheme](commitment-scheme.md) — How to construct valid commitment hashes
- [Atomic Swap Flow](atomic-swap.md) — How to sell IP using atomic swaps
- [Security Considerations](security.md) — Best practices for secret management

---

## Tiered Access Control

IP owners can grant other addresses tiered read/verify/transfer access without transferring ownership.

### Access Tiers

| Level | Name | Permissions |
|---|---|---|
| `1` | **view** | Read IP metadata |
| `2` | **verify** | View + verify the commitment |
| `3` | **transfer** | View + verify + initiate transfer |

Tiers are hierarchical: a grantee with level 3 satisfies checks for levels 1 and 2. The owner always has full access (level 3) regardless of grants.

---

### `grant_ip_access`

Grant tiered access to an IP for a third party. Owner-only. Granting to an address that already has a grant updates the level.

```rust
pub fn grant_ip_access(env: Env, ip_id: u64, grantee: Address, access_level: u32)
```

| Parameter | Type | Description |
|---|---|---|
| `ip_id` | `u64` | The IP to grant access to |
| `grantee` | `Address` | The address receiving access |
| `access_level` | `u32` | `1` = view, `2` = verify, `3` = transfer |

**Panics:** `Unauthorized` (6) if `access_level` is 0 or > 3, or caller is not the owner.

**Event:** `(symbol_short!("ac_grant"), ip_id)` → `(grantee, access_level)`

```rust
// Grant verify access to a partner
registry.grant_ip_access(&ip_id, &partner, &2u32);
```

---

### `revoke_ip_access`

Revoke access from a grantee. Owner-only. No-op if the grantee has no grant.

```rust
pub fn revoke_ip_access(env: Env, ip_id: u64, grantee: Address)
```

**Event:** `(symbol_short!("ac_revoke"), ip_id)` → `grantee`

```rust
registry.revoke_ip_access(&ip_id, &partner);
```

---

### `check_ip_access`

Check whether an address has at least the required access level for an IP.

```rust
pub fn check_ip_access(env: Env, ip_id: u64, grantee: Address, required_level: u32) -> bool
```

Returns `true` if the grantee's level ≥ `required_level`, or if `grantee` is the owner.

```rust
if registry.check_ip_access(&ip_id, &caller, &2u32) {
    // caller can verify the commitment
}
```

---

### `get_ip_access_grants`

Return all active access grants for an IP.

```rust
pub fn get_ip_access_grants(env: Env, ip_id: u64) -> Vec<IpAccessGrant>
```

Returns a `Vec<IpAccessGrant>` where each entry has `grantee: Address` and `access_level: u32`.

---

## Issue #458 / #780 — Batch Verification

Two batch entry points, named for exactly what they disclose. See
`docs/commitment-scheme.md` for the full write-up of both, including the
Fiat-Shamir Schnorr construction behind the hiding path.

### `reveal_and_verify_commitments`

Verify multiple IP commitments in a single call by having the caller reveal the `secret` and `blinding_factor` used to create each one. Each request recomputes `sha256(secret || blinding_factor)` and checks it against the stored commitment hash using constant-time comparison. **This discloses both values on-chain — it is not a zero-knowledge proof.** Use it only when the caller intends to disclose; for a proof that discloses nothing, see `batch_verify_commitments` below.

```rust
pub fn reveal_and_verify_commitments(env: Env, requests: Vec<VerifyRequest>) -> Vec<VerifyResult>
```

#### `VerifyRequest`

| Field | Type | Description |
|---|---|---|
| `ip_id` | `u64` | The IP ID to verify |
| `secret` | `BytesN<32>` | The secret used when committing — disclosed on-chain |
| `blinding_factor` | `BytesN<32>` | The blinding factor used when committing — disclosed on-chain |

#### `VerifyResult`

| Field | Type | Description |
|---|---|---|
| `ip_id` | `u64` | The IP ID that was verified |
| `valid` | `bool` | `true` if the proof is correct |

#### Panics

Panics with `IpNotFound` (code 1) if any `ip_id` does not exist.

#### Example

```rust
let requests = vec![
    VerifyRequest { ip_id: 1, secret: s1, blinding_factor: b1 },
    VerifyRequest { ip_id: 2, secret: s2, blinding_factor: b2 },
];
let results = client.reveal_and_verify_commitments(&requests);
// results[0].valid == true/false
```

### `batch_verify_commitments`

Verify multiple IP commitments in a single call with a **real zero-knowledge proof**: each request supplies a `HidingCommitmentProof` — a non-interactive Fiat-Shamir Schnorr proof of knowledge of a Pedersen commitment's opening — and never the `secret` or `blinding_factor` itself. Only applies to IPs whose `commitment_hash` was committed as a Pedersen point (`secret·G + blinding_factor·H` over Ristretto255) rather than a SHA-256 hash; a request against a SHA-256-based commitment simply fails to verify (`valid: false`), it does not panic.

```rust
pub fn batch_verify_commitments(env: Env, requests: Vec<HidingVerifyRequest>) -> Vec<VerifyResult>
```

#### `HidingCommitmentProof`

| Field | Type | Description |
|---|---|---|
| `r` | `BytesN<32>` | Compressed Ristretto255 point `R = k_secret·G + k_blinding·H` |
| `s_secret` | `BytesN<32>` | Response scalar `s_secret = k_secret + e·secret` (mod L) |
| `s_blinding` | `BytesN<32>` | Response scalar `s_blinding = k_blinding + e·blinding_factor` (mod L) |

#### `HidingVerifyRequest`

| Field | Type | Description |
|---|---|---|
| `ip_id` | `u64` | The IP ID to verify |
| `proof` | `HidingCommitmentProof` | The zero-knowledge proof of the commitment's opening |

#### Panics

Panics with `IpNotFound` (code 1) if any `ip_id` does not exist. An invalid or malformed proof (or a non-Pedersen `commitment_hash`) does not panic — it yields `valid: false`.

#### Example

```rust
// Off-chain: compute commitment = secret·G + blinding_factor·H, and a
// proof of its opening (see docs/commitment-scheme.md). Neither secret
// nor blinding_factor is ever sent to the contract.
let requests = vec![
    HidingVerifyRequest { ip_id: 1, proof: proof1 },
    HidingVerifyRequest { ip_id: 2, proof: proof2 },
];
let results = client.batch_verify_commitments(&requests);
// results[0].valid == true/false
```

---

## Issue #462 — Batch Staking for IP Commitments

### `batch_stake_commitments`

Stake XLM against multiple IP commitments in a single contract call. Each `ip_ids[i]` is paired with `amounts[i]` and requires the corresponding IP owner to authorize the transaction.

```rust
pub fn batch_stake_commitments(env: Env, ip_ids: Vec<u64>, amounts: Vec<i128>)
```

#### Panics

- `BatchSizeMismatch` if `ip_ids.len() != amounts.len()`
- `AlreadyStaked` if any IP already has an active stake
- `StakeNotFound` is not returned by this call; it only operates on existing IPs

#### Example

```rust
let ip_ids = vec![1u64, 2u64];
let amounts = vec![100i128, 200i128];
client.batch_stake_commitments(&ip_ids, &amounts);
```

---

## Issue #463 — Batch Reputation Update for Multiple Commitments

### `batch_update_reputation`

Update reputation scores for multiple IP commitments in one call. Each `ip_ids[i]` is used to resolve the owner, and `score_deltas[i]` is applied to that owner's reputation record.

```rust
pub fn batch_update_reputation(env: Env, ip_ids: Vec<u64>, score_deltas: Vec<i64>)
```

#### Panics

- `BatchSizeMismatch` if `ip_ids.len() != score_deltas.len()`
- `Unauthorized` if the caller is not the configured admin
- `IpNotFound` if any IP ID does not exist

#### Example

```rust
let ip_ids = vec![1u64, 2u64];
let score_deltas = vec![10i64, -5i64];
client.batch_update_reputation(&ip_ids, &score_deltas);
```

---

## Issue #459 — Hierarchical Storage for Commitments

Organises IP commitments in a two-level hierarchy: `owner → category → ip_ids`. This enables O(1) category-scoped lookups without scanning the full owner index.

### Category Schema

Categories are human-readable hierarchical paths (e.g. `"Software/Cryptography/ZK-Proofs"`)
that are hashed with SHA-256 to produce a 32-byte category hash for on-chain storage.

**Constants:**

| Constant | Value | Description |
|---|---|---|
| `MAX_CATEGORY_DEPTH` | `10` | Maximum number of segments in a category path |

**Types:**

```rust
/// Metadata for a registered category path.
pub struct CategoryInfo {
    pub path: Bytes,  // full category path e.g. "Software/Cryptography/ZK-Proofs"
    pub depth: u32,   // number of segments (3 for the example above)
}
```

**Error Codes:**

| Error | Code | Description |
|---|---|---|
| `InvalidCategoryHash` | 32 | Category hash is all zeros |
| `InvalidCategoryDepth` | 33 | Category path exceeds `MAX_CATEGORY_DEPTH` |
| `CategoryNotFound` | 34 | Category hash not registered |
| `CategoryQuotaExceeded` | 90 | Caller already has as many registered category paths as the quota allows (#1503) |

### `register_category_path`

Register a category path and compute its hash. Stores the depth for subsequent validation.

```rust
pub fn register_category_path(env: Env, caller: Address, path: Bytes) -> BytesN<32>
```

| Parameter | Type | Description |
|---|---|---|
| `caller` | `Address` | Account registering the path. Must authorize the call (#1503). |
| `path` | `Bytes` | Human-readable path, e.g. `b"Software/Cryptography/ZK-Proofs"` |

**Returns:** The SHA-256 hash of the path as `BytesN<32>`.

Each distinct path the caller registers first counts once toward that caller's quota.
The default quota is `DEFAULT_CATEGORY_QUOTA` (100). The admin can change it with
`set_category_quota`. Re-registering a path that already exists does not use quota and
keeps its original registrant. A registration fee is not charged.

Panics with `InvalidCategoryDepth` if the path exceeds `MAX_CATEGORY_DEPTH` segments.
Panics with `CategoryQuotaExceeded` if the caller is at quota and the path is new. The
depth check runs first, so a rejected path never uses quota.

### `set_category_quota`

Admin only. Sets the maximum number of distinct category paths one caller may register.
A quota of `0` blocks new paths for everyone. Lowering the quota does not remove paths
that were already registered.

```rust
pub fn set_category_quota(env: Env, quota: u32)
```

### `get_category_quota` / `get_category_count`

```rust
pub fn get_category_quota(env: Env) -> u32
pub fn get_category_count(env: Env, caller: Address) -> u32
```

`get_category_quota` returns the configured quota, or `DEFAULT_CATEGORY_QUOTA` if none is set.
`get_category_count` returns how many distinct paths the caller has registered.

### `validate_category`

Validate that a category hash is registered and has a valid depth.

```rust
pub fn validate_category(env: Env, category_hash: BytesN<32>)
```

Panics with `InvalidCategoryHash` if the hash is all zeros, `CategoryNotFound` if the
category has not been registered, or `InvalidCategoryDepth` if the stored depth exceeds
the maximum.

### `assign_ip_to_category`

Assign an IP to a registered category within the owner's hierarchy. Only the IP owner
may call this. The category must have been previously registered via `register_category_path`.

```rust
pub fn assign_ip_to_category(env: Env, ip_id: u64, category_hash: BytesN<32>)
```

| Parameter | Type | Description |
|---|---|---|
| `ip_id` | `u64` | The IP to categorise |
| `category_hash` | `BytesN<32>` | 32-byte hash identifying the category (from `register_category_path`) |

Panics with `IpNotFound` if the IP does not exist, `InvalidCategoryHash` if the hash
is invalid, `CategoryNotFound` if unregistered, or auth error if caller is not the owner.
Duplicate assignments are silently ignored.

### `list_ip_by_category`

List all IP IDs for an owner within a specific category.

```rust
pub fn list_ip_by_category(env: Env, owner: Address, category_hash: BytesN<32>) -> Vec<u64>
```

Returns an empty vector if the owner has no IPs in that category.

### `list_owner_categories`

List all category hashes registered for an owner.

```rust
pub fn list_owner_categories(env: Env, owner: Address) -> Vec<BytesN<32>>
```

Returns an empty vector if the owner has no categories.

#### Example

```rust
// Register a hierarchical category
let path = Bytes::from_slice(&env, b"Software/Cryptography/ZK-Proofs");
let cat_hash = client.register_category_path(&owner, &path);

// Assign IP to category
client.assign_ip_to_category(&ip_id, &cat_hash);

// Query
let ids = client.list_ip_by_category(&owner, &cat_hash);
let cats = client.list_owner_categories(&owner);
```

---

## Input Validation Framework

All REST and GraphQL endpoints enforce comprehensive input validation to prevent injection attacks and ensure data consistency.

### Validation Principles

1. **OWASP Top 10 Compliance**: Protection against injection, XSS, and path traversal attacks
2. **Length Limits**: All strings limited to 10,000 characters; arrays to 1,000 items; addresses/URLs to 512 characters
3. **Null Byte Prevention**: Automatic detection and rejection of null byte injection (severity: HIGH)
4. **Type Safety**: Strong validation of data types and formats
5. **Composable Rules**: ValidationRules trait enables flexible, chainable validators

### Validation Error Response Format

All validation failures return HTTP 400 (Bad Request) with a standardized error response:

```json
{
  "error": "Request validation failed",
  "details": [
    {
      "field": "address",
      "message": "Invalid Stellar address format",
      "severity": "High"
    }
  ],
  "timestamp": "2024-01-15T10:30:45Z"
}
```

### Error Severity Levels

| Severity | Meaning | Action |
|---|---|---|
| `High` | Security or critical correctness issue | Request rejected immediately |
| `Medium` | Data quality issue | Request rejected, user should correct input |
| `Low` | Minor issue | Request rejected, typically informational |

### Field Validation Rules

#### Stellar Address (`address`)
- **Format**: Exactly 56 characters, starts with 'G'
- **Allowed Characters**: Base32 alphanumeric
- **Max Length**: 512 characters
- **Injection Protection**: Null bytes rejected
- **Examples**:
  - ✓ `GBRPYHIL2CI3WHZDTOOQFC6EB4KJJGUJJBBQ5ECVVF7C3UFOCHJEAZD`
  - ✗ `INVALID` (too short)
  - ✗ `0BRPYHIL...` (wrong first character)

#### Commitment Hash (`commitment_hash`, `hash`)
- **Format**: Hex-encoded 32-byte value (64 hex characters)
- **Allowed Characters**: 0-9, a-f, A-F
- **Max Length**: 10,000 characters
- **Examples**:
  - ✓ `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`
  - ✗ `e3b0c442` (too short)
  - ✗ `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b85g` (invalid hex)

#### Amount (`amount`, `price`, `balance`)
- **Type**: Positive 64-bit integer (>0)
- **Range**: 1 to 2^63 - 1
- **Examples**:
  - ✓ `1000`
  - ✗ `0` (must be positive)
  - ✗ `-100` (negative)

#### Timestamp (`timestamp`, `created_at`, `expires_at`)
- **Type**: Unix timestamp (seconds since epoch)
- **Valid Range**: 2000-01-01 to 2100-01-01
- **Examples**:
  - ✓ `1672531200` (2023-01-01)
  - ✗ `100` (too early)
  - ✗ `9999999999` (too far in future)

#### URL (`webhook_url`)
- **Format**: Must start with `http://` or `https://`
- **Max Length**: 512 characters
- **Injection Protection**: Null bytes rejected
- **Examples**:
  - ✓ `https://example.com/webhook`
  - ✗ `ftp://example.com` (unsupported protocol)
  - ✗ `example.com` (missing protocol)

#### Array Length (`ip_ids`, `prices`, `buyers`)
- **Min Length**: 1 item (cannot be empty)
- **Max Length**: 1,000 items
- **Validation**: No duplicate items allowed

#### String (`owner_name`, `description`)
- **Min Length**: 1 character (non-empty)
- **Max Length**: 10,000 characters
- **Injection Protection**: Null bytes rejected

### Composable Validation Example

Create custom validation rules by combining built-in validators:

```rust
use crate::validation::{
    ValidationRules, AddressValidationRule, AmountValidationRule,
};

let address_rule = AddressValidationRule {
    address: user_address.to_string(),
    field_name: "owner".to_string(),
};

let amount_rule = AmountValidationRule {
    amount: price,
    field_name: "price".to_string(),
};

// Chain rules together
let combined = address_rule.chain(Box::new(amount_rule));
match combined.validate() {
    Ok(_) => { /* proceed */ },
    Err(errors) => { /* handle errors */ },
}
```

### GraphQL Validation

GraphQL requests validate input at the resolver level. All scalar inputs use the same validation rules as REST endpoints.

### GraphQL Depth and Complexity Limits

The GraphQL endpoint enforces a maximum query depth and a maximum query
complexity so that a deeply nested or wide query cannot consume unbounded CPU
and memory. Both limits are applied before execution; a query that exceeds
either one is rejected without running any resolver.

| Setting | Environment variable | Default |
|---|---|---|
| Maximum query depth | `GRAPHQL_MAX_DEPTH` | `10` |
| Maximum query complexity | `GRAPHQL_MAX_COMPLEXITY` | `1000` |

Depth counts nested selection sets from the root query or mutation. Complexity
is the sum of the estimated cost of every selected field, so a wide query with
many sibling fields is bounded as well as a deeply nested one.

A rejected query returns HTTP `400 Bad Request` with a GraphQL error body whose
message identifies which limit was exceeded:

```json
{
  "errors": [
    {
      "message": "Query is nested too deep: depth 12 exceeds the maximum of 10",
      "locations": [{ "line": 1, "column": 1 }]
    }
  ]
}
```

```json
{
  "errors": [
    {
      "message": "Query is too complex: complexity 1500 exceeds the maximum of 1000",
      "locations": [{ "line": 1, "column": 1 }]
    }
  ]
}
```

Clients should request only the fields they need and split large queries into
several smaller ones. Operators can raise the limits through the environment
variables above, but should keep them as low as their clients allow.

### GraphQL Introspection

Introspection is **disabled by default outside development**. In production the
schema cannot be enumerated through `__schema` or `__type` queries; such a query
is rejected with a GraphQL error and no schema data is returned.

| Environment variable | Values | Default |
|---|---|---|
| `GRAPHQL_INTROSPECTION` | `true`, `false` | `true` when the server runs in development mode, `false` otherwise |

Set `GRAPHQL_INTROSPECTION=true` explicitly to enable introspection in a
non-development environment (for example, a staging deployment used to generate
client code). Leaving it unset in production keeps introspection off.

### Metrics Endpoint

`/metrics` is **not** part of the public API surface. It exposes request counts,
error rates, and internal labels, so it is protected in two ways:

- **Separate internal port** — metrics are served on the internal metrics
  listener rather than the public API port, so they are only reachable from the
  internal network.
- **Bearer token** — when the metrics listener is exposed, scrapes must send
  `Authorization: Bearer <token>`. Requests without a valid token are refused
  with `401 Unauthorized` and no metrics are returned.

The Prometheus scrape configuration must therefore target the internal metrics
port and include the bearer token:

```yaml
scrape_configs:
  - job_name: ip-registry-api
    metrics_path: /metrics
    authorization:
      type: Bearer
      credentials_file: /etc/prometheus/ip-registry-metrics-token
    static_configs:
      - targets: ["ip-registry-api-internal:9090"]
```

Example mutation with validation:

```graphql
mutation {
  commitIp(input: {
    owner: "GBRPYHIL2CI3WHZDTOOQFC6EB4KJJGUJJBBQ5ECVVF7C3UFOCHJEAZD"
    commitmentHash: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
  }) {
    ipId
    status
  }
}
```

### Security Considerations

1. **Null Byte Injection**: All string fields are checked for `\0` characters (OWASP injection prevention)
2. **Length Limits**: Prevents DoS attacks via excessively large payloads
3. **Type Coercion**: No automatic type conversion; strict type checking required
4. **Array Bounds**: Prevents memory exhaustion via large batch operations
5. **Timestamp Bounds**: Prevents logic errors from unrealistic timestamps

### Validation Middleware

A request-level middleware enforces validation before handlers execute:

```rust
.layer(middleware::from_fn(validation_middleware::validation_logging_middleware))
```

All validation failures are logged for monitoring and audit purposes.

---

## API Versioning Policy (#632)

### Version Scheme

The API uses **semantic versioning** (MAJOR.MINOR.PATCH):

- **MAJOR**: Breaking changes (incompatible API changes)
- **MINOR**: Backward-compatible functionality additions
- **PATCH**: Backward-compatible bug fixes

### Supported Versions

| Version | Status | Released | Deprecation Date | Sunset Date |
|---|---|---|---|---|
| `1.0.0` | Current (Stable) | 2026-03-27 | — | — |
| `1.1.0` | Stable | 2026-04-15 | — | — |
| `2.0.0` | Beta | 2026-06-24 | TBD | TBD |

### Version Negotiation

Clients can specify the desired API version in two ways:

#### 1. Header-Based (Recommended)

Use the `X-API-Version` or `Accept-Version` header:

```
X-API-Version: 1.0.0
Accept-Version: 1.0.0
```

If no version header is provided, the latest stable version is used.

#### 2. URL-Based

Use the version prefix in the URL path:

```
/v1/ip/commit     → version 1.0.0
/v2/ip/commit     → version 2.0.0
```

### Response Headers

Every API response includes version information headers:

| Header | Description | Example |
|---|---|---|
| `API-Version` | Current API version | `1.0.0` |
| `X-API-Version` | Current API version | `1.0.0` |
| `Deprecation` | Whether this version is deprecated | `true` |
| `Sunset` | When deprecated versions will be removed | `Sun, 31 Dec 2027 23:59:59 GMT` |

### Deprecation Warnings (#632)

Requests using a deprecated version receive the following headers:

- `Deprecation: true` — warns clients that the version is deprecated
- `Sunset: <RFC 1123 date>` — indicates when the version will be removed

Clients should monitor these headers and migrate to newer versions before the sunset date.

### Version Compatibility

Use the `/v1/version/compatibility` endpoint to check compatibility between versions:

```json
GET /v1/version/compatibility?from=1.0.0&to=2.0.0

{
  "from_version": "1.0.0",
  "to_version": "2.0.0",
  "compatible": false,
  "breaking_changes": ["Major version change - review API changes"],
  "migration_guide": "See docs/api-reference.md for migration guide"
}
```

### Compatibility Rules

- Same MAJOR version → compatible (e.g., `1.0.0` → `1.1.0`)
- Different MAJOR version → incompatible (e.g., `1.x` → `2.x`)
- Breaking changes trigger a MAJOR version bump
- New features trigger a MINOR version bump
- Bug fixes trigger a PATCH version bump

### Migration Guide

When migrating between major versions:

1. **Check compatibility**: Use the `/v1/version/compatibility` endpoint
2. **Update headers**: Set `X-API-Version` header to the new version
3. **Test in staging**: Verify your integration against the new version
4. **Monitor deprecation headers**: Watch for `Deprecation` and `Sunset` headers
5. **Migrate before sunset**: Complete migration before the sunset date

## Documentation endpoint

The API server serves its generated API documentation directly, so the
reference is always available alongside the running service.

| Property | Value |
|---|---|
| Path | `GET /docs` |
| Response format | `text/html` (rendered documentation page) |
| Auth | None — publicly readable |

The handler is mounted in the main router and returns `200 OK` with the
rendered documentation body. Any other method on `/docs` is rejected by the
router.

## Connection limits (WebSocket and SSE)

Streaming endpoints (`websocket.rs` and `events.rs`) enforce connection caps so
that a single client cannot exhaust file descriptors or memory.

| Limit | Scope | Behavior when exceeded |
|---|---|---|
| Global connection cap | All streaming connections on the process | New connection is rejected (closed immediately) |
| Per-IP connection cap | Connections from one source IP | New connection from that IP is rejected; other IPs are unaffected |
| Idle timeout | Per connection | Connection is closed after the configured idle period with no traffic |

The TCP peer address is used for per-IP accounting, consistent with rate
limiting (see [Proxy deployment](#proxy-deployment)). The number of currently
open streaming connections is exported as a metric so operators can alert on
saturation before the caps are hit.

## Rate limiting

The HTTP API uses token buckets to allow short bursts while recovering quota
continuously. Every request must have capacity in the global and source-IP
buckets. Authenticated requests must also have capacity in the bucket for the
JWT `sub` claim or API key. Exceeding any one of these quotas returns `429 Too Many
Requests`; rejected requests do not consume capacity from the other buckets.

### Default policy

| Scope or tier | Sustained rate | Burst capacity |
|---|---:|---:|
| Global (all clients) | 20,000 requests/minute | 2,000 |
| Source IP | 300 requests/minute | 100 |
| Free user | 60 requests/minute | 30 |
| Premium user | 600 requests/minute | 200 |
| Enterprise user | 6,000 requests/minute | 1,000 |

Unknown authenticated users receive the free tier. Premium and enterprise
assignments are made by trusted server-side billing/authentication code through
`RateLimitMiddleware::set_user_tier`; a request cannot select its own tier.
Operators can replace every quota through `RateLimitConfig` at startup.

Repeated violations apply exponential backoff beginning at one second and
capped at 60 seconds. A successful request clears the client's violation
streak. Idle client state expires after 15 minutes, and tracked IP/user counts
are bounded to prevent a distributed attack from exhausting limiter memory.

### Deployment topology

The quotas above are enforced correctly **only when every replica shares the
same counter backend**. `RateLimitConfig::backend` controls this:

- `RateLimitBackend::Redis(url)` — token-bucket counters live in Redis, shared
  by every replica pointed at that instance. **Required** behind a load
  balancer running more than one replica; otherwise each replica enforces its
  own independent bucket, and a client whose requests are distributed across
  N replicas effectively receives up to N times the quota documented above.
- `RateLimitBackend::InProcess` (the default) — counters live in that
  process's memory only. Safe for a single-instance deployment and for tests,
  but **not safe for multi-instance deployment** for the reason above.

Violation backoff tracking, tier assignment (`set_user_tier`), and the
tracked-identity cardinality bound stay process-local under both backends —
they are memory-protection heuristics for that replica, not part of the
enforced quota, so they don't need to be shared for the quota itself to be
correct.

### Response headers

All HTTP responses include:

| Header | Meaning |
|---|---|
| `X-RateLimit-Limit` | Burst capacity of the currently most constrained bucket |
| `X-RateLimit-Remaining` | Whole tokens remaining after this request |
| `X-RateLimit-Reset` | Unix timestamp when that bucket is full again |
| `X-RateLimit-Scope` | Constraining scope: `global`, `ip`, or `user` |
| `X-RateLimit-Tier` | Effective user tier (`free` for unauthenticated traffic) |

A `429` response also includes `Retry-After`, in seconds, and a JSON body:

```json
{
  "error": "rate_limit_exceeded",
  "scope": "user",
  "retry_after_seconds": 2
}
```

Clients should wait for `Retry-After` and add jitter before retrying. Requests
sent during a backoff window continue to receive `429`.

### Proxy deployment

The TCP peer address is used by default, and `X-Forwarded-For` is ignored to
prevent clients from evading IP limits by spoofing headers. Set
`RateLimitConfig::trust_proxy_headers` only when the API is reachable solely
through a trusted reverse proxy that replaces `X-Forwarded-For`.

## Issue #354: Swap Insurance

A buyer may enable insurance when a swap is initiated. The premium is 2% of the
swap price and is collected from the buyer at `accept_swap`. If the seller later
reveals an invalid key, the swap is flagged claimable and the buyer can call
`claim_insurance` to recover the swap price from the insurance pool.

### Reservation model

Coverage is **reserved per policy**, not drawn from a shared pool balance at
claim time.

- Each token has one pool balance, `InsurancePool(token)`.
- When a policy is issued (that is, when `accept_swap` or `batch_accept_swaps`
  collects its premium), the contract carves a reservation equal to that swap's
  full coverage amount, which is the swap price. It is stored as
  `InsuranceReserved(swap_id)` and added to `InsuranceReservedTotal(token)`.
- `claim_insurance` pays that policy's own reservation. It never pays the pool
  remainder, and it never pays a reduced amount.
- The reservation is released when the policy pays out, and when the swap
  reaches a settled state (`Completed`, `Cancelled`, `RolledBack`) without an
  outstanding claim. A swap still flagged claimable keeps its reservation.

The invariant the contract exposes is:

```
InsurancePool(token) >= InsuranceReservedTotal(token)
```

While it holds, every outstanding policy on that token can be paid in full
regardless of the order claims arrive in. Two valid policies on the same token
can no longer race, and the second claimant can no longer be silently handed a
partial payout because the first drained the balance.

### Collateralization

Premiums alone do not collateralize the coverage they buy: a policy contributes
2% of the price and reserves 100% of it. A pool funded only by premiums is
therefore under-collateralized by construction, and every claim against it fails
with `InsufficientInsuranceReserve`. Use `fund_insurance_pool` to top the pool
up, and `get_insurance_pool_status` to see the shortfall before a claim hits it.

### `claim_insurance`

```rust
fn claim_insurance(env: Env, swap_id: u64)
```

Buyer-authorized. Transfers the policy's reserved coverage from the pool to the
buyer, releases the reservation, and clears the claimable flag so the policy
cannot be claimed twice.

Panics with:

| Error | Code | Meaning |
|---|---:|---|
| `Unauthorized` | 23 | Insurance was not enabled for this swap, or the swap is not flagged claimable |
| `InsuranceNotReserved` | 66 | The policy holds no coverage reservation: it was never accepted with insurance, or the reservation was already released |
| `InsufficientInsuranceReserve` | 67 | The claim is valid, but the pool holds less than this policy's reserved coverage. Nothing is transferred |

Codes 66 and 67 are deliberately distinct. A claimant can tell "my claim is not
valid" apart from "the pool is under-collateralized and owes me a payout it
cannot currently make".

### `get_insurance_pool_status`

```rust
fn get_insurance_pool_status(env: Env, token: Address) -> InsurancePoolStatus
```

Read-only. Returns the pool's solvency for one token:

| Field | Type | Meaning |
|---|---|---|
| `token` | `Address` | Token the pool is denominated in |
| `balance` | `i128` | Actual balance credited to the pool |
| `reserved` | `i128` | Sum of coverage reserved by all outstanding policies |
| `collateralized` | `bool` | True while `balance >= reserved` |
| `shortfall` | `i128` | `reserved - balance` when under-collateralized, else 0 |

Under-collateralization is observable here before it causes a failed payout.

### `get_insurance_reservation`

```rust
fn get_insurance_reservation(env: Env, swap_id: u64) -> i128
```

Read-only. Coverage currently reserved for one swap, or 0 if it holds none.

### `fund_insurance_pool`

```rust
fn fund_insurance_pool(env: Env, funder: Address, token: Address, amount: i128)
```

Funder-authorized. Transfers `amount` of `token` into the contract and credits
it to that token's insurance pool. Panics with `PriceTooSmall` (3) if `amount`
is not positive. Publishes `ins_fund` with an `InsurancePoolFundedEvent`.
The amount is also credited to the funder's own contribution, readable with
`get_funder_balance`.

### `get_funder_balance`

```rust
fn get_funder_balance(env: Env, funder: Address, token: Address) -> i128
```

Read-only. The total `funder` has contributed to the token's pool and not yet
withdrawn. Premiums are not counted, so a buyer or seller reads zero.

### `withdraw_funder_balance`

```rust
fn withdraw_funder_balance(env: Env, funder: Address, token: Address, amount: i128)
```

Funder-authorized. Withdraws part or all of the funder's own contribution to
their address. Two limits apply, and the first one that fails is reported:

| Error | Code | Meaning |
|---|---:|---|
| `InvalidWithdrawalAmount` | 93 | `amount` is not positive |
| `InsufficientFunderBalance` | 95 | `amount` exceeds the funder's recorded contribution |
| `InsufficientUnreservedBalance` | 94 | `amount` exceeds the pool's unreserved balance (`balance - reserved`), so the withdrawal would draw on coverage that backs an outstanding policy |

Publishes `ins_wd` with an `InsurancePoolWithdrawnEvent`.

### `withdraw_insurance_pool`

```rust
fn withdraw_insurance_pool(env: Env, admin: Address, token: Address, amount: i128)
```

Admin-only. Sends up to the pool's unreserved balance to the admin. Reserved
coverage can never leave the pool through this path, and an under-collateralized
pool has no withdrawable balance. Panics with `Unauthorized` (23),
`InvalidWithdrawalAmount` (93) or `InsufficientUnreservedBalance` (94). Publishes
`ins_wd`.

### Premium calculation

Unchanged. The premium remains 2% of the swap price, applied identically in
`initiate_swap` and `batch_initiate_with_insurance`. The reservation model
changes only how a claim is paid, not what a policy costs.

---

## Request Queuing, Backpressure & RPC Latency Expectations

To protect downstream Soroban RPC nodes and prevent unbounded memory growth during traffic bursts, the API server applies queue-based backpressure and concurrency limiting (`request_queue.rs`).

### Realistic Soroban RPC Latency Profile

Soroban smart contract RPC operations (read calls, simulation, ledger entry queries, and transaction submission) operate under realistic network latency in the **200ms to 2000ms (2s)** range:

| Operation Type | Typical Latency Range | Notes |
|---|---|---|
| Read queries / Cache hits | 50ms – 200ms | In-memory cache or fast RPC view call |
| Contract simulation / estimation | 200ms – 600ms | Soroban VM execution overhead |
| State verification / ledger fetch | 300ms – 800ms | RPC round-trip and ledger lookups |
| Transaction submission & commit | 1000ms – 2000ms+ | Stellar network consensus & ledger closing |

### Backpressure Limits & Queue Behavior

- **Concurrency Limit (`max_concurrent_requests`, default: 100):** Maximum number of RPC-bound requests processed concurrently by the semaphore.
- **Queue Capacity (`max_queue_size`, default: 1000):** Maximum total depth of queued plus active requests. When this threshold is exceeded, additional incoming requests are immediately rejected with **HTTP 503 Service Unavailable**.
- **Request Timeout (`request_timeout`, default: 30s):** Maximum time a request is permitted to wait in the queue for a concurrency slot. If the timeout expires before a slot becomes available, the server returns **HTTP 408 Request Timeout**.
- **Client Backoff & Retry Strategy:** Clients receiving `503 Service Unavailable` or `408 Request Timeout` should apply exponential backoff with randomized jitter before retrying.

## Admin controls and IP expiry getter (#1504–#1507)

### `pause` / `unpause` / `is_paused` (#1504)

Emergency pause for the IP registry. While paused, `commit_ip`, `batch_commit_ip`, `transfer_ip`, `revoke_ip`, `batch_escrow_commitments`, `release_batch_escrow` and `cancel_batch_escrow` panic with `ContractPaused`. Read-only functions and `verify_commitment` remain available.

#### Signature

```rust
pub fn pause(env: Env)
pub fn unpause(env: Env)
pub fn is_paused(env: Env) -> bool
```

#### Authorization

`pause` and `unpause` require authorization from the stored admin. `is_paused` is read-only.

#### Events

Emits `paused` with `(paused: bool, admin: Address)` each time the state changes. Calling `pause` on an already-paused registry (or `unpause` on an active one) changes nothing and emits no event.

#### Panics

| Error | Code | Condition |
|---|---|---|
| `NotInitialized` | 36 | No admin is configured |
| `ContractPaused` | 88 | A gated entry point is called while paused |

### `reinstate_ip` (#1505)

Restores a revoked IP to active status. The IP keeps its ID and commitment hash.

#### Signature

```rust
pub fn reinstate_ip(env: Env, ip_id: u64, reason: soroban_sdk::String)
```

#### Authorization

Requires authorization from the stored admin.

#### Events

Emits `reinst` with topics `(reinst, owner)` and data `(ip_id, reason, revoked_at)`. `revoked_at` is the ledger timestamp of the revocation being undone. For IPs revoked before that timestamp was recorded, it is read from the audit trail; it is `0` if neither source has it.

#### Panics

| Error | Code | Condition |
|---|---|---|
| `IpNotFound` | 1 | IP does not exist |
| `IpNotRevoked` | 89 | IP is active, including a second reinstatement of the same IP |
| `CommitmentHashConflict` | 90 | The commitment hash is held by a different owner, or by another active IP of the same owner |

### `get_ip_expiry` (#1506)

Returns the expiry configured by `set_ip_expiry` as `(expiry_timestamp, grace_period_seconds)`.

#### Signature

```rust
pub fn get_ip_expiry(env: Env, ip_id: u64) -> Option<(u64, u64)>
```

#### Returns

- `Some((expiry_timestamp, grace_period_seconds))` when an expiry is configured.
- `None` when no expiry is configured, including after `set_ip_expiry` is called with `expiry_timestamp = 0`.

#### Panics

| Error | Code | Condition |
|---|---|---|
| `IpNotFound` | 1 | IP does not exist |

### `set_pow_difficulty` (#1507)

Sets the network-wide proof-of-work difficulty (leading zero bits). Used by `get_pow_difficulty` and `verify_commitment_pow`.

#### Signature

```rust
pub fn set_pow_difficulty(env: Env, new_difficulty: u32)
```

#### Parameters

| Parameter | Type | Description |
|---|---|---|
| `new_difficulty` | `u32` | Must be between `MIN_POW_DIFFICULTY` (1) and `MAX_POW_DIFFICULTY` (32), inclusive |

#### Authorization

Requires authorization from the stored admin.

#### Behavior

Existing commitments keep the `IpPowDifficulty` they were created under. Only new reads of the network value see the change. Emits `pow_set` with `(old_difficulty, new_difficulty)`.

#### Panics

| Error | Code | Condition |
|---|---|---|
| `NotInitialized` | 36 | No admin is configured |
| `PowDifficultyOutOfBounds` | 91 | `new_difficulty` is outside `[1, 32]` |

---

## Atomic Swap: Supported-Token Errors

`remove_supported_token` (admin only) reports each refusal with a dedicated error code.

| Error | Code | Description |
|---|---|---|
| `TokenRemovalUnsupported` | 100 | Removal of a non-default supported token is not implemented yet. The token stays enabled. |
| `CannotRemoveDefaultToken` | 101 | The default token cannot be removed. The token stays enabled. |
