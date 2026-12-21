//! Tests for admin reinstatement of revoked IPs (#1505).

#[cfg(test)]
mod reinstate_tests {
    use crate::{ContractError, DataKey, IpRegistry, IpRegistryClient};
    use soroban_sdk::testutils::{
        Address as _, Events as _, Ledger as _, MockAuth, MockAuthInvoke,
    };
    use soroban_sdk::{symbol_short, Address, BytesN, Env, Error, IntoVal, String, Val, Vec};

    fn setup() -> (Env, IpRegistryClient<'static>, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        env.ledger().with_mut(|l| l.timestamp = 1_000);
        let contract_id = env.register(IpRegistry, ());
        let client = IpRegistryClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        (env, client, admin, contract_id)
    }

    fn hash(env: &Env, byte: u8) -> BytesN<32> {
        BytesN::from_array(env, &[byte; 32])
    }

    fn conflict_error() -> Error {
        Error::from_contract_error(ContractError::CommitmentHashConflict as u32)
    }

    fn not_revoked_error() -> Error {
        Error::from_contract_error(ContractError::IpNotRevoked as u32)
    }

    #[test]
    fn reinstate_restores_active_status() {
        let (env, client, _admin, _cid) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &hash(&env, 0x01), &0u32);
        client.revoke_ip(&id);
        assert!(client.get_ip(&id).revoked);

        client.reinstate_ip(&id, &String::from_str(&env, "revoked by mistake"));

        let record = client.get_ip(&id);
        assert!(!record.revoked);
        assert_eq!(record.owner, owner);
        assert_eq!(record.commitment_hash, hash(&env, 0x01));
    }

    #[test]
    fn reinstate_emits_reason_and_original_revocation_timestamp() {
        let (env, client, _admin, contract_id) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &hash(&env, 0x02), &0u32);

        env.ledger().with_mut(|l| l.timestamp = 5_000);
        client.revoke_ip(&id);

        env.ledger().with_mut(|l| l.timestamp = 9_000);
        let reason = String::from_str(&env, "dispute dismissed");
        client.reinstate_ip(&id, &reason);

        assert_eq!(
            env.events().all(),
            soroban_sdk::vec![
                &env,
                (
                    contract_id.clone(),
                    (symbol_short!("reinst"), owner.clone()).into_val(&env),
                    (id, reason.clone(), 5_000u64).into_val(&env),
                )
            ]
        );
    }

    #[test]
    fn reinstate_falls_back_to_audit_trail_for_legacy_revocations() {
        let (env, client, _admin, contract_id) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &hash(&env, 0x03), &0u32);

        env.ledger().with_mut(|l| l.timestamp = 4_000);
        client.revoke_ip(&id);

        // Simulate an IP revoked before RevokedAt was recorded.
        env.as_contract(&contract_id, || {
            env.storage().persistent().remove(&DataKey::RevokedAt(id));
        });

        env.ledger().with_mut(|l| l.timestamp = 8_000);
        let reason = String::from_str(&env, "legacy");
        client.reinstate_ip(&id, &reason);

        assert_eq!(
            env.events().all(),
            soroban_sdk::vec![
                &env,
                (
                    contract_id.clone(),
                    (symbol_short!("reinst"), owner.clone()).into_val(&env),
                    (id, reason.clone(), 4_000u64).into_val(&env),
                )
            ]
        );
    }

    #[test]
    fn reinstating_an_active_ip_is_rejected() {
        let (env, client, _admin, _cid) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &hash(&env, 0x04), &0u32);

        let res = client.try_reinstate_ip(&id, &String::from_str(&env, "not revoked"));
        assert_eq!(res, Err(Ok(not_revoked_error())));
    }

    #[test]
    fn repeated_reinstatement_is_rejected() {
        let (env, client, _admin, _cid) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &hash(&env, 0x05), &0u32);
        client.revoke_ip(&id);
        client.reinstate_ip(&id, &String::from_str(&env, "first"));

        let res = client.try_reinstate_ip(&id, &String::from_str(&env, "second"));
        assert_eq!(res, Err(Ok(not_revoked_error())));
        assert!(!client.get_ip(&id).revoked);
    }

    #[test]
    fn revoke_and_reinstate_cycle_records_each_revocation_time() {
        let (env, client, _admin, contract_id) = setup();
        let owner = Address::generate(&env);
        let id = client.commit_ip(&owner, &hash(&env, 0x06), &0u32);

        env.ledger().with_mut(|l| l.timestamp = 2_000);
        client.revoke_ip(&id);
        client.reinstate_ip(&id, &String::from_str(&env, "round one"));

        env.ledger().with_mut(|l| l.timestamp = 3_000);
        client.revoke_ip(&id);
        let reason = String::from_str(&env, "round two");
        client.reinstate_ip(&id, &reason);

        // Check events before any further call: `events().all()` reports the last invocation only.
        assert_eq!(
            env.events().all(),
            soroban_sdk::vec![
                &env,
                (
                    contract_id.clone(),
                    (symbol_short!("reinst"), owner.clone()).into_val(&env),
                    (id, reason.clone(), 3_000u64).into_val(&env),
                )
            ]
        );
        assert!(!client.get_ip(&id).revoked);
    }

    #[test]
    fn reinstate_is_rejected_when_another_active_ip_owns_the_hash() {
        let (env, client, _admin, contract_id) = setup();
        let owner = Address::generate(&env);
        let hash_h = hash(&env, 0x07);
        let a = client.commit_ip(&owner, &hash_h, &0u32);
        client.revoke_ip(&a);

        // Inject a second, active IP for the same owner and hash. Public entry
        // points cannot produce this state, so write the storage directly.
        let mut rec_b = client.get_ip(&a);
        env.as_contract(&contract_id, || {
            let b = 999u64;
            rec_b.ip_id = b;
            rec_b.revoked = false;
            env.storage()
                .persistent()
                .set(&DataKey::IpRecord(b), &rec_b);
            let mut ids = Vec::new(&env);
            ids.push_back(a);
            ids.push_back(b);
            env.storage()
                .persistent()
                .set(&DataKey::OwnerIps(owner.clone()), &ids);
        });

        let res = client.try_reinstate_ip(&a, &String::from_str(&env, "conflict"));
        assert_eq!(res, Err(Ok(conflict_error())));
        assert!(client.get_ip(&a).revoked);
    }

    #[test]
    fn reinstate_is_rejected_when_another_owner_holds_the_hash() {
        let (env, client, _admin, contract_id) = setup();
        let owner = Address::generate(&env);
        let other = Address::generate(&env);
        let hash_h = hash(&env, 0x08);
        let a = client.commit_ip(&owner, &hash_h, &0u32);
        client.revoke_ip(&a);

        env.as_contract(&contract_id, || {
            env.storage()
                .persistent()
                .set(&DataKey::CommitmentOwner(hash_h.clone()), &other);
        });

        let res = client.try_reinstate_ip(&a, &String::from_str(&env, "conflict"));
        assert_eq!(res, Err(Ok(conflict_error())));
    }

    #[test]
    fn non_admin_cannot_reinstate() {
        let (env, client, _admin, contract_id) = setup();
        let owner = Address::generate(&env);
        let attacker = Address::generate(&env);
        let id = client.commit_ip(&owner, &hash(&env, 0x09), &0u32);
        client.revoke_ip(&id);

        let reason = String::from_str(&env, "hostile");
        let args: Vec<Val> = (id, reason.clone()).into_val(&env);
        env.mock_auths(&[MockAuth {
            address: &attacker,
            invoke: &MockAuthInvoke {
                contract: &contract_id,
                fn_name: "reinstate_ip",
                args,
                sub_invokes: &[],
            },
        }]);

        assert!(client.try_reinstate_ip(&id, &reason).is_err());
        assert!(client.get_ip(&id).revoked);
    }
}
