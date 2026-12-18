//! Tests for the `get_ip_expiry` getter (#1506).

#[cfg(test)]
mod ip_expiry_getter_tests {
    use crate::{IpRegistry, IpRegistryClient};
    use soroban_sdk::testutils::{Address as _, Ledger as _};
    use soroban_sdk::{Address, BytesN, Env};

    fn setup() -> (Env, IpRegistryClient<'static>) {
        let env = Env::default();
        env.mock_all_auths();
        env.ledger().with_mut(|l| l.timestamp = 1_000);
        let contract_id = env.register(IpRegistry, ());
        let client = IpRegistryClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        (env, client)
    }

    #[test]
    fn get_ip_expiry_returns_none_when_unset() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &BytesN::from_array(&env, &[0x61u8; 32]), &0u32);

        assert_eq!(client.get_ip_expiry(&id), None);
    }

    #[test]
    fn get_ip_expiry_returns_expiry_and_grace_when_set() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &BytesN::from_array(&env, &[0x62u8; 32]), &0u32);

        client.set_ip_expiry(&id, &5_000u64, &300u64);

        assert_eq!(client.get_ip_expiry(&id), Some((5_000u64, 300u64)));
    }

    #[test]
    fn get_ip_expiry_returns_none_after_expiry_is_removed() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &BytesN::from_array(&env, &[0x63u8; 32]), &0u32);
        client.set_ip_expiry(&id, &5_000u64, &300u64);

        // expiry_timestamp = 0 removes the expiry; the leftover grace period is meaningless.
        client.set_ip_expiry(&id, &0u64, &300u64);

        assert_eq!(client.get_ip_expiry(&id), None);
    }

    #[test]
    fn get_ip_expiry_reflects_latest_set() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &BytesN::from_array(&env, &[0x64u8; 32]), &0u32);
        client.set_ip_expiry(&id, &5_000u64, &300u64);
        client.set_ip_expiry(&id, &7_000u64, &0u64);

        assert_eq!(client.get_ip_expiry(&id), Some((7_000u64, 0u64)));
    }

    #[test]
    fn get_ip_expiry_rejects_unknown_ip() {
        let (_env, client) = setup();
        assert!(client.try_get_ip_expiry(&404u64).is_err());
    }
}
