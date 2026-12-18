//! Tests for the licensee reverse index and `get_licenses_for_licensee` (#1512).

#[cfg(test)]
mod licensee_index_tests {
    use crate::{IpRegistry, IpRegistryClient};
    use soroban_sdk::{testutils::Address as _, Address, BytesN, Env};

    fn setup() -> (Env, IpRegistryClient<'static>) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(IpRegistry, ());
        let client = IpRegistryClient::new(&env, &contract_id);
        (env, client)
    }

    fn commit(env: &Env, client: &IpRegistryClient, owner: &Address, seed: u8) -> u64 {
        let hash = BytesN::from_array(env, &[seed; 32]);
        client.commit_ip(owner, &hash, &0u32)
    }

    fn terms(env: &Env, seed: u8) -> BytesN<32> {
        BytesN::from_array(env, &[seed; 32])
    }

    #[test]
    fn grant_adds_ip_to_licensee_index() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let licensee = Address::generate(&env);
        let ip = commit(&env, &client, &owner, 1);

        client.grant_license(&ip, &licensee, &terms(&env, 9));

        let ids = client.get_licenses_for_licensee(&licensee, &0u32, &0u32);
        assert_eq!(ids.len(), 1);
        assert_eq!(ids.get(0).unwrap(), ip);
    }

    #[test]
    fn unrelated_address_has_no_licenses() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let licensee = Address::generate(&env);
        let stranger = Address::generate(&env);
        let ip = commit(&env, &client, &owner, 1);
        client.grant_license(&ip, &licensee, &terms(&env, 9));

        assert_eq!(
            client
                .get_licenses_for_licensee(&stranger, &0u32, &0u32)
                .len(),
            0
        );
    }

    #[test]
    fn replacing_terms_does_not_duplicate_index_entry() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let licensee = Address::generate(&env);
        let ip = commit(&env, &client, &owner, 1);

        client.grant_license(&ip, &licensee, &terms(&env, 1));
        client.grant_license(&ip, &licensee, &terms(&env, 2));

        let ids = client.get_licenses_for_licensee(&licensee, &0u32, &0u32);
        assert_eq!(ids.len(), 1);
        assert_eq!(ids.get(0).unwrap(), ip);
    }

    #[test]
    fn revoke_removes_ip_from_licensee_index() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let licensee = Address::generate(&env);
        let ip1 = commit(&env, &client, &owner, 1);
        let ip2 = commit(&env, &client, &owner, 2);
        client.grant_license(&ip1, &licensee, &terms(&env, 9));
        client.grant_license(&ip2, &licensee, &terms(&env, 9));

        client.revoke_license(&ip1, &licensee);

        let ids = client.get_licenses_for_licensee(&licensee, &0u32, &0u32);
        assert_eq!(ids.len(), 1);
        assert_eq!(ids.get(0).unwrap(), ip2);
    }

    #[test]
    fn revoking_last_license_empties_index_and_regrant_works() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let licensee = Address::generate(&env);
        let ip = commit(&env, &client, &owner, 1);

        client.grant_license(&ip, &licensee, &terms(&env, 9));
        client.revoke_license(&ip, &licensee);
        assert_eq!(
            client
                .get_licenses_for_licensee(&licensee, &0u32, &0u32)
                .len(),
            0
        );

        client.grant_license(&ip, &licensee, &terms(&env, 9));
        let ids = client.get_licenses_for_licensee(&licensee, &0u32, &0u32);
        assert_eq!(ids.len(), 1);
        assert_eq!(ids.get(0).unwrap(), ip);
    }

    #[test]
    fn transfer_clears_index_for_outgoing_licensees() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let new_owner = Address::generate(&env);
        let licensee = Address::generate(&env);
        let ip = commit(&env, &client, &owner, 1);
        client.grant_license(&ip, &licensee, &terms(&env, 9));

        client.transfer_ip(&ip, &new_owner);

        // Licenses are cleared on transfer, so the reverse index must follow.
        assert_eq!(client.get_licenses(&ip).len(), 0);
        assert_eq!(
            client
                .get_licenses_for_licensee(&licensee, &0u32, &0u32)
                .len(),
            0
        );
    }

    #[test]
    fn paging_returns_consecutive_windows() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let licensee = Address::generate(&env);
        let mut ips = soroban_sdk::Vec::<u64>::new(&env);
        for seed in 1..=5u8 {
            let ip = commit(&env, &client, &owner, seed);
            client.grant_license(&ip, &licensee, &terms(&env, 9));
            ips.push_back(ip);
        }

        let first = client.get_licenses_for_licensee(&licensee, &0u32, &2u32);
        assert_eq!(first.len(), 2);
        assert_eq!(first.get(0).unwrap(), ips.get(0).unwrap());
        assert_eq!(first.get(1).unwrap(), ips.get(1).unwrap());

        let second = client.get_licenses_for_licensee(&licensee, &2u32, &2u32);
        assert_eq!(second.len(), 2);
        assert_eq!(second.get(0).unwrap(), ips.get(2).unwrap());

        let last = client.get_licenses_for_licensee(&licensee, &4u32, &2u32);
        assert_eq!(last.len(), 1);
        assert_eq!(last.get(0).unwrap(), ips.get(4).unwrap());

        let past_end = client.get_licenses_for_licensee(&licensee, &10u32, &2u32);
        assert_eq!(past_end.len(), 0);
    }

    #[test]
    fn zero_or_oversized_limit_caps_at_page_maximum() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let licensee = Address::generate(&env);
        for seed in 1..=3u8 {
            let ip = commit(&env, &client, &owner, seed);
            client.grant_license(&ip, &licensee, &terms(&env, 9));
        }

        // 0 and anything above the 64-entry cap both return every entry here.
        assert_eq!(
            client.get_licenses_for_licensee(&licensee, &0u32, &0u32).len(),
            3
        );
        assert_eq!(
            client
                .get_licenses_for_licensee(&licensee, &0u32, &1_000u32)
                .len(),
            3
        );
    }
}
