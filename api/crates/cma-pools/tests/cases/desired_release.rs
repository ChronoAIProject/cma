use cma_pools::{
    desired_release::{desired_release_plan, inventory_capacity, DesiredReleasePlan},
    selection::effective_replicas,
    warm_pool::WarmPoolLane,
};

#[test]
fn desired_release_keeps_exact_images_and_capacity_precedence() {
    use DesiredReleasePlan::{EmptyImage, Present, Unconfigured};
    let agent = (250, 2_048);
    let machine = (500, 4_096);

    assert!(matches!(
        desired_release_plan(WarmPoolLane::Agent, "agent-image".into(), Some("machine-image".into()), &agent, Some(&machine)),
        Present { image, defaults } if image == "agent-image" && *defaults == (250, 2_048)
    ));
    assert!(matches!(
        desired_release_plan(WarmPoolLane::Machine, "agent-image".into(), Some("machine-image".into()), &agent, Some(&machine)),
        Present { image, defaults } if image == "machine-image" && *defaults == (500, 4_096)
    ));
    assert!(matches!(
        desired_release_plan(WarmPoolLane::Machine, "agent-image".into(), None, &agent, Some(&machine)),
        Unconfigured
    ));
    assert!(matches!(
        desired_release_plan(WarmPoolLane::Machine, "agent-image".into(), Some(String::new()), &agent, None),
        Unconfigured
    ));
    assert!(matches!(
        desired_release_plan(WarmPoolLane::Machine, "agent-image".into(), Some(String::new()), &agent, Some(&machine)),
        EmptyImage
    ));
    assert!(matches!(
        desired_release_plan(WarmPoolLane::Agent, String::new(), Some("machine-image".into()), &agent, Some(&machine)),
        EmptyImage
    ));
    assert!(matches!(
        desired_release_plan(WarmPoolLane::Agent, " ".into(), None, &agent, None),
        Present { image, defaults } if image == " " && *defaults == (250, 2_048)
    ));
    assert_eq!(inventory_capacity(Some((0, 0)), agent), (0, 0));
    assert_eq!(inventory_capacity(None, machine), (500, 4_096));
    assert_eq!(effective_replicas(1_010, None), 1_000);
    assert_eq!(effective_replicas(0, None), 0);
}
