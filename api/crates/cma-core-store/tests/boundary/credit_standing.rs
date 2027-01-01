use cma_core_store::credit_standing::rules::{admission_read, AdmissionRead};

#[test]
fn only_an_installed_service_needs_preflight() {
    assert_eq!(
        admission_read(None::<u64>, None::<u8>),
        AdmissionRead::Allowed
    );
    assert_eq!(admission_read(None::<u64>, Some(2)), AdmissionRead::Allowed);
    assert_eq!(
        admission_read(Some(7), None::<u8>),
        AdmissionRead::Unavailable
    );
    assert_eq!(admission_read(Some(7), Some(2)), AdmissionRead::Check(7, 2));
}
