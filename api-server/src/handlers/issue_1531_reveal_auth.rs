use super::*;

#[tokio::test]
async fn batch_reveal_rejects_unauthenticated_requests() {
    let request = BatchRevealCommitmentsRequest {
        commitments: vec![BatchRevealCommitment {
            ip_id: u64::MAX,
            secret: "00".repeat(32),
            blinding_factor: "11".repeat(32),
        }],
    };

    let result = batch_reveal_commitments(Json(request)).await;
    assert!(result.is_err(), "unsigned reveal requests must be rejected");
    assert_eq!(result.unwrap_err().0, StatusCode::UNAUTHORIZED);
}
