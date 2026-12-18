//! Tests for the admin emergency pause (#1504).

#[cfg(test)]
mod emergency_pause_tests {
    use crate::{ContractError, IpRegistry, IpRegistryClient};
    use soroban_sdk::testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke};
    use soroban_sdk::{Address, BytesN, Env, Error, Val, Vec};

    fn setup() -> (Env, IpRegistryClient<'static>, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(IpRegistry, ());
        let client = IpRegistryClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        (env, client, admin, contract_id)
    }

    fn hash(env: &Env, byte: u8) -> BytesN<32> {
        BytesN::from_array(env, &[byte; 32])
    }

    fn paused_error() -> Error {
        Error::from_contract_error(ContractError::ContractPaused as u32)
    }

    #[test]
    fn pause_flag_defaults_to_false_and_toggles() {
        let (_env, client, _admin, _cid) = setup();
        assert!(!client.is_paused());
        client.pause();
        assert!(client.is_paused());
        client.unpause();
        assert!(!client.is_paused());
    }

    #[test]
    fn pause_emits_event_only_when_state_changes() {
        let (env, client, _admin, _cid) = setup();

        client.pause();
        assert_eq!(env.events().all().events().len(), 1);

        // Already paused: no state change, so no event.
        client.pause();
        assert_eq!(env.events().all().events().len(), 0);

        client.unpause();
        assert_eq!(env.events().all().events().len(), 1);
    }

    #[test]
    fn commit_ip_is_blocked_while_paused() {
        let (env, client, _admin, _cid) = setup();
        let owner = Address::generate(&env);
        client.pause();

        let res = client.try_commit_ip(&owner, &hash(&env, 0x11), &0u32);
        assert_eq!(res, Err(Ok(paused_error())));
    }

    #[test]
    fn batch_commit_ip_is_blocked_while_paused() {
        let (env, client, _admin, _cid) = setup();
        let owner = Address::generate(&env);
        let mut hashes = Vec::new(&env);
        hashes.push_back(hash(&env, 0x12));
        client.pause();

        let res = client.try_batch_commit_ip(&owner, &hashes);
        assert_eq!(res, Err(Ok(paused_error())));
    }

    #[test]
    fn transfer_ip_is_blocked_while_paused() {
        let (env, client, _admin, _cid) = setup();
        let owner = Address::generate(&env);
        let new_owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &hash(&env, 0x13), &0u32);
        client.pause();

        let res = client.try_transfer_ip(&id, &new_owner);
        assert_eq!(res, Err(Ok(paused_error())));
        assert_eq!(client.get_ip(&id).owner, owner);
    }

    #[test]
    fn revoke_ip_is_blocked_while_paused() {
        let (env, client, _admin, _cid) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &hash(&env, 0x14), &0u32);
        client.pause();

        let res = client.try_revoke_ip(&id);
        assert_eq!(res, Err(Ok(paused_error())));
        assert!(!client.get_ip(&id).revoked);
    }

    #[test]
    fn escrow_entry_points_are_blocked_while_paused() {
        let (env, client, _admin, _cid) = setup();
        let depositor = Address::generate(&env);
        let release_to = Address::generate(&env);
        let id = client.commit_ip(&depositor, &hash(&env, 0x15), &0u32);
        let mut ip_ids = Vec::new(&env);
        ip_ids.push_back(id);

        // Create an escrow before pausing so release and cancel have a real target.
        let escrow_id =
            client.batch_escrow_commitments(&depositor, &ip_ids, &release_to, &1_000u64);

        client.pause();

        let res = client.try_batch_escrow_commitments(&depositor, &ip_ids, &release_to, &1_000u64);
        assert_eq!(res, Err(Ok(paused_error())));

        let res = client.try_release_batch_escrow(&escrow_id);
        assert_eq!(res, Err(Ok(paused_error())));

        let res = client.try_cancel_batch_escrow(&escrow_id);
        assert_eq!(res, Err(Ok(paused_error())));
    }

    #[test]
    fn read_only_functions_and_verify_commitment_work_while_paused() {
        let (env, client, _admin, _cid) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &hash(&env, 0x23), &0u32);
        client.pause();

        assert_eq!(client.get_ip(&id).owner, owner);
        assert!(client.is_ip_owner(&id, &owner));
        assert_eq!(client.list_ip_by_owner(&owner).len(), 1);
        assert!(client.is_paused());
        // verify_commitment is read-only: it must run while paused. A wrong secret
        // returns false rather than panicking on the pause flag.
        let wrong = hash(&env, 0x24);
        assert!(!client.verify_commitment(&id, &wrong, &wrong));
    }

    #[test]
    fn operations_resume_after_unpause() {
        let (env, client, _admin, _cid) = setup();
        let owner = Address::generate(&env);
        client.pause();
        client.unpause();

        let id = client.commit_ip(&owner, &hash(&env, 0x31), &0u32);
        assert_eq!(client.get_ip(&id).owner, owner);
        client.revoke_ip(&id);
        assert!(client.get_ip(&id).revoked);
    }

    #[test]
    fn non_admin_cannot_pause_or_unpause() {
        let (env, client, _admin, contract_id) = setup();
        let attacker = Address::generate(&env);

        env.mock_auths(&[MockAuth {
            address: &attacker,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "pause",
                args: Vec::<Val>::new(&env),
                sub_invokes: &[],
            },
        }]);
        assert!(client.try_pause().is_err());
        assert!(!client.is_paused());

        // Pause as admin (all auths mocked), then confirm a non-admin cannot lift it.
        env.mock_all_auths();
        client.pause();
        env.mock_auths(&[MockAuth {
            address: &attacker,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "unpause",
                args: Vec::<Val>::new(&env),
                sub_invokes: &[],
            },
        }]);
        assert!(client.try_unpause().is_err());
        assert!(client.is_paused());
    }
}
