/// #1502: Paginated `take_commitment_snapshot` tests.
///
/// Checks that the streaming accumulator reproduces the one-shot Merkle root,
/// that the resume cursor is enforced, and that a 10,000-registration registry
/// can be snapshotted within the per-call resource budget.
#[cfg(test)]
mod snapshot_pagination_tests {
    use soroban_sdk::{
        testutils::{cost_estimate::NetworkInvocationResourceLimits, Address as _},
        Address, BytesN, Env, Vec,
    };

    use crate::{
        DataKey, IpRecord, IpRegistry, IpRegistryClient, MerkleSnapshotRecord,
        MAX_SNAPSHOT_PAGE_SIZE,
    };

    /// Distinct, non-zero 32-byte commitment hash for index `n`.
    fn hash(e: &Env, n: u64) -> BytesN<32> {
        let mut bytes = [0u8; 32];
        bytes[24..].copy_from_slice(&n.to_be_bytes());
        BytesN::from_array(e, &bytes)
    }

    fn setup(e: &Env) -> (Address, IpRegistryClient<'_>) {
        e.mock_all_auths();
        let id = e.register(IpRegistry, ());
        let client = IpRegistryClient::new(e, &id);
        // These tests exercise paging and the root, not the #1514 rate limit, so the
        // cooldown is disabled to allow several snapshots in one ledger.
        let admin = Address::generate(e);
        client.initialize(&admin);
        client.set_snapshot_cooldown(&0u32);
        (id, client)
    }

    /// Write `count` IP records directly into storage and return their hashes in ID order.
    ///
    /// Each `as_contract` frame is subject to the mainnet invocation limits, which cap
    /// writes at 50. Records are therefore written in chunks of 40.
    fn seed(e: &Env, contract: &Address, count: u64) -> Vec<BytesN<32>> {
        let owner = Address::generate(e);
        let mut hashes = Vec::new(e);
        let mut first = 1u64;
        while first <= count {
            let last = (first + 39).min(count);
            seed_range(e, contract, &owner, first, last, &mut hashes);
            first = last + 1;
        }
        e.as_contract(contract, || {
            e.storage()
                .persistent()
                .set(&DataKey::NextId, &(count + 1));
        });
        hashes
    }

    fn seed_range(
        e: &Env,
        contract: &Address,
        owner: &Address,
        first: u64,
        last: u64,
        hashes: &mut Vec<BytesN<32>>,
    ) {
        e.as_contract(contract, || {
            for id in first..=last {
                let commitment_hash = hash(e, id);
                let record = IpRecord {
                    ip_id: id,
                    owner: owner.clone(),
                    commitment_hash: commitment_hash.clone(),
                    timestamp: 0,
                    revoked: false,
                    co_owners: Vec::new(e),
                    parent_ip_id: None,
                    notary_signature: None,
                    expiry_timestamp: 0,
                    grace_period_seconds: 0,
                    unlock_time: 0,
                    privacy_level: 0,
                };
                e.storage()
                    .persistent()
                    .set(&DataKey::IpRecord(id), &record);
                hashes.push_back(commitment_hash);
            }
        });
    }

    /// Drive pages until the snapshot finalizes. Returns the final page.
    fn run_to_completion(client: &IpRegistryClient<'_>, limit: u32) -> crate::SnapshotPage {
        let mut cursor = 1u64;
        loop {
            let page = client.take_commitment_snapshot(&cursor, &limit);
            if page.finalized {
                return page;
            }
            cursor = page.next_start_ip_id;
        }
    }

    fn stored_snapshot(e: &Env, contract: &Address, snapshot_id: u64) -> MerkleSnapshotRecord {
        e.as_contract(contract, || {
            e.storage()
                .persistent()
                .get::<_, MerkleSnapshotRecord>(&DataKey::MerkleSnapshot(snapshot_id))
                .expect("snapshot record is written on finalize")
        })
    }

    /// Reference root from the one-shot construction, over the same hashes.
    ///
    /// Runs outside a contract frame. Building a 10k-leaf tree inside one would exceed
    /// the mainnet per-invocation memory limit, and the function reads no storage.
    fn reference_root(e: &Env, hashes: &Vec<BytesN<32>>) -> BytesN<32> {
        if hashes.is_empty() {
            return BytesN::from_array(e, &[0u8; 32]);
        }
        IpRegistry::compute_merkle_root(e, hashes)
    }

    #[test]
    fn paged_root_matches_one_shot_root_for_many_sizes() {
        // Covers odd and even leaf counts at every tree level, including powers of two.
        let sizes = [0u64, 1, 2, 3, 4, 5, 6, 7, 8, 9, 15, 16, 17, 31, 32, 33, 100];
        let limits = [1u32, 2, 3, 7, MAX_SNAPSHOT_PAGE_SIZE];

        for &n in &sizes {
            for &limit in &limits {
                let e = Env::default();
                let (contract, client) = setup(&e);
                let hashes = seed(&e, &contract, n);

                let page = run_to_completion(&client, limit);
                let snap = stored_snapshot(&e, &contract, page.snapshot_id);

                assert_eq!(snap.commitment_count as u64, n, "n={n} limit={limit}");
                assert_eq!(snap.max_ip_id, n, "n={n} limit={limit}");
                assert_eq!(
                    snap.merkle_root,
                    reference_root(&e, &hashes),
                    "root mismatch for n={n} limit={limit}"
                );
            }
        }
    }

    #[test]
    fn snapshots_10k_registrations_across_pages_within_budget() {
        let e = Env::default();
        let (contract, client) = setup(&e);
        // Seeding 10k records and building the reference root are test setup. Their
        // memory is not part of any snapshot call, so limits are lifted for that phase
        // and restored to mainnet before the measured page calls.
        e.cost_estimate().disable_resource_limits();
        e.cost_estimate().budget().reset_unlimited();
        let hashes = seed(&e, &contract, 10_000);
        e.cost_estimate()
            .enforce_resource_limits(NetworkInvocationResourceLimits::mainnet());

        let mut cursor = 1u64;
        let mut pages = 0u32;
        let mut max_cpu = 0u64;
        let final_page = loop {
            // Measure each call on its own budget.
            e.cost_estimate().budget().reset_default();
            let page = client.take_commitment_snapshot(&cursor, &MAX_SNAPSHOT_PAGE_SIZE);
            let cpu = e.cost_estimate().budget().cpu_instruction_cost();
            max_cpu = max_cpu.max(cpu);
            pages += 1;

            if page.finalized {
                break page;
            }
            cursor = page.next_start_ip_id;
        };

        assert_eq!(pages, 10_000u32.div_ceil(MAX_SNAPSHOT_PAGE_SIZE));
        assert!(
            max_cpu < 100_000_000,
            "worst page used {max_cpu} CPU instructions, over the 100M per-transaction limit"
        );

        e.cost_estimate().disable_resource_limits();
        e.cost_estimate().budget().reset_unlimited();
        let snap = stored_snapshot(&e, &contract, final_page.snapshot_id);
        assert_eq!(snap.commitment_count, 10_000);
        assert_eq!(snap.merkle_root, reference_root(&e, &hashes));
    }

    #[test]
    fn registrations_during_snapshot_are_excluded() {
        let e = Env::default();
        let (contract, client) = setup(&e);
        let hashes = seed(&e, &contract, 10);

        let first = client.take_commitment_snapshot(&1, &4);
        assert!(!first.finalized);
        assert_eq!(first.next_start_ip_id, 5);

        // A registration arrives mid-snapshot. It gets ID 11, above the frozen max.
        e.as_contract(&contract, || {
            let late = IpRecord {
                ip_id: 11,
                owner: Address::generate(&e),
                commitment_hash: hash(&e, 11),
                timestamp: 0,
                revoked: false,
                co_owners: Vec::new(&e),
                parent_ip_id: None,
                notary_signature: None,
                expiry_timestamp: 0,
                grace_period_seconds: 0,
                unlock_time: 0,
                privacy_level: 0,
            };
            e.storage().persistent().set(&DataKey::IpRecord(11), &late);
            e.storage().persistent().set(&DataKey::NextId, &12u64);
        });

        let mut cursor = first.next_start_ip_id;
        let done = loop {
            let page = client.take_commitment_snapshot(&cursor, &4);
            if page.finalized {
                break page;
            }
            cursor = page.next_start_ip_id;
        };

        let snap = stored_snapshot(&e, &contract, done.snapshot_id);
        assert_eq!(snap.max_ip_id, 10);
        assert_eq!(snap.commitment_count, 10);
        assert_eq!(snap.merkle_root, reference_root(&e, &hashes));
    }

    #[test]
    fn next_snapshot_starts_at_one_after_finalize() {
        let e = Env::default();
        let (contract, client) = setup(&e);
        seed(&e, &contract, 3);

        let first = run_to_completion(&client, 2);
        assert_eq!(first.snapshot_id, 1);

        let second = run_to_completion(&client, 2);
        assert_eq!(second.snapshot_id, 2);
    }

    #[test]
    fn empty_registry_finalizes_on_first_page_with_zero_root() {
        let e = Env::default();
        let (contract, client) = setup(&e);

        let page = client.take_commitment_snapshot(&1, &10);
        assert!(page.finalized);
        let snap = stored_snapshot(&e, &contract, page.snapshot_id);
        assert_eq!(snap.commitment_count, 0);
        assert_eq!(snap.merkle_root, BytesN::from_array(&e, &[0u8; 32]));
    }

    #[test]
    fn cursor_mismatch_is_rejected() {
        let e = Env::default();
        let (contract, client) = setup(&e);
        seed(&e, &contract, 10);

        // No snapshot in progress: only a start of 1 is accepted.
        assert!(client.try_take_commitment_snapshot(&5, &4).is_err());

        let page = client.take_commitment_snapshot(&1, &4);
        assert!(!page.finalized);

        // Replaying an old cursor or skipping ahead is rejected.
        assert!(client.try_take_commitment_snapshot(&1, &4).is_err());
        assert!(client.try_take_commitment_snapshot(&9, &4).is_err());

        // The correct cursor still works.
        assert!(client
            .try_take_commitment_snapshot(&page.next_start_ip_id, &4)
            .is_ok());
    }

    #[test]
    fn invalid_page_limit_is_rejected() {
        let e = Env::default();
        let (contract, client) = setup(&e);
        seed(&e, &contract, 10);

        assert!(client.try_take_commitment_snapshot(&1, &0).is_err());
        assert!(client
            .try_take_commitment_snapshot(&1, &(MAX_SNAPSHOT_PAGE_SIZE + 1))
            .is_err());
    }
}
