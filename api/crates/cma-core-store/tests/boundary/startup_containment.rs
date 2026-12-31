use cma_core_store::sandbox_storage::startup_containment::hold_corrupt_reservation;
use layer2_core::sandbox::store::SandboxStoreError;

#[test]
fn only_a_damaged_reservation_is_held_and_reported() {
    let damaged = SandboxStoreError::Corrupt("bad reservation".into());
    let unavailable = SandboxStoreError::Unavailable("offline".into());
    for (containment, error, expected) in [
        (true, &damaged, true),
        (false, &damaged, false),
        (true, &unavailable, false),
        (true, &SandboxStoreError::Conflict, false),
    ] {
        let mut reports = 0;
        assert_eq!(
            hold_corrupt_reservation(containment, error, || reports += 1),
            expected
        );
        assert_eq!(reports, usize::from(expected));
    }
}
