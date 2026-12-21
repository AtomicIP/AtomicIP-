//! Tests for admin rotation via the two-step `set_admin` / `accept_admin` flow (#1515).

#[cfg(test)]
mod admin_rotation_tests {
    use crate::{AtomicSwap, AtomicSwapClient};
    use soroban_sdk::testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke};
    use soroban_sdk::{Address, Env, IntoVal, Val, Vec};

    /// Initialized contract whose deployer is the first admin.
    fn setup() -> (Env, AtomicSwapClient<'static>, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);
        let deployer = Address::generate(&env);
        let registry = Address::generate(&env);
        client.initialize(&deployer, &registry);
        (env, client, deployer, contract_id)
    }

    /// Authorize exactly one address for exactly one call on `contract_id`.
    fn only_authorize(
        env: &Env,
        contract_id: &Address,
        signer: &Address,
        fn_name: &'static str,
        args: Vec<Val>,
    ) {
        env.mock_auths(&[MockAuth {
            address: signer,
            invoke: &MockAuthInvoke {
                contract: contract_id,
                fn_name,
                args,
                sub_invokes: &[],
            },
        }]);
    }

    #[test]
    fn bootstrap_sets_admin_immediately_on_uninitialized_contract() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(&env, &contract_id);
        let admin = Address::generate(&env);

        client.set_admin(&admin);

        assert!(client.get_pending_admin().is_none());
        // Admin-gated calls work straight away.
        client.pause(&admin);
    }

    #[test]
    fn non_admin_cannot_claim_admin_after_initialize() {
        // Regression: while `initialize` stored the admin only in persistent
        // storage, `set_admin` saw no admin and let any caller take over.
        let (env, client, _deployer, contract_id) = setup();
        let stranger = Address::generate(&env);

        only_authorize(
            &env,
            &contract_id,
            &stranger,
            "set_admin",
            soroban_sdk::vec![&env, stranger.clone().into_val(&env)],
        );
        assert!(client.try_set_admin(&stranger).is_err());
        assert!(client.get_pending_admin().is_none());
    }

    #[test]
    fn set_admin_nominates_without_moving_rights() {
        let (env, client, deployer, contract_id) = setup();
        let nominee = Address::generate(&env);

        only_authorize(
            &env,
            &contract_id,
            &deployer,
            "set_admin",
            soroban_sdk::vec![&env, nominee.clone().into_val(&env)],
        );
        client.set_admin(&nominee);

        assert_eq!(client.get_pending_admin(), Some(nominee.clone()));
        // The current admin still controls admin-gated functions.
        only_authorize(
            &env,
            &contract_id,
            &deployer,
            "pause",
            soroban_sdk::vec![&env, deployer.clone().into_val(&env)],
        );
        client.pause(&deployer);
    }

    #[test]
    fn rotation_requires_current_admin_auth() {
        let (env, client, _deployer, contract_id) = setup();
        let stranger = Address::generate(&env);
        let nominee = Address::generate(&env);

        only_authorize(
            &env,
            &contract_id,
            &stranger,
            "set_admin",
            soroban_sdk::vec![&env, nominee.clone().into_val(&env)],
        );
        assert!(client.try_set_admin(&nominee).is_err());
        assert!(client.get_pending_admin().is_none());
    }

    #[test]
    fn accept_requires_nominee_auth() {
        let (env, client, _deployer, _contract_id) = setup();
        let nominee = Address::generate(&env);
        client.set_admin(&nominee);

        env.mock_auths(&[]);
        assert!(client.try_accept_admin().is_err());
        assert_eq!(client.get_pending_admin(), Some(nominee));
    }

    #[test]
    fn accept_moves_admin_rights_to_nominee() {
        let (env, client, deployer, contract_id) = setup();
        let nominee = Address::generate(&env);
        client.set_admin(&nominee);

        only_authorize(
            &env,
            &contract_id,
            &nominee,
            "accept_admin",
            soroban_sdk::vec![&env],
        );
        client.accept_admin();
        assert!(client.get_pending_admin().is_none());

        // The nominee now controls admin-gated functions...
        only_authorize(
            &env,
            &contract_id,
            &nominee,
            "pause",
            soroban_sdk::vec![&env, nominee.clone().into_val(&env)],
        );
        client.pause(&nominee);

        // ...and the old admin no longer does.
        only_authorize(
            &env,
            &contract_id,
            &deployer,
            "unpause",
            soroban_sdk::vec![&env, deployer.clone().into_val(&env)],
        );
        assert!(client.try_unpause(&deployer).is_err());
    }

    #[test]
    fn accept_emits_one_admin_changed_event() {
        let (env, client, _deployer, _contract_id) = setup();
        let nominee = Address::generate(&env);
        client.set_admin(&nominee);

        client.accept_admin();

        // `events().all()` reports the events of the latest invocation.
        assert_eq!(env.events().all().events().len(), 1);
    }

    #[test]
    fn accept_without_nomination_is_rejected() {
        let (_env, client, _deployer, _contract_id) = setup();
        assert!(client.try_accept_admin().is_err());
    }

    #[test]
    fn nominating_current_admin_is_a_noop() {
        let (env, client, deployer, _contract_id) = setup();

        client.set_admin(&deployer);

        assert!(client.get_pending_admin().is_none());
        assert_eq!(env.events().all().events().len(), 0);
        client.pause(&deployer);
    }

    #[test]
    fn new_nomination_replaces_the_previous_one() {
        let (env, client, _deployer, _contract_id) = setup();
        let first = Address::generate(&env);
        let second = Address::generate(&env);

        client.set_admin(&first);
        client.set_admin(&second);
        assert_eq!(client.get_pending_admin(), Some(second.clone()));

        env.mock_auths(&[]);
        assert!(client.try_accept_admin().is_err());
    }

    #[test]
    fn cancel_withdraws_the_nomination_and_keeps_admin() {
        let (env, client, deployer, _contract_id) = setup();
        let nominee = Address::generate(&env);
        client.set_admin(&nominee);

        client.cancel_admin_proposal();

        assert!(client.get_pending_admin().is_none());
        assert!(client.try_accept_admin().is_err());
        client.pause(&deployer);
    }
}
