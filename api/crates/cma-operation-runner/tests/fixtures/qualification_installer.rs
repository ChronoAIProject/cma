//! The ordinary Runner must reject the renewal installer with E0599.
//! The same caller is compiled with the qualification feature enabled.

use cma_operation_runner::agent_ownership::OwnershipCoordinator;

fn main() {
    let _ = OwnershipCoordinator::attach_qualification_renewal;
}
