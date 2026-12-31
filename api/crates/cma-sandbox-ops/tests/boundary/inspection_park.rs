#[test]
fn inspection_parking_binds_the_exact_owner_and_runtime() {
    use cma_sandbox_ops::agent_worker::inspection_park_rules::*;

    let owner = || InspectionOwner {
        agent: "agent",
        member: "holder",
        epoch: 5,
        protocol: 2,
    };
    assert!(matches_inspection_refusal(
        owner(),
        owner(),
        "runtime",
        Some("runtime")
    ));
    assert!(!matches_inspection_refusal(
        InspectionOwner {
            epoch: 4,
            ..owner()
        },
        owner(),
        "runtime",
        Some("runtime"),
    ));
    assert!(!matches_inspection_refusal(
        owner(),
        owner(),
        "foreign",
        Some("runtime")
    ));
    assert!(!matches_inspection_refusal(
        owner(),
        owner(),
        "runtime",
        None
    ));
    assert!(!permits_start_inspection_park(true, true));
    assert!(permits_start_inspection_park(true, false));
    assert!(permits_start_inspection_park(false, true));
}
