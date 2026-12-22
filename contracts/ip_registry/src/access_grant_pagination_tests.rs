//! #1508: paginated reads for IP access grants.
//!
//! Note: `grant_ip_access_with_expiry` appends to the IP's audit trail, which is
//! one persistent ledger entry. Soroban caps entries at 64 KiB, so granting
//! 500 times on one IP through the public API hits that limit. The 500-grant
//! paging test therefore seeds the grant list directly; the API-path test uses
//! a small number of real grants.

#[cfg(test)]
mod access_grant_pagination_tests {
    use crate::types::{DataKey, IpAccessGrant};
    use crate::{IpRegistry, IpRegistryClient, MAX_ACCESS_GRANTS_PAGE};
    use soroban_sdk::{testutils::Address as _, Address, BytesN, Env, Vec};

    const GRANT_COUNT: u32 = 500;

    /// Register the contract. Returns the client and the contract address.
    fn register(env: &Env) -> (IpRegistryClient<'_>, Address) {
        env.mock_all_auths();
        let contract_id = env.register(IpRegistry, ());
        let client = IpRegistryClient::new(env, &contract_id);
        (client, contract_id)
    }

    /// Commit one IP and write `GRANT_COUNT` grants for it straight into storage.
    /// Returns the client, the IP id and the grantees in grant order.
    fn setup_seeded(env: &Env) -> (IpRegistryClient<'_>, u64, Vec<Address>) {
        let (client, contract_id) = register(env);
        let owner = Address::generate(env);
        let ip_id = client.commit_ip(&owner, &BytesN::from_array(env, &[7u8; 32]), &0u32);

        let mut grants = Vec::new(env);
        let mut grantees = Vec::new(env);
        for _ in 0..GRANT_COUNT {
            let grantee = Address::generate(env);
            grants.push_back(IpAccessGrant {
                grantee: grantee.clone(),
                access_level: 1,
                expires_at: None,
            });
            grantees.push_back(grantee);
        }
        env.as_contract(&contract_id, || {
            env.storage()
                .persistent()
                .set(&DataKey::IpAccessGrants(ip_id), &grants);
        });
        (client, ip_id, grantees)
    }

    #[test]
    fn test_pages_through_all_500_grants() {
        let env = Env::default();
        let (client, ip_id, grantees) = setup_seeded(&env);

        let page_size = 100;
        let mut start = 0u32;
        let mut collected = Vec::new(&env);
        loop {
            let page = client.get_ip_access_grants_page(&ip_id, &start, &page_size);
            for grant in page.iter() {
                collected.push_back(grant.grantee);
            }
            if page.len() < page_size {
                break;
            }
            start += page_size;
        }

        assert_eq!(collected.len(), GRANT_COUNT);
        for i in 0..GRANT_COUNT {
            assert_eq!(collected.get(i).unwrap(), grantees.get(i).unwrap());
        }
    }

    #[test]
    fn test_page_past_end_is_empty() {
        let env = Env::default();
        let (client, ip_id, _) = setup_seeded(&env);

        assert_eq!(client.get_ip_access_grants_page(&ip_id, &GRANT_COUNT, &10).len(), 0);
        assert_eq!(client.get_ip_access_grants_page(&ip_id, &(GRANT_COUNT + 50), &10).len(), 0);
    }

    #[test]
    fn test_final_partial_page_returns_remainder() {
        let env = Env::default();
        let (client, ip_id, grantees) = setup_seeded(&env);

        let page = client.get_ip_access_grants_page(&ip_id, &(GRANT_COUNT - 3), &10);
        assert_eq!(page.len(), 3);
        assert_eq!(page.get(0).unwrap().grantee, grantees.get(GRANT_COUNT - 3).unwrap());
    }

    #[test]
    fn test_limit_above_cap_is_clamped() {
        let env = Env::default();
        let (client, ip_id, _) = setup_seeded(&env);

        let page = client.get_ip_access_grants_page(&ip_id, &0, &(MAX_ACCESS_GRANTS_PAGE * 10));
        assert_eq!(page.len(), MAX_ACCESS_GRANTS_PAGE);
    }

    #[test]
    fn test_zero_limit_uses_cap() {
        let env = Env::default();
        let (client, ip_id, _) = setup_seeded(&env);

        assert_eq!(client.get_ip_access_grants_page(&ip_id, &0, &0).len(), MAX_ACCESS_GRANTS_PAGE);
    }

    #[test]
    fn test_pages_match_grants_created_through_api() {
        let env = Env::default();
        let (client, _) = register(&env);
        let owner = Address::generate(&env);
        let ip_id = client.commit_ip(&owner, &BytesN::from_array(&env, &[8u8; 32]), &0u32);

        let mut grantees = Vec::new(&env);
        for _ in 0..5 {
            let grantee = Address::generate(&env);
            client.grant_ip_access_with_expiry(&ip_id, &grantee, &2u32, &None);
            grantees.push_back(grantee);
        }

        let first = client.get_ip_access_grants_page(&ip_id, &0, &2);
        assert_eq!(first.len(), 2);
        assert_eq!(first.get(0).unwrap().grantee, grantees.get(0).unwrap());
        assert_eq!(first.get(1).unwrap().grantee, grantees.get(1).unwrap());

        let last = client.get_ip_access_grants_page(&ip_id, &4, &2);
        assert_eq!(last.len(), 1);
        assert_eq!(last.get(0).unwrap().grantee, grantees.get(4).unwrap());
        assert_eq!(last.get(0).unwrap().access_level, 2);
    }

    #[test]
    fn test_paged_read_on_ip_without_grants_is_empty() {
        let env = Env::default();
        let (client, _) = register(&env);
        let owner = Address::generate(&env);
        let ip_id = client.commit_ip(&owner, &BytesN::from_array(&env, &[9u8; 32]), &0u32);

        assert_eq!(client.get_ip_access_grants_page(&ip_id, &0, &10).len(), 0);
    }
}
