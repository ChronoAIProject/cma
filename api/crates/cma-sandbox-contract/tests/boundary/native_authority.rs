#[test]
fn claim_identity_preserves_boundaries_and_order() {
    use cma_sandbox_contract::native_authority::{ClaimField::*, same_claim_fields};

    let fields = [Present, Count(2), Text("x"), Text("y"), Number(1)];
    assert!(same_claim_fields(&[], &[]));
    assert!(same_claim_fields(&fields, &fields));
    assert!(same_claim_fields(
        &[Absent, Flag(false), Signed(-1), Text("é")],
        &[Absent, Flag(false), Signed(-1), Text("é")]
    ));
    assert!(!same_claim_fields(&fields, &fields[..4]));
    assert!(!same_claim_fields(
        &fields,
        &[Present, Count(2), Text("y"), Text("x"), Number(1)]
    ));
    assert!(!same_claim_fields(&[Absent], &[Present, Count(0)]));
    assert!(!same_claim_fields(&[Absent, Present], &[Present, Absent]));
    assert!(!same_claim_fields(&[Count(0)], &[Count(1)]));
    assert!(!same_claim_fields(&[Number(2)], &[Number(3)]));
    assert!(!same_claim_fields(&[Text("443")], &[Signed(443)]));
    assert!(!same_claim_fields(&[Text("port")], &[Text("port ")]));
    assert!(!same_claim_fields(&[Signed(1)], &[Number(1)]));
    assert!(!same_claim_fields(&[Flag(false)], &[Flag(true)]));
}
