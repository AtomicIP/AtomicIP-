/// #1503: Per-caller quota and auth tests for `register_category_path`.
#[cfg(test)]
mod category_quota_tests {
    use soroban_sdk::{
        testutils::{Address as _, MockAuth, MockAuthInvoke},
        Address, Bytes, Env, IntoVal,
    };

    use crate::{
        ContractError, IpRegistry, IpRegistryClient, DEFAULT_CATEGORY_QUOTA, MAX_CATEGORY_DEPTH,
    };

    /// Registry with mocked auth and an initialized admin.
    fn client(e: &Env) -> IpRegistryClient<'_> {
        e.mock_all_auths();
        let id = e.register(IpRegistry, ());
        let c = IpRegistryClient::new(e, &id);
        c.initialize(&Address::generate(e));
        c
    }

    /// A path with `segments` segments. The first byte is `tag`, so each tag gives a distinct hash.
    fn path(e: &Env, tag: u8, segments: u32) -> Bytes {
        let mut buf = [0u8; 64];
        let mut len = 0usize;
        for i in 0..segments {
            if i > 0 {
                buf[len] = b'/';
                len += 1;
            }
            buf[len] = if i == 0 { b'a' + tag } else { b'x' };
            len += 1;
        }
        Bytes::from_slice(e, &buf[..len])
    }

    #[test]
    fn default_quota_is_applied_when_admin_has_not_set_one() {
        let e = Env::default();
        let c = client(&e);
        assert_eq!(c.get_category_quota(), DEFAULT_CATEGORY_QUOTA);
        assert_eq!(c.get_category_count(&Address::generate(&e)), 0);
    }

    #[test]
    fn caller_cannot_register_more_new_paths_than_quota() {
        let e = Env::default();
        let c = client(&e);
        let caller = Address::generate(&e);
        e.mock_all_auths();
        c.set_category_quota(&2);

        c.register_category_path(&caller, &path(&e, 0, 2));
        c.register_category_path(&caller, &path(&e, 1, 2));
        assert_eq!(c.get_category_count(&caller), 2);

        assert!(c
            .try_register_category_path(&caller, &path(&e, 2, 2))
            .is_err());
        assert_eq!(c.get_category_count(&caller), 2);
    }

    #[test]
    fn quota_is_tracked_per_caller() {
        let e = Env::default();
        let c = client(&e);
        e.mock_all_auths();
        c.set_category_quota(&1);

        let a = Address::generate(&e);
        let b = Address::generate(&e);
        c.register_category_path(&a, &path(&e, 0, 1));
        c.register_category_path(&b, &path(&e, 1, 1));

        assert_eq!(c.get_category_count(&a), 1);
        assert_eq!(c.get_category_count(&b), 1);
        assert!(c.try_register_category_path(&a, &path(&e, 2, 1)).is_err());
        assert!(c.try_register_category_path(&b, &path(&e, 3, 1)).is_err());
    }

    #[test]
    fn re_registering_an_existing_path_does_not_use_quota() {
        let e = Env::default();
        let c = client(&e);
        e.mock_all_auths();
        c.set_category_quota(&1);
        let caller = Address::generate(&e);
        let p = path(&e, 0, 3);

        let first = c.register_category_path(&caller, &p);
        let again = c.register_category_path(&caller, &p);
        assert_eq!(first, again);
        assert_eq!(c.get_category_count(&caller), 1);

        // The quota is still full for new paths.
        assert!(c
            .try_register_category_path(&caller, &path(&e, 1, 3))
            .is_err());
    }

    #[test]
    fn lowering_quota_keeps_existing_paths_and_blocks_new_ones() {
        let e = Env::default();
        let c = client(&e);
        e.mock_all_auths();
        let caller = Address::generate(&e);
        let kept = path(&e, 0, 1);
        c.register_category_path(&caller, &kept);
        c.register_category_path(&caller, &path(&e, 1, 1));
        c.register_category_path(&caller, &path(&e, 2, 1));

        c.set_category_quota(&1);

        assert_eq!(c.get_category_count(&caller), 3);
        // Existing path still resolves and still validates.
        let hash = c.register_category_path(&caller, &kept);
        c.validate_category(&hash);
        assert!(c
            .try_register_category_path(&caller, &path(&e, 3, 1))
            .is_err());
    }

    #[test]
    fn zero_quota_blocks_all_new_paths() {
        let e = Env::default();
        let c = client(&e);
        e.mock_all_auths();
        c.set_category_quota(&0);

        let caller = Address::generate(&e);
        assert!(c
            .try_register_category_path(&caller, &path(&e, 0, 1))
            .is_err());
        assert_eq!(c.get_category_count(&caller), 0);
    }

    #[test]
    fn registration_requires_caller_authorization() {
        // No auth mocks: the caller has not authorized the call, so it must fail.
        let e = Env::default();
        let id = e.register(IpRegistry, ());
        let c = IpRegistryClient::new(&e, &id);
        let caller = Address::generate(&e);

        assert!(c
            .try_register_category_path(&caller, &path(&e, 0, 1))
            .is_err());
        assert_eq!(c.get_category_count(&caller), 0);
    }

    #[test]
    fn depth_error_takes_precedence_and_does_not_consume_quota() {
        let e = Env::default();
        let c = client(&e);
        e.mock_all_auths();
        c.set_category_quota(&2);
        let caller = Address::generate(&e);

        c.register_category_path(&caller, &path(&e, 0, 3));

        // One segment past the maximum depth is rejected, and quota is untouched.
        let too_deep = path(&e, 1, MAX_CATEGORY_DEPTH + 1);
        let err = c
            .try_register_category_path(&caller, &too_deep)
            .unwrap_err()
            .unwrap();
        assert_eq!(
            err,
            soroban_sdk::Error::from_contract_error(ContractError::InvalidCategoryDepth as u32)
        );
        assert_eq!(c.get_category_count(&caller), 1);

        // A path at exactly the maximum depth is allowed and uses the second slot.
        c.register_category_path(&caller, &path(&e, 2, MAX_CATEGORY_DEPTH));
        assert_eq!(c.get_category_count(&caller), 2);

        // With the quota full, a deep path is still reported as a depth error.
        let err = c
            .try_register_category_path(&caller, &path(&e, 3, MAX_CATEGORY_DEPTH + 1))
            .unwrap_err()
            .unwrap();
        assert_eq!(
            err,
            soroban_sdk::Error::from_contract_error(ContractError::InvalidCategoryDepth as u32)
        );
        // A valid new path is now refused by the quota.
        let err = c
            .try_register_category_path(&caller, &path(&e, 4, 1))
            .unwrap_err()
            .unwrap();
        assert_eq!(
            err,
            soroban_sdk::Error::from_contract_error(ContractError::CategoryQuotaExceeded as u32)
        );
    }

    #[test]
    fn only_admin_can_set_quota() {
        let e = Env::default();
        let admin = Address::generate(&e);
        let id = e.register(IpRegistry, ());
        let c = IpRegistryClient::new(&e, &id);

        // Initialize with the admin's auth only.
        e.mock_auths(&[MockAuth {
            address: &admin,
            invoke: &MockAuthInvoke {
                contract: &id,
                fn_name: "initialize",
                args: (admin.clone(),).into_val(&e),
                sub_invokes: &[],
            },
        }]);
        c.initialize(&admin);

        // No auth for set_category_quota: rejected.
        e.mock_auths(&[]);
        assert!(c.try_set_category_quota(&5).is_err());
        assert_eq!(c.get_category_quota(), DEFAULT_CATEGORY_QUOTA);

        // The admin's auth for set_category_quota: accepted.
        e.mock_auths(&[MockAuth {
            address: &admin,
            invoke: &MockAuthInvoke {
                contract: &id,
                fn_name: "set_category_quota",
                args: (5u32,).into_val(&e),
                sub_invokes: &[],
            },
        }]);
        c.set_category_quota(&5);
        assert_eq!(c.get_category_quota(), 5);
    }
}
