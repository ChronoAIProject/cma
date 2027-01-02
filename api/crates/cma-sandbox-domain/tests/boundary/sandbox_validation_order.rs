use std::cell::RefCell;

use cma_sandbox_domain::sandbox_validation_order::{
    sandbox_validation_order, SandboxValidationStage::*,
};

#[test]
fn sandbox_validation_stops_at_its_first_exact_error() {
    let all = [
        Header,
        RetirementRecovery,
        CredentialAndWork,
        ServiceAccess,
        Lifecycle,
        RuntimeGeneration,
        CheckpointCapture,
        Tail,
    ];
    for stop in all {
        let called = RefCell::new(Vec::new());
        let checked = sandbox_validation_order(|stage| {
            called.borrow_mut().push(stage);
            if stage == Tail {
                return Err("tail");
            }
            if stage == stop {
                return Err("earliest");
            }
            Ok(())
        });
        let stop_index = all.iter().position(|stage| *stage == stop).unwrap();
        assert_eq!(called.into_inner(), all[..=stop_index]);
        assert_eq!(checked, Err(if stop == Tail { "tail" } else { "earliest" }));
    }
    let called = RefCell::new(Vec::new());
    assert_eq!(
        sandbox_validation_order::<()>(|stage| {
            called.borrow_mut().push(stage);
            Ok(())
        }),
        Ok(())
    );
    assert_eq!(called.into_inner(), all);
}
