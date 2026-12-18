/// Tests for supported-token removal (#1520, #1521).
#[cfg(test)]
mod supported_token_tests {
    use ip_registry::IpRegistry;
    use soroban_sdk::{testutils::Address as _, Address, Env};

    use crate::multi_currency::SupportedToken;
    use crate::{AtomicSwap, AtomicSwapClient, ContractError};

    /// Initializes the contract with the deployer as admin and enables the
    /// default multi-currency configuration (XLM default; USDC, EURC enabled).
    fn setup(env: &Env) -> (AtomicSwapClient<'_>, Address) {
        env.mock_all_auths();
        let registry_id = env.register(IpRegistry, ());
        let contract_id = env.register(AtomicSwap, ());
        let client = AtomicSwapClient::new(env, &contract_id);
        let admin = Address::generate(env);
        client.initialize(&admin, &registry_id);
        // `initialize` stores the admin in persistent storage, while `require_admin`
        // reads instance storage; `set_admin` writes the instance key the admin checks use.
        client.set_admin(&admin);
        client.initialize_multi_currency(&admin);
        (client, admin)
    }

    /// #1520: removing a non-default token must not report success while the
    /// token stays supported. The call is refused with an explicit error.
    #[test]
    fn test_remove_non_default_token_is_refused_explicitly() {
        let env = Env::default();
        let (client, admin) = setup(&env);

        let err = client
            .try_remove_supported_token(&admin, &SupportedToken::USDC)
            .unwrap_err()
            .unwrap();

        assert_eq!(err, ContractError::TokenRemovalUnsupported);
    }

    /// #1520: a refused removal leaves the token enabled and listed, so swaps
    /// can still be initiated with it and monitors see the real state.
    #[test]
    fn test_refused_removal_keeps_token_supported() {
        let env = Env::default();
        let (client, admin) = setup(&env);

        let _ = client.try_remove_supported_token(&admin, &SupportedToken::EURC);

        assert!(client.is_token_supported(&SupportedToken::EURC));
        assert!(client
            .get_supported_tokens()
            .contains(SupportedToken::EURC));
    }

    /// #1521: removing the default token reports a dedicated error, not an
    /// upgrade error, so monitors can tell it apart from an authorization failure.
    #[test]
    fn test_remove_default_token_returns_dedicated_error() {
        let env = Env::default();
        let (client, admin) = setup(&env);

        let err = client
            .try_remove_supported_token(&admin, &SupportedToken::XLM)
            .unwrap_err()
            .unwrap();

        assert_eq!(err, ContractError::CannotRemoveDefaultToken);
        assert!(client.is_token_supported(&SupportedToken::XLM));
    }
}
