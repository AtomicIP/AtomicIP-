//! Common validation helper functions for the IP Registry contract.
//!
//! This module provides reusable validation functions to reduce code duplication
//! and ensure consistent error handling across the contract.

use crate::{ContractError, DataKey, IpRecord, LicenseEntry, OwnershipShare};
use soroban_sdk::{symbol_short, Address, BytesN, Env, Error, Vec};

/// #1512: Records `ip_id` in the reverse license index of `licensee`.
/// Idempotent: an IP already listed for the licensee is not duplicated.
pub fn add_licensee_index(env: &Env, licensee: &Address, ip_id: u64) {
    let key = DataKey::LicenseeIps(licensee.clone());
    let storage = env.storage().persistent();
    let mut ids: Vec<u64> = storage.get(&key).unwrap_or(Vec::new(env));
    if ids.iter().any(|id| id == ip_id) {
        return;
    }
    ids.push_back(ip_id);
    storage.set(&key, &ids);
    storage.extend_ttl(&key, crate::LEDGER_BUMP, crate::LEDGER_BUMP);
}

/// #1512: Removes `ip_id` from the reverse license index of `licensee`, and
/// drops the index entry entirely once the licensee holds no licenses.
pub fn remove_licensee_index(env: &Env, licensee: &Address, ip_id: u64) {
    let key = DataKey::LicenseeIps(licensee.clone());
    let storage = env.storage().persistent();
    let Some(mut ids) = storage.get::<_, Vec<u64>>(&key) else {
        return;
    };
    if let Some(pos) = ids.iter().position(|id| id == ip_id) {
        ids.remove(pos as u32);
    }
    if ids.is_empty() {
        storage.remove(&key);
    } else {
        storage.set(&key, &ids);
        storage.extend_ttl(&key, crate::LEDGER_BUMP, crate::LEDGER_BUMP);
    }
}

/// Clears per-IP state that grants authority to the outgoing owner (#1146).
///
/// Called by `transfer_ip`. Authority state is removed so the new owner starts
/// with a clean slate and the previous owner's grantees, licensees, delegates,
/// co-owners and threshold signers lose access.
///
/// | Storage key                         | Policy   |
/// |-------------------------------------|----------|
/// | `IpAccessGrants(ip_id)`             | clear    |
/// | `IpLicenses(ip_id)`                 | clear    |
/// | `AccessDelegationList` + `AccessDelegation(ip_id, _)` | clear |
/// | `OwnershipShares(ip_id)`            | clear (co-owners reset in the record) |
/// | `ThresholdConfig(ip_id)`            | clear    |
/// | `ThresholdSignatures(ip_id)`        | clear    |
///
/// Every other per-IP key is history or attestation, not authority, and is
/// retained: `IpVersions`, `IpVersionChain`, `IpLineage`, `IpAuditTrail`,
/// `RenewalCount`, `NotarySignature`, `MultiNotaryRecord`, `PartialDisclosure`,
/// `IpDisputes`, `IpStake`, `CommitmentAlgorithm`, `IpPowDifficulty`,
/// `CommitmentPrivacy`, `EncryptedCommitment`, `CompressedCommitment`,
/// `CompressionSelection`, `EncryptionKeyRotation`, `BatchMetadata`,
/// `CommitmentLinks`, `LinkedCommitments`, `MerkleRootRecord`, `TimeLockRecord`,
/// `AmendmentHistory`, `Archived`, `ExpiryNotified`, `IpMetadata`,
/// `SuggestedPrice` and `IpInsurancePolicy`.
pub fn clear_owner_scoped_state(env: &Env, ip_id: u64) {
    let storage = env.storage().persistent();
    storage.remove(&DataKey::IpAccessGrants(ip_id));

    // #1512: keep the licensee reverse index in step with the cleared licenses.
    let licenses_key = DataKey::IpLicenses(ip_id);
    if let Some(licenses) = storage.get::<_, Vec<LicenseEntry>>(&licenses_key) {
        for entry in licenses.iter() {
            remove_licensee_index(env, &entry.licensee, ip_id);
        }
    }
    storage.remove(&licenses_key);
    storage.remove(&DataKey::OwnershipShares(ip_id));
    storage.remove(&DataKey::ThresholdConfig(ip_id));
    storage.remove(&DataKey::ThresholdSignatures(ip_id));

    let list_key = DataKey::AccessDelegationList(ip_id);
    if let Some(delegates) = storage.get::<_, Vec<Address>>(&list_key) {
        for delegate in delegates.iter() {
            storage.remove(&DataKey::AccessDelegation(ip_id, delegate));
        }
    }
    storage.remove(&list_key);
}

/// Retrieves an IP record by ID, panicking if not found.
///
/// # Arguments
///
/// * `env` - The Soroban environment
/// * `ip_id` - The unique identifier of the IP
///
/// # Returns
///
/// The `IpRecord` if found.
///
/// # Panics
///
/// Panics with `IpNotFound` error if the IP record does not exist.
pub fn require_ip_exists(env: &Env, ip_id: u64) -> IpRecord {
    env.storage()
        .persistent()
        .get(&DataKey::IpRecord(ip_id))
        .unwrap_or_else(|| {
            env.panic_with_error(Error::from_contract_error(ContractError::IpNotFound as u32))
        })
}

/// Validates that the commitment hash is not all zeros.
///
/// # Arguments
///
/// * `env` - The Soroban environment
/// * `commitment_hash` - The commitment hash to validate
///
/// # Panics
///
/// Panics with `ZeroCommitmentHash` error if the hash is all zeros.
pub fn require_non_zero_commitment(env: &Env, commitment_hash: &BytesN<32>) {
    if commitment_hash == &BytesN::from_array(env, &[0u8; 32]) {
        env.panic_with_error(Error::from_contract_error(
            ContractError::ZeroCommitmentHash as u32,
        ));
    }
}

/// Validates that the commitment hash is not already registered.
/// If already registered, emits a "collision" event with the existing owner's address,
/// then panics with CommitmentAlreadyRegistered.
///
/// # Arguments
///
/// * `env` - The Soroban environment
/// * `commitment_hash` - The commitment hash to check
///
/// # Panics
///
/// Panics with `CommitmentAlreadyRegistered` error if the hash is already registered.
pub fn require_unique_commitment(env: &Env, commitment_hash: &BytesN<32>) {
    if let Some(existing_owner) = env
        .storage()
        .persistent()
        .get::<DataKey, Address>(&DataKey::CommitmentOwner(commitment_hash.clone()))
    {
        // Emit event so callers can identify the existing owner
        #[allow(deprecated)]
        env.events().publish(
            (symbol_short!("collision"), commitment_hash.clone()),
            existing_owner,
        );
        env.panic_with_error(Error::from_contract_error(
            ContractError::CommitmentAlreadyRegistered as u32,
        ));
    }
}

/// Validates that the IP has not been revoked.
///
/// # Arguments
///
/// * `env` - The Soroban environment
/// * `record` - The IP record to check
///
/// # Panics
///
/// Panics with `IpAlreadyRevoked` error if the IP has been revoked.
pub fn require_not_revoked(env: &Env, record: &IpRecord) {
    if record.revoked {
        env.panic_with_error(Error::from_contract_error(
            ContractError::IpAlreadyRevoked as u32,
        ));
    }
}

/// Issue #1373: Validates that `owner` currently owns at least one IP that has
/// not been revoked. Used to stop delegation trees from being rooted at an
/// address that owns nothing.
///
/// # Panics
///
/// Panics with `RootOwnerHasNoIp` if no such IP exists.
pub fn require_owns_active_ip(env: &Env, owner: &Address) {
    let ids: Vec<u64> = env
        .storage()
        .persistent()
        .get(&DataKey::OwnerIps(owner.clone()))
        .unwrap_or(Vec::new(env));
    for id in ids.iter() {
        if let Some(record) = env
            .storage()
            .persistent()
            .get::<DataKey, IpRecord>(&DataKey::IpRecord(id))
        {
            if &record.owner == owner && !record.revoked {
                return;
            }
        }
    }
    env.panic_with_error(Error::from_contract_error(
        ContractError::RootOwnerHasNoIp as u32,
    ));
}

/// Validates that the caller is the owner of the IP.
///
/// # Arguments
///
/// * `env` - The Soroban environment
/// * `caller` - The address of the caller
/// * `record` - The IP record
///
/// # Panics
///
/// Panics with an auth error if caller is not the owner.
#[allow(dead_code)]
pub fn require_owner(env: &Env, caller: &Address, record: &IpRecord) {
    if caller != &record.owner {
        env.panic_with_error(Error::from_contract_error(
            ContractError::Unauthorized as u32,
        ));
    }
}

/// Validates that the caller is the admin.
///
/// # Arguments
///
/// * `env` - The Soroban environment
/// * `caller` - The address of the caller
///
/// # Panics
///
/// Panics with `UnauthorizedUpgrade` error if caller is not the admin or admin is not initialized.
#[allow(dead_code)]
pub fn require_admin(env: &Env, caller: &Address) {
    let admin: Address = env
        .storage()
        .persistent()
        .get(&DataKey::Admin)
        .unwrap_or_else(|| {
            env.panic_with_error(Error::from_contract_error(
                ContractError::UnauthorizedUpgrade as u32,
            ))
        });
    if caller != &admin {
        env.panic_with_error(Error::from_contract_error(
            ContractError::UnauthorizedUpgrade as u32,
        ));
    }
}

/// Validates that the commitment hash meets the proof-of-work difficulty requirement.
/// The hash must have at least `difficulty` leading zero bits.
///
/// # Panics
///
/// Panics with `InsufficientPoW` if the hash does not meet the difficulty.
pub fn require_pow(env: &Env, commitment_hash: &BytesN<32>, difficulty: u32) {
    if difficulty == 0 {
        return;
    }
    let bytes = commitment_hash.to_array();
    let mut remaining = difficulty;
    for byte in bytes.iter() {
        if remaining == 0 {
            break;
        }
        let bits = if remaining >= 8 { 8 } else { remaining };
        let mask: u8 = !((1u8 << (8 - bits)).wrapping_sub(1));
        if byte & mask != 0 {
            env.panic_with_error(Error::from_contract_error(
                ContractError::InsufficientPoW as u32,
            ));
        }
        remaining = remaining.saturating_sub(8);
    }
}

/// Strength score (0–100) of an IP commitment. This is the single formula
/// behind `IpRegistry::get_ip_strength`.
///
/// ```text
/// entropy_score = unique_bytes(commitment_hash) * 50 / 32      // 0–50
/// pow_score     = min(pow_difficulty, 32) * 50 / 32            // 0–50
/// strength      = min(100, entropy_score + pow_score)
/// ```
///
/// `unique_bytes` is the number of distinct byte values among the 32 bytes of
/// the commitment hash, used as a proxy for byte-level entropy.
/// `pow_difficulty` is the number of leading zero bits proven at commit time.
/// Both divisions are integer (truncating) divisions.
pub fn commitment_strength(commitment_hash: &[u8; 32], pow_difficulty: u32) -> u32 {
    let mut seen = [false; 256];
    for b in commitment_hash.iter() {
        seen[*b as usize] = true;
    }
    let unique_bytes = seen.iter().filter(|&&v| v).count() as u32;

    let entropy_score = (unique_bytes * 50) / 32;
    let pow_score = (pow_difficulty.min(32) * 50) / 32;

    (entropy_score + pow_score).min(100)
}

/// Validates that a set of `OwnershipShare` percentages sums to exactly 100.
///
/// # Arguments
///
/// * `env` - The Soroban environment
/// * `shares` - The full cap table (owner + co-owners) for an IP
///
/// # Panics
///
/// Panics with `InvalidShareTotal` if the percentages do not sum to exactly 100.
pub fn require_valid_share_total(env: &Env, shares: &Vec<OwnershipShare>) {
    let total: u32 = shares.iter().map(|s| s.percentage).sum();
    if total != 100 {
        env.panic_with_error(Error::from_contract_error(
            ContractError::InvalidShareTotal as u32,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::{testutils::Address as _, Env};

    #[test]
    fn test_require_non_zero_commitment_succeeds_for_non_zero() {
        let env = Env::default();
        let hash = BytesN::from_array(&env, &[1u8; 32]);
        // Should not panic
        require_non_zero_commitment(&env, &hash);
    }

    #[test]
    #[should_panic(expected = "ZeroCommitmentHash")]
    fn test_require_non_zero_commitment_panics_for_zero() {
        let env = Env::default();
        let hash = BytesN::from_array(&env, &[0u8; 32]);
        require_non_zero_commitment(&env, &hash);
    }

    #[test]
    fn test_require_unique_commitment_succeeds_for_new() {
        let env = Env::default();
        let hash = BytesN::from_array(&env, &[1u8; 32]);
        // Should not panic
        require_unique_commitment(&env, &hash);
    }

    #[test]
    #[should_panic(expected = "CommitmentAlreadyRegistered")]
    fn test_require_unique_commitment_panics_for_duplicate() {
        let env = Env::default();
        let hash = BytesN::from_array(&env, &[1u8; 32]);
        let owner = Address::generate(&env);
        env.storage()
            .persistent()
            .set(&DataKey::CommitmentOwner(hash.clone()), &owner);
        require_unique_commitment(&env, &hash);
    }

    #[test]
    fn test_require_not_revoked_succeeds_when_not_revoked() {
        let env = Env::default();
        let record = IpRecord {
            ip_id: 1,
            owner: Address::generate(&env),
            commitment_hash: BytesN::from_array(&env, &[1u8; 32]),
            timestamp: 0,
            revoked: false,
            co_owners: soroban_sdk::Vec::new(&env),
            parent_ip_id: None,
            notary_signature: None,
            expiry_timestamp: 0,
            grace_period_seconds: 0,
            unlock_time: 0,
            privacy_level: 0,
        };
        // Should not panic
        require_not_revoked(&env, &record);
    }

    #[test]
    #[should_panic(expected = "IpAlreadyRevoked")]
    fn test_require_not_revoked_panics_when_revoked() {
        let env = Env::default();
        let record = IpRecord {
            ip_id: 1,
            owner: Address::generate(&env),
            commitment_hash: BytesN::from_array(&env, &[1u8; 32]),
            timestamp: 0,
            revoked: true,
            co_owners: soroban_sdk::Vec::new(&env),
            parent_ip_id: None,
            notary_signature: None,
            expiry_timestamp: 0,
            grace_period_seconds: 0,
            unlock_time: 0,
            privacy_level: 0,
        };
        require_not_revoked(&env, &record);
    }

    #[test]
    fn test_require_owner_succeeds_when_matching() {
        let env = Env::default();
        let owner = Address::generate(&env);
        let record = IpRecord {
            ip_id: 1,
            owner: owner.clone(),
            commitment_hash: BytesN::from_array(&env, &[1u8; 32]),
            timestamp: 0,
            revoked: false,
            co_owners: soroban_sdk::Vec::new(&env),
            parent_ip_id: None,
            notary_signature: None,
            expiry_timestamp: 0,
            grace_period_seconds: 0,
            unlock_time: 0,
            privacy_level: 0,
        };
        // Should not panic
        require_owner(&env, &owner, &record);
    }

    #[test]
    #[should_panic(expected = "Unauthorized")]
    fn test_require_owner_panics_when_not_matching() {
        let env = Env::default();
        let owner = Address::generate(&env);
        let not_owner = Address::generate(&env);
        let record = IpRecord {
            ip_id: 1,
            owner: owner.clone(),
            commitment_hash: BytesN::from_array(&env, &[1u8; 32]),
            timestamp: 0,
            revoked: false,
            co_owners: soroban_sdk::Vec::new(&env),
            parent_ip_id: None,
            notary_signature: None,
            expiry_timestamp: 0,
            grace_period_seconds: 0,
            unlock_time: 0,
            privacy_level: 0,
        };
        require_owner(&env, &not_owner, &record);
    }

    fn shares_summing_to(env: &Env, total: u32) -> soroban_sdk::Vec<OwnershipShare> {
        let mut shares = soroban_sdk::Vec::new(env);
        shares.push_back(OwnershipShare {
            address: Address::generate(env),
            percentage: total,
        });
        shares
    }

    #[test]
    #[should_panic]
    fn test_require_valid_share_total_panics_for_99() {
        let env = Env::default();
        let shares = shares_summing_to(&env, 99);
        require_valid_share_total(&env, &shares);
    }

    #[test]
    fn test_require_valid_share_total_succeeds_for_100() {
        let env = Env::default();
        let shares = shares_summing_to(&env, 100);
        // Should not panic
        require_valid_share_total(&env, &shares);
    }

    #[test]
    #[should_panic]
    fn test_require_valid_share_total_panics_for_101() {
        let env = Env::default();
        let shares = shares_summing_to(&env, 101);
        require_valid_share_total(&env, &shares);
    }
    // ── #1378: pin the get_ip_strength formula ────────────────────────────────

    #[test]
    fn test_commitment_strength_single_byte_no_pow() {
        // 1 unique byte -> 50/32 = 1; pow 0 -> 0
        assert_eq!(commitment_strength(&[7u8; 32], 0), 1);
    }

    #[test]
    fn test_commitment_strength_all_unique_bytes_max_pow() {
        let mut hash = [0u8; 32];
        for (i, b) in hash.iter_mut().enumerate() {
            *b = i as u8;
        }
        // 32 unique -> 50; pow 32 -> 50
        assert_eq!(commitment_strength(&hash, 32), 100);
    }

    #[test]
    fn test_commitment_strength_partial_values() {
        let mut hash = [0u8; 32];
        for (i, b) in hash.iter_mut().enumerate() {
            *b = (i % 16) as u8;
        }
        // 16 unique -> 800/32 = 25; pow 8 -> 400/32 = 12
        assert_eq!(commitment_strength(&hash, 8), 37);
        // pow 4 -> 200/32 = 6
        assert_eq!(commitment_strength(&hash, 4), 31);
    }

    #[test]
    fn test_commitment_strength_pow_capped_at_32_bits() {
        assert_eq!(commitment_strength(&[7u8; 32], 32), 51);
        assert_eq!(commitment_strength(&[7u8; 32], 200), 51);
        assert_eq!(commitment_strength(&[7u8; 32], u32::MAX), 51);
    }
}
