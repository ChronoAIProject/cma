use cma_operation_runner::fenced_timeout::revive_active_plan::prepare_revive_active_plan;
use std::cell::RefCell;

#[test]
fn active_plan_keeps_first_refusal_and_exact_postimages() {
    let calls = RefCell::new(Vec::new());
    for (image, agents, lease, parent, expected, trace) in [
        (None, Err("agents"), None, Err("parent"), Err("conflict"), vec![]),
        (Some("image"), Err("agents"), None, Err("parent"), Err("agents"), vec!["agents"]),
        (Some("image"), Ok(20), None, Err("parent"), Err("conflict"), vec!["agents", "lease"]),
        (Some("image"), Ok(20), Some(30), Err("parent"), Err("parent"), vec!["agents", "lease", "parent"]),
        (Some("image"), Ok(20), Some(30), Ok((40, Some(5))), Ok((40, 20, (20, Some(5)))), vec!["agents", "lease", "parent", "events"]),
        (Some("image"), Ok(20), Some(30), Ok((40, None)), Ok((40, 20, (20, None))), vec!["agents", "lease", "parent", "events"]),
    ] {
        let plan = prepare_revive_active_plan(
            image,
            "conflict",
            |()| {
                calls.borrow_mut().push("agents");
                agents
            },
            |()| {
                calls.borrow_mut().push("lease");
                lease
            },
            |input| {
                assert_eq!(input, ("image", 30));
                calls.borrow_mut().push("parent");
                parent
            },
            |(changed, renewal)| {
                calls.borrow_mut().push("events");
                (*changed, renewal)
            },
        );
        assert_eq!(calls.take(), trace);
        assert_eq!(plan.map(|plan| (plan.parent, plan.agents, plan.events)), expected);
    }
}
