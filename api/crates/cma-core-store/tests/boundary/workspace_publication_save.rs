use cma_core_store::workspace_publication_save::rules::{save_retry_stage, SaveRetryFacts};

#[test]
fn save_retry_distinguishes_pin_save_and_unobserved_paths() {
    let facts = || SaveRetryFacts {
        retry_enabled: true,
        renews_ordinary_work: true,
        creates_workspace: true,
        has_prepare_recovery: false,
        current_status: "preparing",
        target_status: "preparing",
        current_is_initial: true,
        target_is_initial: true,
        current_execution: false,
        target_execution: true,
    };
    assert_eq!(save_retry_stage(facts()), Some("pre_effect_pin"));
    for data in [
        SaveRetryFacts {
            target_status: "ready",
            ..facts()
        },
        SaveRetryFacts {
            target_is_initial: false,
            ..facts()
        },
        SaveRetryFacts {
            current_execution: true,
            ..facts()
        },
        SaveRetryFacts {
            target_execution: false,
            ..facts()
        },
    ] {
        assert_eq!(save_retry_stage(data), Some("workspace_save"));
    }
    for data in [
        SaveRetryFacts {
            retry_enabled: false,
            ..facts()
        },
        SaveRetryFacts {
            renews_ordinary_work: false,
            ..facts()
        },
        SaveRetryFacts {
            creates_workspace: false,
            ..facts()
        },
        SaveRetryFacts {
            has_prepare_recovery: true,
            ..facts()
        },
    ] {
        assert_eq!(save_retry_stage(data), None);
    }
}
