//! #1509: paginated reads for the notary list.

#[cfg(test)]
mod notary_list_pagination_tests {
    use crate::{IpRegistry, IpRegistryClient, MAX_NOTARY_PAGE};
    use soroban_sdk::{testutils::Address as _, Address, Env, Vec};

    /// More notaries than one page holds, so paging is required to see them all.
    const NOTARY_COUNT: u32 = MAX_NOTARY_PAGE + 50;

    /// Register the contract and `NOTARY_COUNT` notaries in order.
    fn setup_with_notaries(env: &Env) -> (IpRegistryClient<'_>, Vec<Address>) {
        env.mock_all_auths();
        let contract_id = env.register(IpRegistry, ());
        let client = IpRegistryClient::new(env, &contract_id);

        let mut notaries = Vec::new(env);
        for _ in 0..NOTARY_COUNT {
            let notary = Address::generate(env);
            client.register_notary(&notary);
            notaries.push_back(notary);
        }
        (client, notaries)
    }

    #[test]
    fn test_pages_through_all_notaries() {
        let env = Env::default();
        let (client, notaries) = setup_with_notaries(&env);

        let page_size = MAX_NOTARY_PAGE;
        let mut start = 0u32;
        let mut collected = Vec::new(&env);
        loop {
            let page = client.list_notaries_page(&start, &page_size);
            for notary in page.iter() {
                collected.push_back(notary);
            }
            if page.len() < page_size {
                break;
            }
            start += page_size;
        }

        assert_eq!(collected.len(), NOTARY_COUNT);
        for i in 0..NOTARY_COUNT {
            assert_eq!(collected.get(i).unwrap(), notaries.get(i).unwrap());
        }
    }

    #[test]
    fn test_first_page_is_capped_when_more_notaries_exist() {
        let env = Env::default();
        let (client, notaries) = setup_with_notaries(&env);

        let page = client.list_notaries_page(&0, &(MAX_NOTARY_PAGE * 10));
        assert_eq!(page.len(), MAX_NOTARY_PAGE);
        assert_eq!(page.get(0).unwrap(), notaries.get(0).unwrap());
    }

    #[test]
    fn test_zero_limit_uses_cap() {
        let env = Env::default();
        let (client, _) = setup_with_notaries(&env);

        assert_eq!(client.list_notaries_page(&0, &0).len(), MAX_NOTARY_PAGE);
    }

    #[test]
    fn test_final_partial_page_and_past_end() {
        let env = Env::default();
        let (client, notaries) = setup_with_notaries(&env);

        let tail = client.list_notaries_page(&MAX_NOTARY_PAGE, &MAX_NOTARY_PAGE);
        assert_eq!(tail.len(), NOTARY_COUNT - MAX_NOTARY_PAGE);
        assert_eq!(tail.get(0).unwrap(), notaries.get(MAX_NOTARY_PAGE).unwrap());

        assert_eq!(client.list_notaries_page(&NOTARY_COUNT, &10).len(), 0);
    }

    #[test]
    fn test_page_on_empty_registry_is_empty() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register(IpRegistry, ());
        let client = IpRegistryClient::new(&env, &contract_id);

        assert_eq!(client.list_notaries_page(&0, &10).len(), 0);
    }
}
