//! Tests for admin-configurable network PoW difficulty (#1507).

#[cfg(test)]
mod pow_difficulty_admin_tests {
    use crate::{
        ContractError, IpRegistry, IpRegistryClient, MAX_POW_DIFFICULTY, MIN_POW_DIFFICULTY,
    };
    use soroban_sdk::testutils::{Address as _, Events as _, MockAuth, MockAuthInvoke};
    use soroban_sdk::{symbol_short, Address, BytesN, Env, Error, IntoVal, Val, Vec};

    fn setup() -> (Env, IpRegistryClient<'static>, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(IpRegistry, ());
        let client = IpRegistryClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        (env, client, contract_id)
    }

    fn out_of_bounds() -> Error {
        Error::from_contract_error(ContractError::PowDifficultyOutOfBounds as u32)
    }

    #[test]
    fn default_difficulty_is_unchanged_before_any_set() {
        let (_env, client, _cid) = setup();
        assert_eq!(client.get_pow_difficulty(), 4);
    }

    #[test]
    fn admin_can_set_difficulty_within_bounds() {
        let (_env, client, _cid) = setup();
        client.set_pow_difficulty(&8u32);
        assert_eq!(client.get_pow_difficulty(), 8);

        client.set_pow_difficulty(&MIN_POW_DIFFICULTY);
        assert_eq!(client.get_pow_difficulty(), MIN_POW_DIFFICULTY);

        client.set_pow_difficulty(&MAX_POW_DIFFICULTY);
        assert_eq!(client.get_pow_difficulty(), MAX_POW_DIFFICULTY);
    }

    #[test]
    fn values_below_minimum_are_rejected() {
        let (_env, client, _cid) = setup();
        let res = client.try_set_pow_difficulty(&0u32);
        assert_eq!(res, Err(Ok(out_of_bounds())));
        assert_eq!(client.get_pow_difficulty(), 4);
    }

    #[test]
    fn values_above_maximum_are_rejected() {
        let (_env, client, _cid) = setup();
        let res = client.try_set_pow_difficulty(&(MAX_POW_DIFFICULTY + 1));
        assert_eq!(res, Err(Ok(out_of_bounds())));
        assert_eq!(client.get_pow_difficulty(), 4);
    }

    #[test]
    fn non_admin_cannot_set_difficulty() {
        let (env, client, contract_id) = setup();
        let attacker = Address::generate(&env);
        let args: Vec<Val> = (8u32,).into_val(&env);
        env.mock_auths(&[MockAuth {
            address: &attacker,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "set_pow_difficulty",
                args,
                sub_invokes: &[],
            },
        }]);

        assert!(client.try_set_pow_difficulty(&8u32).is_err());
        assert_eq!(client.get_pow_difficulty(), 4);
    }

    #[test]
    fn set_emits_old_and_new_values() {
        let (env, client, contract_id) = setup();
        client.set_pow_difficulty(&8u32);

        // Previous value was 8; set it to 12 and check the event carries both.
        client.set_pow_difficulty(&12u32);

        assert_eq!(
            env.events().all(),
            soroban_sdk::vec![
                &env,
                (
                    contract_id.clone(),
                    (symbol_short!("pow_set"),).into_val(&env),
                    (8u32, 12u32).into_val(&env),
                )
            ]
        );
    }

    #[test]
    fn verify_commitment_pow_uses_the_new_difficulty() {
        let (env, client, _cid) = setup();
        let commitment = BytesN::from_array(&env, &[0x71u8; 32]);

        // At difficulty 1 about half of nonces pass; find one that does.
        client.set_pow_difficulty(&1u32);
        let nonce = (0u64..1_000)
            .find(|n| client.verify_commitment_pow(&commitment, n))
            .expect("a passing nonce exists at difficulty 1");

        // Raising the network difficulty to 32 makes that same nonce fail.
        client.set_pow_difficulty(&32u32);
        assert!(!client.verify_commitment_pow(&commitment, &nonce));
    }

    #[test]
    fn existing_commitments_keep_the_difficulty_they_were_created_under() {
        let (env, client, _cid) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &BytesN::from_array(&env, &[0x72u8; 32]), &0u32);
        let strength_before = client.get_ip_strength(&id);

        client.set_pow_difficulty(&20u32);

        assert_eq!(client.get_ip_strength(&id), strength_before);
    }
}
