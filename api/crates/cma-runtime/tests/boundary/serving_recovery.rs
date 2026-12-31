use cma_runtime::decisions::Phase;
use cma_runtime::serving_recovery::*;

#[test]
fn installation_phase_preserves_retained_readiness_and_inherited_refusal() {
    use ObservedInstallation::{Absent, Completed, Inherited, Terminal};

    assert_eq!(
        observed_installation_phase(Completed, None),
        Some(Phase::Installed)
    );
    assert_eq!(observed_installation_phase(Completed, Some(false)), None);
    assert_eq!(observed_installation_phase(Inherited, None), None);
    assert_eq!(
        observed_installation_phase(Inherited, Some(true)),
        Some(Phase::Installed)
    );
    assert_eq!(
        observed_installation_phase(Absent, Some(true)),
        Some(Phase::Provisioned)
    );
    assert_eq!(
        observed_installation_phase(Terminal, Some(false)),
        Some(Phase::Provisioned)
    );
}

#[test]
fn shared_read_allows_list_and_only_bound_read() {
    let protected = vec!["state".to_string()];
    let list = shared_read_request(FileReadRequest::List {
        path: "file",
        protected: &protected,
    })
    .unwrap();
    assert_eq!(list.path, "file");
    assert_eq!(list.protected, protected.as_slice());
    assert!(shared_read_request(FileReadRequest::Read {
        bound: true,
        path: "file",
        protected: &protected
    })
    .is_some());
    assert!(shared_read_request(FileReadRequest::Read {
        bound: false,
        path: "file",
        protected: &protected
    })
    .is_none());
    assert!(shared_read_request(FileReadRequest::Other).is_none());
}

#[test]
fn shared_file_execution_requires_all_observations_in_order() {
    use HomeReadStep::*;

    let initial = HomeReadEvidence {
        installation_ready: true,
        journal_absent: None,
        conflicting_bindings: None,
        unbound_conflicts: None,
    };
    let journal = HomeReadEvidence {
        journal_absent: Some(true),
        ..initial
    };
    let bound = HomeReadEvidence {
        conflicting_bindings: Some(0),
        ..journal
    };
    let done = HomeReadEvidence {
        unbound_conflicts: Some(0),
        ..bound
    };
    for (evidence, expected) in [
        (initial, InspectJournal),
        (
            HomeReadEvidence {
                installation_ready: false,
                ..done
            },
            Exclusive,
        ),
        (journal, InspectBindings),
        (
            HomeReadEvidence {
                journal_absent: Some(false),
                ..done
            },
            Exclusive,
        ),
        (bound, InspectUnbound),
        (
            HomeReadEvidence {
                conflicting_bindings: Some(1),
                ..done
            },
            Exclusive,
        ),
        (done, Shared),
        (
            HomeReadEvidence {
                unbound_conflicts: Some(1),
                ..done
            },
            Exclusive,
        ),
        (
            HomeReadEvidence {
                journal_absent: None,
                ..done
            },
            InspectJournal,
        ),
        (
            HomeReadEvidence {
                conflicting_bindings: None,
                ..done
            },
            InspectBindings,
        ),
    ] {
        assert_eq!(shared_file_execution_step(evidence), expected);
    }
}
