use super::*;
use layer2_core::SubjectId;

#[test]
fn completed_claim_document_matches_operation_store_schema() {
    let claim = OperationClaim::new(
        SubjectId::new("user-a"),
        "agent:input:agt_1",
        "idem-1",
        [0xAB; 32],
        SystemTime::now() + Duration::from_secs(120),
        Duration::from_secs(86_400),
    );
    let outcome = br#"{"status":202,"headers":[],"body":[]}"#.to_vec();
    let doc = completed_claim_document(&claim, outcome.clone()).unwrap();
    let id = doc.get_document("_id").unwrap();
    let keys: Vec<&str> = id.keys().map(String::as_str).collect();
    assert_eq!(keys, ["subject", "operation", "key"]);
    assert_eq!(id.get_str("subject").unwrap(), "user-a");
    assert_eq!(id.get_str("operation").unwrap(), "agent:input:agt_1");
    assert_eq!(id.get_str("key").unwrap(), "idem-1");
    assert_eq!(
        doc.get_i64("document_schema_version").unwrap(),
        DOCUMENT_SCHEMA_VERSION
    );
    assert_eq!(doc.get_str("claim_id").unwrap(), claim.claim_id());
    assert_eq!(doc.get_binary_generic("fingerprint").unwrap(), &[0xAB; 32]);
    assert_eq!(
        doc.get_binary_generic("outcome").unwrap(),
        outcome.as_slice()
    );
    assert!(!doc.get_bool("recovery_required").unwrap());
    assert!(doc.get_datetime("lease_expires_at").is_ok());
    assert!(doc.get_datetime("expires_at").is_ok());
}
