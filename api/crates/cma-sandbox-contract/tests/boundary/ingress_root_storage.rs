use cma_sandbox_contract::ingress_budget::root_storage::Bootstrap;

#[test]
fn bootstrap_charges_each_layout_and_refuses_overflow() {
    assert_eq!(Bootstrap::checked(96, 48, 64).unwrap().bytes(), 208);
    assert_eq!(Bootstrap::checked(96, 48, 0).unwrap().bytes(), 144);
    assert_eq!(
        Bootstrap::checked(usize::MAX, 0, 0).unwrap().bytes(),
        usize::MAX
    );
    assert!(Bootstrap::checked(usize::MAX, 1, 0).is_none());
    assert!(Bootstrap::checked(usize::MAX - 1, 1, 1).is_none());
}
