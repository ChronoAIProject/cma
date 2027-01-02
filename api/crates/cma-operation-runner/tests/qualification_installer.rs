//! The ordinary Runner must reject the renewal installer with E0599.
//! The same caller is compiled with the qualification feature enabled.

#[cfg(feature = "qualification-hooks")]
#[test]
fn the_qualification_build_exports_its_installer() {
    use cma_operation_runner::agent_ownership::OwnershipCoordinator;
    let _ = OwnershipCoordinator::attach_qualification_renewal;
}
