use super::*;

#[tokio::test]
async fn similar_search_rejects_unauthenticated_id_disclosure() {
    let result = find_similar_commitments(Query(SimilarCommitmentsParams {
        commitment_hash: "00".repeat(32),
        max_distance: 256,
        limit: 100,
    }))
    .await;

    assert!(result.is_err(), "unauthenticated similarity queries must be rejected");
    assert_eq!(result.unwrap_err().0, StatusCode::UNAUTHORIZED);
}
