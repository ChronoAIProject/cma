use cma_core_store::{
    restart_ready_custody::RestartReadyGuards, restart_ready_finish::restart_parents_hold,
};

#[test]
fn a_restart_finishes_only_on_its_parents_its_checkout_and_its_runtime() {
    for (parent, checkout, runtime, held) in [
        (true, true, true, true),
        (true, true, false, false),
        (true, false, true, false),
        (true, false, false, false),
    ] {
        let guards = RestartReadyGuards { parent, checkout };
        assert_eq!(restart_parents_hold(&guards, || runtime), held);
    }
    for checkout in [true, false] {
        let guards = RestartReadyGuards {
            parent: false,
            checkout,
        };
        assert!(!restart_parents_hold(&guards, || panic!(
            "the runtime was compared under another parent"
        )));
    }
}
