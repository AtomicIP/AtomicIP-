//! #1511: per-depositor index of active batch escrows.

#[cfg(test)]
mod escrow_depositor_index_tests {
    use crate::{EscrowStatus, IpRegistry, IpRegistryClient};
    use soroban_sdk::{testutils::{Address as _, Ledger}, Address, BytesN, Env, Vec};

    /// Commit one IP per seed for `owner` and return the IP IDs in order.
    fn commit_ips(env: &Env, client: &IpRegistryClient<'_>, owner: &Address, seeds: &[u8]) -> Vec<u64> {
        let mut ids = Vec::new(env);
        for seed in seeds {
            let ip_id = client.commit_ip(owner, &BytesN::from_array(env, &[*seed; 32]), &0u32);
            ids.push_back(ip_id);
        }
        ids
    }

    /// Escrow a single IP from `depositor`. Each call uses a different IP, so the
    /// derived escrow IDs stay distinct even within one ledger timestamp.
    fn escrow_one(
        env: &Env,
        client: &IpRegistryClient<'_>,
        depositor: &Address,
        ip_id: u64,
        beneficiary: &Address,
        timeout: u64,
    ) -> BytesN<32> {
        client.batch_escrow_commitments(depositor, &Vec::from_array(env, [ip_id]), beneficiary, &timeout)
    }

    fn ids_of(env: &Env, records: &Vec<crate::EscrowRecord>) -> Vec<BytesN<32>> {
        let mut out = Vec::new(env);
        for record in records.iter() {
            out.push_back(record.escrow_id);
        }
        out
    }

    struct Fixture<'a> {
        env: Env,
        client: IpRegistryClient<'a>,
        depositor: Address,
        other: Address,
        beneficiary: Address,
        timeout: u64,
        /// Escrows created by `depositor`, in creation order.
        e1: BytesN<32>,
        e2: BytesN<32>,
        e3: BytesN<32>,
        /// One escrow created by `other`.
        e_other: BytesN<32>,
    }

    fn setup<'a>() -> Fixture<'a> {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(IpRegistry, ());
        let client = IpRegistryClient::new(&env, &contract_id);
        let depositor = Address::generate(&env);
        let other = Address::generate(&env);
        let beneficiary = Address::generate(&env);

        let mine = commit_ips(&env, &client, &depositor, &[1, 2, 3]);
        let theirs = commit_ips(&env, &client, &other, &[4]);
        let timeout = env.ledger().timestamp() + 100;

        let e1 = escrow_one(&env, &client, &depositor, mine.get(0).unwrap(), &beneficiary, timeout);
        let e2 = escrow_one(&env, &client, &depositor, mine.get(1).unwrap(), &beneficiary, timeout);
        let e3 = escrow_one(&env, &client, &depositor, mine.get(2).unwrap(), &beneficiary, timeout);
        let e_other = escrow_one(&env, &client, &other, theirs.get(0).unwrap(), &beneficiary, timeout);

        Fixture { env, client, depositor, other, beneficiary, timeout, e1, e2, e3, e_other }
    }

    #[test]
    fn create_indexes_escrows_in_creation_order() {
        let f = setup();
        let listed = f.client.list_escrows_by_depositor(&f.depositor, &0, &10);
        assert_eq!(ids_of(&f.env, &listed), Vec::from_array(&f.env, [f.e1.clone(), f.e2.clone(), f.e3.clone()]));
        assert!(listed.iter().all(|r| r.status == EscrowStatus::Active));
    }

    #[test]
    fn index_is_scoped_to_each_depositor() {
        let f = setup();
        let listed = f.client.list_escrows_by_depositor(&f.other, &0, &10);
        assert_eq!(ids_of(&f.env, &listed), Vec::from_array(&f.env, [f.e_other.clone()]));

        let nobody = Address::generate(&f.env);
        assert_eq!(f.client.list_escrows_by_depositor(&nobody, &0, &10).len(), 0);
    }

    #[test]
    fn release_removes_escrow_from_index() {
        let f = setup();
        f.client.release_batch_escrow(&f.e2);

        let listed = f.client.list_escrows_by_depositor(&f.depositor, &0, &10);
        assert_eq!(ids_of(&f.env, &listed), Vec::from_array(&f.env, [f.e1.clone(), f.e3.clone()]));

        // The record itself is kept; only the index entry is removed.
        assert_eq!(f.client.get_batch_escrow(&f.e2).unwrap().status, EscrowStatus::Released);
        // Releasing does not touch the other depositor's index.
        assert_eq!(f.client.list_escrows_by_depositor(&f.other, &0, &10).len(), 1);
    }

    #[test]
    fn cancel_removes_escrow_from_index() {
        let f = setup();
        f.env.ledger().with_mut(|l| l.timestamp = f.timeout + 1);
        f.client.cancel_batch_escrow(&f.e1);

        let listed = f.client.list_escrows_by_depositor(&f.depositor, &0, &10);
        assert_eq!(ids_of(&f.env, &listed), Vec::from_array(&f.env, [f.e2.clone(), f.e3.clone()]));
        assert_eq!(f.client.get_batch_escrow(&f.e1).unwrap().status, EscrowStatus::Cancelled);
    }

    #[test]
    fn index_empties_after_all_transitions() {
        let f = setup();
        f.client.release_batch_escrow(&f.e1);
        f.env.ledger().with_mut(|l| l.timestamp = f.timeout + 1);
        f.client.cancel_batch_escrow(&f.e2);
        f.client.release_batch_escrow(&f.e3);

        assert_eq!(f.client.list_escrows_by_depositor(&f.depositor, &0, &10).len(), 0);
        assert_eq!(f.client.list_escrows_by_depositor(&f.other, &0, &10).len(), 1);
        assert_eq!(f.beneficiary, f.client.get_batch_escrow(&f.e1).unwrap().release_to);
    }

    #[test]
    fn new_escrow_after_full_drain_is_indexed_again() {
        let f = setup();
        f.client.release_batch_escrow(&f.e1);
        f.client.release_batch_escrow(&f.e2);
        f.client.release_batch_escrow(&f.e3);

        let ip = f.client.commit_ip(&f.depositor, &BytesN::from_array(&f.env, &[9u8; 32]), &0u32);
        let e4 = escrow_one(&f.env, &f.client, &f.depositor, ip, &f.beneficiary, f.timeout);

        let listed = f.client.list_escrows_by_depositor(&f.depositor, &0, &10);
        assert_eq!(ids_of(&f.env, &listed), Vec::from_array(&f.env, [e4]));
    }

    #[test]
    fn listing_pages_over_active_escrows() {
        let f = setup();
        f.client.release_batch_escrow(&f.e1);

        // Active escrows are now [e2, e3].
        let first = f.client.list_escrows_by_depositor(&f.depositor, &0, &1);
        assert_eq!(ids_of(&f.env, &first), Vec::from_array(&f.env, [f.e2.clone()]));

        let second = f.client.list_escrows_by_depositor(&f.depositor, &1, &1);
        assert_eq!(ids_of(&f.env, &second), Vec::from_array(&f.env, [f.e3.clone()]));

        assert_eq!(f.client.list_escrows_by_depositor(&f.depositor, &2, &1).len(), 0);
    }
}
