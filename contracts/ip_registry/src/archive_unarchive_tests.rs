//! Tests for `unarchive_commitment` and `archive_by_policy` (#1513).

#[cfg(test)]
mod archive_unarchive_tests {
    use crate::{IpRegistry, IpRegistryClient};
    use soroban_sdk::testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke};
    use soroban_sdk::{Address, BytesN, Env, IntoVal, Val, Vec};

    fn setup() -> (Env, IpRegistryClient<'static>, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(IpRegistry, ());
        let client = IpRegistryClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        let owner = Address::generate(&env);
        (env, client, admin, owner)
    }

    fn commit(env: &Env, client: &IpRegistryClient, owner: &Address, seed: u8) -> u64 {
        client.commit_ip(owner, &BytesN::from_array(env, &[seed; 32]), &0u32)
    }

    #[test]
    fn owner_can_unarchive_an_owner_archive() {
        let (env, client, _admin, owner) = setup();
        let ip = commit(&env, &client, &owner, 1);

        client.archive_commitment(&ip);
        assert!(client.is_commitment_archived(&ip));

        client.unarchive_commitment(&ip);
        assert!(!client.is_commitment_archived(&ip));
    }

    #[test]
    fn unarchive_when_not_archived_is_a_noop() {
        let (env, client, _admin, owner) = setup();
        let ip = commit(&env, &client, &owner, 1);

        client.unarchive_commitment(&ip);
        assert!(!client.is_commitment_archived(&ip));
    }

    #[test]
    fn unarchive_requires_owner_auth() {
        let (env, client, _admin, owner) = setup();
        let ip = commit(&env, &client, &owner, 1);
        client.archive_commitment(&ip);

        env.mock_auths(&[]);
        assert!(client.try_unarchive_commitment(&ip).is_err());
        assert!(client.is_commitment_archived(&ip));
    }

    #[test]
    fn unarchive_emits_an_event() {
        let (env, client, _admin, owner) = setup();
        let ip = commit(&env, &client, &owner, 1);
        client.archive_commitment(&ip);

        client.unarchive_commitment(&ip);

        // `events().all()` reports the events of the latest invocation.
        assert_eq!(env.events().all().events().len(), 1);
    }

    #[test]
    fn policy_archive_blocks_owner_unarchive() {
        let (env, client, _admin, owner) = setup();
        let ip = commit(&env, &client, &owner, 1);

        client.archive_by_policy(&ip);
        assert!(client.is_commitment_archived(&ip));

        assert!(client.try_unarchive_commitment(&ip).is_err());
        assert!(client.is_commitment_archived(&ip));
    }

    #[test]
    fn policy_archive_over_owner_archive_blocks_owner_unarchive() {
        let (env, client, _admin, owner) = setup();
        let ip = commit(&env, &client, &owner, 1);

        client.archive_commitment(&ip);
        client.archive_by_policy(&ip);

        assert!(client.try_unarchive_commitment(&ip).is_err());
        assert!(client.is_commitment_archived(&ip));
    }

    #[test]
    fn archive_by_policy_requires_admin_auth() {
        let (env, client, _admin, owner) = setup();
        let ip = commit(&env, &client, &owner, 1);

        // Only the commitment owner is authorized; policy archiving must still fail.
        let contract_id = client.address.clone();
        env.mock_auths(&[MockAuth {
            address: &owner,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "archive_by_policy",
                args: Vec::<Val>::from_array(&env, [ip.into_val(&env)]),
                sub_invokes: &[],
            },
        }]);
        assert!(client.try_archive_by_policy(&ip).is_err());
        assert!(!client.is_commitment_archived(&ip));
    }

    #[test]
    fn archive_by_policy_rejects_unknown_ip() {
        let (_env, client, _admin, _owner) = setup();
        assert!(client.try_archive_by_policy(&999u64).is_err());
    }
}
