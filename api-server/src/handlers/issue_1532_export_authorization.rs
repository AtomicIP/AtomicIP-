use super::*;

#[tokio::test]
async fn export_rejects_unauthenticated_arbitrary_id_requests() {
    let result = export_commitments(Query(ExportCommitmentsParams {
        format: "json".to_string(),
        ip_ids: u64::MAX.to_string(),
    }))
    .await;

    assert!(result.is_err(), "unauthenticated exports must be rejected");
    assert_eq!(result.unwrap_err().0, StatusCode::UNAUTHORIZED);
}
