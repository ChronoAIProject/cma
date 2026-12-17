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
