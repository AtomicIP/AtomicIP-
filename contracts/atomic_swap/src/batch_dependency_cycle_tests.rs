//! #1518: `execute_batch_with_deps` must reject out-of-batch dependencies and
//! dependency cycles before any swap in the batch is executed.

#[cfg(test)]
mod batch_dependency_cycle_tests {
    use ip_registry::{IpRegistry, IpRegistryClient};
    use soroban_sdk::{
        testutils::Address as _, Address, Bytes, BytesN, Env, Vec,
    };

    use crate::{AtomicSwap, AtomicSwapClient, SwapStatus};

    const PRICE: i128 = 1_000;

    fn commit_ip(env: &Env, registry: &IpRegistryClient, owner: &Address, seed: u8) -> u64 {
        let secret = BytesN::from_array(env, &[seed; 32]);
        let blinding = BytesN::from_array(env, &[seed.wrapping_add(1); 32]);
        let mut preimage = Bytes::new(env);
        preimage.append(&Bytes::from(secret));
        preimage.append(&Bytes::from(blinding));
        let commitment_hash: BytesN<32> = env.crypto().sha256(&preimage).into();
        registry.commit_ip(owner, &commitment_hash, &0u32)
    }

    /// Three pending swaps, each on its own IP, sharing one seller and buyer.
    fn setup(env: &Env) -> (AtomicSwapClient<'_>, [u64; 3]) {
        let admin = Address::generate(env);
        let seller = Address::generate(env);
        let buyer = Address::generate(env);
        let token_admin = Address::generate(env);
        let token = env
            .register_stellar_asset_contract_v2(token_admin)
            .address();

        let registry_id = env.register(IpRegistry, ());
        let registry = IpRegistryClient::new(env, &registry_id);
        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(env, &contract_id);
        client.initialize(&admin, &registry_id);

        let mut ids = [0u64; 3];
        for (slot, seed) in ids.iter_mut().zip([2u8, 7, 11]) {
            let ip = commit_ip(env, &registry, &seller, seed);
            *slot = client.initiate_swap(
                &token, &ip, &seller, &PRICE, &buyer, &0u32, &None, &0i128, &false,
            );
        }
        (client, ids)
    }

    fn assert_all_pending(client: &AtomicSwapClient, ids: &[u64]) {
        for id in ids {
            assert_eq!(client.get_swap(id).unwrap().status, SwapStatus::Pending);
        }
    }

    /// Swap 0 depends on swap 1 and swap 1 depends on swap 0.
    #[test]
    #[should_panic(expected = "Error(Contract, #97)")]
    fn test_direct_cycle_is_rejected() {
        let env = Env::default();
        env.mock_all_auths();
        let (client, ids) = setup(&env);

        let swap_ids = Vec::from_array(&env, [ids[0], ids[1]]);
        let dependencies = Vec::from_array(
            &env,
            [Vec::from_array(&env, [ids[1]]), Vec::from_array(&env, [ids[0]])],
        );
        client.execute_batch_with_deps(&swap_ids, &false, &dependencies);
    }

    /// 0 → 1 → 2 → 0: no swap is directly self-referential, but the loop cannot
    /// be ordered.
    #[test]
    #[should_panic(expected = "Error(Contract, #97)")]
    fn test_indirect_cycle_is_rejected() {
        let env = Env::default();
        env.mock_all_auths();
        let (client, ids) = setup(&env);

        let swap_ids = Vec::from_array(&env, [ids[0], ids[1], ids[2]]);
        let dependencies = Vec::from_array(
            &env,
            [
                Vec::from_array(&env, [ids[1]]),
                Vec::from_array(&env, [ids[2]]),
                Vec::from_array(&env, [ids[0]]),
            ],
        );
        client.execute_batch_with_deps(&swap_ids, &false, &dependencies);
    }

    #[test]
    #[should_panic(expected = "Error(Contract, #97)")]
    fn test_self_dependency_is_rejected() {
        let env = Env::default();
        env.mock_all_auths();
        let (client, ids) = setup(&env);

        let swap_ids = Vec::from_array(&env, [ids[0], ids[1]]);
        let dependencies = Vec::from_array(
            &env,
            [Vec::from_array(&env, [ids[0]]), Vec::new(&env)],
        );
        client.execute_batch_with_deps(&swap_ids, &false, &dependencies);
    }

    /// A dependency on an ID outside the batch is rejected even though the
    /// referenced ID does not exist here.
    #[test]
    #[should_panic(expected = "Error(Contract, #96)")]
    fn test_out_of_batch_dependency_is_rejected() {
        let env = Env::default();
        env.mock_all_auths();
        let (client, ids) = setup(&env);

        let swap_ids = Vec::from_array(&env, [ids[0], ids[1]]);
        let dependencies = Vec::from_array(
            &env,
            [Vec::from_array(&env, [ids[2]]), Vec::new(&env)],
        );
        client.execute_batch_with_deps(&swap_ids, &false, &dependencies);
    }

    /// A rejected cycle must leave every swap in the batch untouched.
    #[test]
    fn test_rejected_cycle_leaves_batch_pending() {
        let env = Env::default();
        env.mock_all_auths();
        let (client, ids) = setup(&env);

        let swap_ids = Vec::from_array(&env, [ids[0], ids[1]]);
        let dependencies = Vec::from_array(
            &env,
            [Vec::from_array(&env, [ids[1]]), Vec::from_array(&env, [ids[0]])],
        );
        let result = client.try_execute_batch_with_deps(&swap_ids, &false, &dependencies);
        assert!(result.is_err());

        assert_all_pending(&client, &ids[..2]);
    }

    /// Dependencies are honored even when the dependent is listed first: the
    /// batch is reordered internally so swap 2 runs before swap 0, which runs
    /// before swap 1.
    #[test]
    fn test_valid_chain_executes_in_dependency_order() {
        let env = Env::default();
        env.mock_all_auths();
        let (client, ids) = setup(&env);

        let swap_ids = Vec::from_array(&env, [ids[0], ids[1], ids[2]]);
        let dependencies = Vec::from_array(
            &env,
            [
                Vec::from_array(&env, [ids[2]]),
                Vec::from_array(&env, [ids[0]]),
                Vec::new(&env),
            ],
        );
        let results = client.execute_batch_with_deps(&swap_ids, &false, &dependencies);

        assert_eq!(results, Vec::from_array(&env, [true, true, true]));
        for id in ids {
            assert_eq!(client.get_swap(&id).unwrap().status, SwapStatus::Completed);
        }
    }
}
