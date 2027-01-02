use super::*;

#[test]
fn a_writer_cohort_is_one_database_of_one_deployment() {
    assert_eq!(
        writer_cohort("fixture-deployment", "fixture_database"),
        "fixture-deployment/fixture_database"
    );
}

#[test]
fn only_a_lowercase_sha256_is_evidence() {
    assert_eq!(digest(&"ab".repeat(32)), Some([0xab; 32]));
    assert_eq!(digest(&"AB".repeat(32)), None);
    assert_eq!(digest(&"ab".repeat(31)), None);
    assert_eq!(digest(&format!("{}zz", "ab".repeat(31))), None);
}

#[test]
fn bson_qualification_projects_every_authority_in_order() {
    use super::super::drain_qualification::{
        DrainQualificationError as Refusal, TransactionDrainQualification as Qualification,
    };
    use mongodb::bson::doc;

    let digest = "01".repeat(32);
    let execution = "02".repeat(32);
    let sandbox = "03".repeat(32);
    let row = doc! {
        "_id": "current",
        "deployment_id": "fixture",
        "database": "account_store",
        "writer_cohort": "fixture/account_store",
        "evidence_sha256": &digest,
        "qualified_lifetime_secs": 60_i64,
        "finality_secs": 120_i64,
        "execution_erasure_sha256": &execution,
        "sandbox_claims_sha256": &sandbox,
    };
    let expected = Qualification::from_verified_limits([1; 32], 60, 120)
        .unwrap()
        .with_execution_erasure([2; 32])
        .unwrap()
        .with_sandbox_claims([3; 32])
        .unwrap();
    assert_eq!(
        read_record(row.clone(), "fixture", "account_store"),
        Ok((
            expected,
            Identity {
                writer_cohort: "fixture/account_store".into(),
                evidence_sha256: digest,
                qualified_lifetime_secs: 60,
                finality_secs: 120,
                execution_erasure_sha256: Some(execution),
                sandbox_claims_sha256: Some(sandbox),
            }
        ))
    );
    for (field, value) in [
        ("deployment_id", "foreign"),
        ("database", "other_store"),
        ("writer_cohort", "foreign/account_store"),
    ] {
        let mut wrong = row.clone();
        wrong.insert(field, value);
        assert_eq!(
            read_record(wrong, "fixture", "account_store"),
            Err(Refusal::Required)
        );
    }
    let mut absent = row.clone();
    absent.remove("execution_erasure_sha256");
    absent.remove("sandbox_claims_sha256");
    let (base, _) = read_record(absent, "fixture", "account_store").unwrap();
    assert!(!base.allows_execution_erasure() && !base.allows_sandbox_claims());
    let mut corrupt = row.clone();
    corrupt.insert("execution_erasure_sha256", "malformed");
    corrupt.insert("sandbox_claims_sha256", "00".repeat(32));
    assert_eq!(
        read_record(corrupt, "fixture", "account_store"),
        Err(Refusal::ExecutionEvidenceRequired)
    );
    let mut corrupt = row.clone();
    corrupt.insert("sandbox_claims_sha256", "00".repeat(32));
    assert_eq!(
        read_record(corrupt, "fixture", "account_store"),
        Err(Refusal::SandboxEvidenceRequired)
    );
    let mut invalid_limit = row;
    invalid_limit.insert("qualified_lifetime_secs", -1_i64);
    invalid_limit.insert("execution_erasure_sha256", "malformed");
    assert_eq!(
        read_record(invalid_limit, "fixture", "account_store"),
        Err(Refusal::Required)
    );
}
