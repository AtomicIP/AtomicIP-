//! Tests for the commitment snapshot cooldown (#1514).

#[cfg(test)]
mod snapshot_cooldown_tests {
    use crate::{
        IpRegistry, IpRegistryClient, DEFAULT_SNAPSHOT_COOLDOWN_LEDGERS, MAX_SNAPSHOT_PAGE_SIZE,
    };
    use soroban_sdk::testutils::{Address as _, Ledger as _, MockAuth, MockAuthInvoke};
    use soroban_sdk::{Address, Env, IntoVal, Val, Vec};

    fn setup() -> (Env, IpRegistryClient<'static>, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(IpRegistry, ());
        let client = IpRegistryClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        (env, client, admin, contract_id)
    }

    /// Takes a complete snapshot by paging through the registry, returning its ID.
    fn take_snapshot(client: &IpRegistryClient<'_>) -> u64 {
        let mut cursor = 1u64;
        loop {
            let page = client.take_commitment_snapshot(&cursor, &MAX_SNAPSHOT_PAGE_SIZE);
            if page.finalized {
                return page.snapshot_id;
            }
            cursor = page.next_start_ip_id;
        }
    }

    fn advance(env: &Env, ledgers: u32) {
        let next = env.ledger().sequence() + ledgers;
        env.ledger().set_sequence_number(next);
    }

    #[test]
    fn default_cooldown_is_the_documented_constant() {
        let (_env, client, _admin, _contract_id) = setup();
        assert_eq!(client.get_snapshot_cooldown(), DEFAULT_SNAPSHOT_COOLDOWN_LEDGERS);
    }

    #[test]
    fn first_snapshot_is_always_allowed() {
        let (_env, client, _admin, _contract_id) = setup();
        assert_eq!(take_snapshot(&client), 1);
    }

    #[test]
    fn back_to_back_snapshot_is_rejected() {
        let (_env, client, _admin, _contract_id) = setup();
        take_snapshot(&client);
        assert!(client.try_take_commitment_snapshot(&1u64, &MAX_SNAPSHOT_PAGE_SIZE).is_err());
    }

    #[test]
    fn snapshot_is_allowed_once_the_cooldown_has_elapsed() {
        let (env, client, _admin, _contract_id) = setup();
        assert_eq!(take_snapshot(&client), 1);

        advance(&env, DEFAULT_SNAPSHOT_COOLDOWN_LEDGERS);

        assert_eq!(take_snapshot(&client), 2);
    }

    #[test]
    fn snapshot_one_ledger_early_is_still_rejected() {
        let (env, client, _admin, _contract_id) = setup();
        take_snapshot(&client);

        advance(&env, DEFAULT_SNAPSHOT_COOLDOWN_LEDGERS - 1);

        assert!(client.try_take_commitment_snapshot(&1u64, &MAX_SNAPSHOT_PAGE_SIZE).is_err());
    }

    #[test]
    fn admin_can_configure_the_cooldown() {
        let (env, client, _admin, _contract_id) = setup();
        client.set_snapshot_cooldown(&10u32);
        assert_eq!(client.get_snapshot_cooldown(), 10);

        take_snapshot(&client);
        advance(&env, 9);
        assert!(client.try_take_commitment_snapshot(&1u64, &MAX_SNAPSHOT_PAGE_SIZE).is_err());
        advance(&env, 1);
        assert_eq!(take_snapshot(&client), 2);
    }

    #[test]
    fn zero_cooldown_disables_rate_limiting() {
        let (_env, client, _admin, _contract_id) = setup();
        client.set_snapshot_cooldown(&0u32);

        assert_eq!(take_snapshot(&client), 1);
        assert_eq!(take_snapshot(&client), 2);
        assert_eq!(take_snapshot(&client), 3);
    }

    #[test]
    fn non_admin_cannot_change_the_cooldown() {
        let (env, client, _admin, contract_id) = setup();
        let stranger = Address::generate(&env);

        env.mock_auths(&[MockAuth {
            address: &stranger,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "set_snapshot_cooldown",
                args: Vec::<Val>::from_array(&env, [0u32.into_val(&env)]),
                sub_invokes: &[],
            },
        }]);

        assert!(client.try_set_snapshot_cooldown(&0u32).is_err());
        assert_eq!(client.get_snapshot_cooldown(), DEFAULT_SNAPSHOT_COOLDOWN_LEDGERS);
    }

    #[test]
    fn rejected_snapshot_does_not_consume_an_id_or_reset_the_window() {
        let (env, client, _admin, _contract_id) = setup();
        take_snapshot(&client);

        advance(&env, 5);
        assert!(client.try_take_commitment_snapshot(&1u64, &MAX_SNAPSHOT_PAGE_SIZE).is_err());

        // The window is still anchored at the first snapshot, so the next id is 2
        // only once the full cooldown has passed from that point.
        advance(&env, DEFAULT_SNAPSHOT_COOLDOWN_LEDGERS - 5);
        assert_eq!(take_snapshot(&client), 2);
    }
}
