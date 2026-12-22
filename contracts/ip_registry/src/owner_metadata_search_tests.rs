//! #1510: owner-scoped search over commitment metadata tags.

#[cfg(test)]
mod owner_metadata_search_tests {
    use crate::{IpRegistry, IpRegistryClient};
    use soroban_sdk::{testutils::Address as _, Address, Bytes, BytesN, Env, Vec};

    fn hash(env: &Env, seed: u8) -> BytesN<32> {
        BytesN::from_array(env, &[seed; 32])
    }

    /// Commit one IP for `owner` and attach metadata indexed under `tag`.
    fn commit_tagged(env: &Env, client: &IpRegistryClient<'_>, owner: &Address, seed: u8, tag: &BytesN<32>) -> u64 {
        let ip_id = client.commit_ip(owner, &hash(env, seed), &0u32);
        let data = Bytes::from_slice(env, &[seed; 16]);
        let nonce = BytesN::from_array(env, &[seed; 12]);
        client.store_commitment_metadata(&ip_id, &data, &nonce, &Vec::from_array(env, [tag.clone()]));
        ip_id
    }

    fn setup(env: &Env) -> IpRegistryClient<'_> {
        env.mock_all_auths();
        let contract_id = env.register(IpRegistry, ());
        IpRegistryClient::new(env, &contract_id)
    }

    #[test]
    fn owner_search_returns_only_own_ips() {
        let env = Env::default();
        let client = setup(&env);
        let tag = hash(&env, 0xA0);
        let alice = Address::generate(&env);
        let bob = Address::generate(&env);

        let alice_ip = commit_tagged(&env, &client, &alice, 1, &tag);
        let bob_ip = commit_tagged(&env, &client, &bob, 2, &tag);

        let alice_hits = client.search_my_commitment_metadata(&alice, &tag, &0, &10);
        assert_eq!(alice_hits.total_count, 1);
        assert_eq!(alice_hits.ip_ids, Vec::from_array(&env, [alice_ip]));

        let bob_hits = client.search_my_commitment_metadata(&bob, &tag, &0, &10);
        assert_eq!(bob_hits.total_count, 1);
        assert_eq!(bob_hits.ip_ids, Vec::from_array(&env, [bob_ip]));
    }

    #[test]
    fn owner_cannot_see_other_owners_metadata_matches() {
        let env = Env::default();
        let client = setup(&env);
        let tag = hash(&env, 0xB0);
        let alice = Address::generate(&env);
        let bob = Address::generate(&env);

        // Only Bob has a commitment under this tag.
        commit_tagged(&env, &client, &bob, 3, &tag);

        let alice_hits = client.search_my_commitment_metadata(&alice, &tag, &0, &10);
        assert_eq!(alice_hits.total_count, 0);
        assert_eq!(alice_hits.ip_ids.len(), 0);
        assert!(alice_hits.next_cursor.is_none());
    }

    #[test]
    fn owner_search_paginates_over_own_matches_only() {
        let env = Env::default();
        let client = setup(&env);
        let tag = hash(&env, 0xC0);
        let alice = Address::generate(&env);
        let bob = Address::generate(&env);

        // Interleave so Bob's matches sit between Alice's in the raw tag index.
        let a1 = commit_tagged(&env, &client, &alice, 10, &tag);
        commit_tagged(&env, &client, &bob, 11, &tag);
        let a2 = commit_tagged(&env, &client, &alice, 12, &tag);
        commit_tagged(&env, &client, &bob, 13, &tag);
        let a3 = commit_tagged(&env, &client, &alice, 14, &tag);

        let first = client.search_my_commitment_metadata(&alice, &tag, &0, &2);
        assert_eq!(first.total_count, 3);
        assert_eq!(first.ip_ids, Vec::from_array(&env, [a1, a2]));
        assert!(first.next_cursor.is_some());

        let second = client.search_my_commitment_metadata(&alice, &tag, &2, &2);
        assert_eq!(second.total_count, 3);
        assert_eq!(second.ip_ids, Vec::from_array(&env, [a3]));
        assert!(second.next_cursor.is_none());
    }

    #[test]
    fn global_search_is_unchanged_and_still_sees_all_owners() {
        let env = Env::default();
        let client = setup(&env);
        let tag = hash(&env, 0xD0);
        let alice = Address::generate(&env);
        let bob = Address::generate(&env);

        commit_tagged(&env, &client, &alice, 20, &tag);
        commit_tagged(&env, &client, &bob, 21, &tag);

        assert_eq!(client.search_commitment_metadata(&tag, &0, &10).total_count, 2);
    }
}
