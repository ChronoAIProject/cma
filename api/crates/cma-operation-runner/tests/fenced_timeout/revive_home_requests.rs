use cma_operation_runner::fenced_timeout::revive_home_requests::prepare_revive_home_requests;
use std::cell::RefCell;

#[test]
fn home_and_original_request_qualify_in_order() {
    let calls = RefCell::new(Vec::new());
    for (source, checked, rendered, expected) in [
        (Err("source"), Err("home"), Err("render"), vec![]),
        (Ok((10, 20, 30)), Err("home"), Err("render"), vec!["home"]),
        (Ok((10, 20, 30)), Ok(()), Err("render"), vec!["home", "render"]),
        (Ok((10, 20, 30)), Ok(()), Ok(50), vec!["home", "render", "successor"]),
    ] {
        let plan = prepare_revive_home_requests(
            source,
            9,
            |pair| {
                assert_eq!(pair, (20, 30));
                calls.borrow_mut().push("home");
                checked
            },
            |binding| {
                assert_eq!(binding, 10);
                calls.borrow_mut().push("render");
                rendered
            },
            |(previous, generation)| {
                assert_eq!((previous, generation), (50, 9));
                calls.borrow_mut().push("successor");
                (previous, 60)
            },
        );
        assert_eq!(calls.take(), expected);
        match plan {
            Err(error) => assert_eq!(Err(error), source.and(checked).and(rendered)),
            Ok(plan) => assert_eq!((plan.binding, plan.home, plan.previous, plan.successor),
                                   (10, 20, 50, 60)),
        }
    }
}
