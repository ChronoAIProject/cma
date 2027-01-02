use cma_operation_runner::fenced_timeout::create_workspace_prepared::*;
use cma_operation_runner::workspace::Command;

#[test]
fn prepared_discovery_accepts_only_the_first_unrecovered_profile_slot() {
    assert!(prepared_transfer_open(Some(0), false));
    assert!(!prepared_transfer_open(Some(1), false));
    assert!(!prepared_transfer_open(Some(0), true));
    assert!(!prepared_transfer_open(None, false));
}

#[test]
fn prepared_discovery_falls_through_only_on_absence() {
    assert!(matches!(
        prepared_transfer_read::<u64, u64>(Ok(None)),
        PreparedRead::Ordinary
    ));
    assert!(matches!(
        prepared_transfer_read::<u64, u64>(Ok(Some(7))),
        PreparedRead::Continue(7)
    ));
    assert!(matches!(
        prepared_transfer_read::<u64, u64>(Err(11)),
        PreparedRead::Error(11)
    ));
}

#[test]
fn prepared_completion_can_settle_a_retry_without_an_ordinary_send() {
    assert_eq!(prepared_transfer_settlement::<u64>(Ok(())), Ok(true));
    assert_eq!(prepared_transfer_settlement::<u64>(Err(13)), Err(13));
}

#[test]
fn prepared_inspection_error_wins_over_missing_execution() {
    assert!(matches!(
        prepared_completion_open::<u64, u64>(Err(9), None),
        PreparedCompletionOpening::RetryInspection(9)
    ));
    assert!(matches!(
        prepared_completion_open::<u64, u64>(Ok(()), None),
        PreparedCompletionOpening::MissingExecution
    ));
    assert!(matches!(
        prepared_completion_open::<u64, u64>(Ok(()), Some(12)),
        PreparedCompletionOpening::Validate(12)
    ));
}

#[test]
fn prepared_runtime_checks_identity_before_process_and_readiness() {
    use PreparedInspectionAction::*;
    let binding = PreparedBinding {
        runtime: "runtime",
        generation: Some(7),
        boot: Some("boot"),
    };
    let observed = PreparedRuntime {
        handle: "runtime",
        sandbox: "sandbox",
        generation: 7,
        running: true,
    };
    let ready = PreparedStatus {
        installation_ready: true,
        credential_ready: true,
        restore_pending: false,
    };
    let not_ready = PreparedStatus {
        credential_ready: false,
        ..ready
    };
    let check = |binding, observed, status, process| {
        prepared_inspection_action("sandbox", binding, observed, status, process)
    };
    assert_eq!(
        check(None, observed, None, PreparedProcess::Invalid),
        MissingBinding
    );
    assert_eq!(
        check(Some(binding), observed, None, PreparedProcess::Invalid),
        MissingStatus
    );
    for wrong in [
        PreparedRuntime {
            handle: "other",
            ..observed
        },
        PreparedRuntime {
            sandbox: "foreign",
            ..observed
        },
        PreparedRuntime {
            generation: 8,
            ..observed
        },
        PreparedRuntime {
            running: false,
            ..observed
        },
    ] {
        assert_eq!(
            check(Some(binding), wrong, Some(ready), PreparedProcess::Invalid),
            Unavailable
        );
    }
    assert_eq!(
        check(
            Some(PreparedBinding {
                boot: None,
                ..binding
            }),
            observed,
            Some(ready),
            PreparedProcess::Invalid
        ),
        Unavailable
    );
    assert_eq!(
        check(
            Some(binding),
            observed,
            Some(ready),
            PreparedProcess::Unread
        ),
        CheckProcess
    );
    assert_eq!(
        check(
            Some(binding),
            observed,
            Some(not_ready),
            PreparedProcess::Invalid
        ),
        InvalidIdentity
    );
    assert_eq!(
        check(
            Some(binding),
            observed,
            Some(ready),
            PreparedProcess::Foreign
        ),
        Unavailable
    );
    assert_eq!(
        check(Some(binding), observed, Some(ready), PreparedProcess::Same),
        Ready
    );
    for status in [
        not_ready,
        PreparedStatus {
            installation_ready: false,
            ..ready
        },
        PreparedStatus {
            restore_pending: true,
            ..ready
        },
    ] {
        assert_eq!(
            check(Some(binding), observed, Some(status), PreparedProcess::Same),
            Unavailable
        );
    }
}

const IDENTITY: PreparedStepIdentity<'static> = PreparedStepIdentity {
    operation: "prepare",
    request_digest: "digest",
    workspace: "workspace",
};
const COMMIT: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const DIGEST: &str = "ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789";
const DIRECTORY: PreparedDirectoryRequest<'static> = PreparedDirectoryRequest {
    identity: IDENTITY,
    name: "project",
    source: PreparedSource::Other,
};
const DIRECTORY_RECEIPT: PreparedDirectoryReceipt<'static> = PreparedDirectoryReceipt {
    identity: IDENTITY,
    name: "project",
    path: "path",
    resolved_commit: COMMIT,
    source_commit: None,
};

#[test]
fn prepared_directory_receipt_binds_source_and_request() {
    assert!(prepared_directory_receipt_matches(
        DIRECTORY,
        DIRECTORY_RECEIPT,
        "path"
    ));
    for observed in [
        PreparedDirectoryReceipt {
            identity: PreparedStepIdentity {
                workspace: "other",
                ..IDENTITY
            },
            ..DIRECTORY_RECEIPT
        },
        PreparedDirectoryReceipt {
            identity: PreparedStepIdentity {
                operation: "other",
                ..IDENTITY
            },
            ..DIRECTORY_RECEIPT
        },
        PreparedDirectoryReceipt {
            identity: PreparedStepIdentity {
                request_digest: "other",
                ..IDENTITY
            },
            ..DIRECTORY_RECEIPT
        },
        PreparedDirectoryReceipt {
            name: "other",
            ..DIRECTORY_RECEIPT
        },
        PreparedDirectoryReceipt {
            path: "other",
            ..DIRECTORY_RECEIPT
        },
        PreparedDirectoryReceipt {
            resolved_commit: "invalid",
            ..DIRECTORY_RECEIPT
        },
        PreparedDirectoryReceipt {
            source_commit: Some(COMMIT),
            ..DIRECTORY_RECEIPT
        },
    ] {
        assert!(!prepared_directory_receipt_matches(
            DIRECTORY, observed, "path"
        ));
    }
    let snapshot = PreparedDirectoryRequest {
        source: PreparedSource::Snapshot {
            reference: Some(COMMIT),
            connected: true,
        },
        ..DIRECTORY
    };
    let resolved = PreparedDirectoryReceipt {
        source_commit: Some(COMMIT),
        ..DIRECTORY_RECEIPT
    };
    assert!(prepared_directory_receipt_matches(
        snapshot, resolved, "path"
    ));
    let different_case = PreparedDirectoryReceipt {
        source_commit: Some("AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
        ..resolved
    };
    assert!(!prepared_directory_receipt_matches(
        snapshot,
        different_case,
        "path"
    ));
    assert!(prepared_directory_receipt_matches(
        PreparedDirectoryRequest {
            source: PreparedSource::Snapshot {
                reference: None,
                connected: false
            },
            ..DIRECTORY
        },
        different_case,
        "path"
    ));
    let public = PreparedDirectoryRequest {
        source: PreparedSource::PublicSnapshot { commit: COMMIT },
        ..DIRECTORY
    };
    assert!(prepared_directory_receipt_matches(public, resolved, "path"));
    assert!(!prepared_directory_receipt_matches(
        public,
        different_case,
        "path"
    ));
}

#[test]
fn prepared_setup_receipt_binds_every_ordered_command() {
    let setup = PreparedSetupRequest {
        identity: IDENTITY,
        command_count: 1,
    };
    let command = Command {
        index: 0,
        exit_code: 0,
        stdout_sha256: DIGEST,
        stderr_sha256: DIGEST,
    };
    let commands = [command];
    let receipt = PreparedSetupReceipt {
        identity: IDENTITY,
        commands: &commands,
    };
    assert!(prepared_setup_receipt_matches(setup, receipt));
    assert!(!prepared_setup_receipt_matches(
        PreparedSetupRequest {
            command_count: 0,
            ..setup
        },
        receipt
    ));
    assert!(!prepared_setup_receipt_matches(
        setup,
        PreparedSetupReceipt {
            identity: PreparedStepIdentity {
                request_digest: "other",
                ..IDENTITY
            },
            ..receipt
        }
    ));
    let two = PreparedSetupRequest {
        command_count: 2,
        ..setup
    };
    let correct = [
        command,
        Command {
            index: 1,
            ..command
        },
    ];
    let wrong_late = [
        command,
        Command {
            index: 2,
            ..command
        },
    ];
    assert!(prepared_setup_receipt_matches(
        two,
        PreparedSetupReceipt {
            identity: IDENTITY,
            commands: &correct
        }
    ));
    assert!(!prepared_setup_receipt_matches(
        two,
        PreparedSetupReceipt {
            identity: IDENTITY,
            commands: &wrong_late
        }
    ));
    for wrong in [
        Command {
            index: 1,
            ..command
        },
        Command {
            exit_code: 1,
            ..command
        },
        Command {
            stdout_sha256: "wrong",
            ..command
        },
        Command {
            stderr_sha256: "wrong",
            ..command
        },
    ] {
        assert!(!prepared_setup_receipt_matches(
            setup,
            PreparedSetupReceipt {
                commands: &[wrong],
                ..receipt
            }
        ));
    }
}

#[test]
fn prepared_transfer_requires_both_exact_empty_workspace_receipts() {
    let identity = PreparedStepIdentity {
        operation: "setup",
        ..IDENTITY
    };
    let setup = PreparedSetupRequest {
        identity,
        command_count: 0,
    };
    let receipt = PreparedSetupReceipt {
        identity,
        commands: &[],
    };
    assert!(prepared_completion_receipts_match(
        true,
        0,
        "path",
        DIRECTORY,
        DIRECTORY_RECEIPT,
        setup,
        receipt
    ));
    assert!(!prepared_completion_receipts_match(
        false,
        0,
        "path",
        DIRECTORY,
        DIRECTORY_RECEIPT,
        setup,
        receipt
    ));
    assert!(!prepared_completion_receipts_match(
        true,
        1,
        "path",
        DIRECTORY,
        DIRECTORY_RECEIPT,
        setup,
        receipt
    ));
    assert!(!prepared_completion_receipts_match(
        true,
        0,
        "path",
        DIRECTORY,
        DIRECTORY_RECEIPT,
        setup,
        PreparedSetupReceipt {
            identity: IDENTITY,
            ..receipt
        }
    ));
}

#[tokio::test]
async fn prepared_transfer_records_read_completion_order() {
    use std::sync::Mutex;

    struct Port {
        calls: Mutex<Vec<&'static str>>,
        parent: Result<Option<u64>, &'static str>,
        receipt: Result<Option<u64>, &'static str>,
        settlement: Result<(), &'static str>,
    }

    impl PreparedTransferPort for Port {
        type Parent = u64;
        type Completion = u64;
        type Error = &'static str;

        async fn read_parent(&self) -> Result<Option<u64>, Self::Error> {
            self.calls.lock().unwrap().push("parent");
            self.parent
        }

        async fn read_completion(&self, parent: &u64) -> Result<Option<u64>, Self::Error> {
            assert_eq!(*parent, 7);
            self.calls.lock().unwrap().push("receipt");
            self.receipt
        }

        async fn complete(&self, parent: &u64, completion: u64) -> Result<(), Self::Error> {
            assert_eq!((*parent, completion), (7, 11));
            self.calls.lock().unwrap().push("complete");
            self.settlement
        }
    }

    for (slot, recovery, parent, receipt, settlement, expected, calls) in [
        (
            None,
            false,
            Ok(Some(7)),
            Ok(Some(11)),
            Ok(()),
            Ok(false),
            vec![],
        ),
        (
            Some(0),
            true,
            Ok(Some(7)),
            Ok(Some(11)),
            Ok(()),
            Ok(false),
            vec![],
        ),
        (
            Some(0),
            false,
            Ok(None),
            Ok(Some(11)),
            Ok(()),
            Ok(false),
            vec!["parent"],
        ),
        (
            Some(0),
            false,
            Err("parent"),
            Ok(Some(11)),
            Ok(()),
            Err("parent"),
            vec!["parent"],
        ),
        (
            Some(0),
            false,
            Ok(Some(7)),
            Ok(None),
            Ok(()),
            Ok(false),
            vec!["parent", "receipt"],
        ),
        (
            Some(0),
            false,
            Ok(Some(7)),
            Err("receipt"),
            Ok(()),
            Err("receipt"),
            vec!["parent", "receipt"],
        ),
        (
            Some(0),
            false,
            Ok(Some(7)),
            Ok(Some(11)),
            Ok(()),
            Ok(true),
            vec!["parent", "receipt", "complete"],
        ),
        (
            Some(0),
            false,
            Ok(Some(7)),
            Ok(Some(11)),
            Err("complete"),
            Err("complete"),
            vec!["parent", "receipt", "complete"],
        ),
    ] {
        let port = Port {
            calls: Mutex::new(vec![]),
            parent,
            receipt,
            settlement,
        };
        assert_eq!(transfer_prepared(&port, slot, recovery).await, expected);
        assert_eq!(*port.calls.lock().unwrap(), calls);
    }
}

#[test]
fn prepared_inspection_requires_retained_binding_before_read() {
    assert_eq!(prepared_inspection_binding(Some(7)), Ok(7));
    assert_eq!(
        prepared_inspection_binding(None::<u64>),
        Err(PreparedInspectionAction::MissingBinding)
    );
}

#[test]
fn prepared_process_observation_preserves_invalid_foreign_and_same() {
    assert!(matches!(
        prepared_process_observation::<u64>(Err(9)),
        PreparedProcess::Invalid
    ));
    assert!(matches!(
        prepared_process_observation::<u64>(Ok(false)),
        PreparedProcess::Foreign
    ));
    assert!(matches!(
        prepared_process_observation::<u64>(Ok(true)),
        PreparedProcess::Same
    ));
}

#[test]
fn prepared_inspection_continuation_reads_only_selected_status() {
    use PreparedInspectionAction::*;
    use PreparedInspectionContinuation::{Check, Finish};
    assert_eq!(
        prepared_inspection_continuation(CheckProcess, Some(7)),
        Check(7)
    );
    assert_eq!(
        prepared_inspection_continuation::<u64>(CheckProcess, None),
        Finish(MissingStatus)
    );
    for terminal in [
        MissingBinding,
        MissingStatus,
        InvalidIdentity,
        Unavailable,
        Ready,
    ] {
        assert_eq!(
            prepared_inspection_continuation(terminal, Some(11)),
            Finish(terminal)
        );
    }
}

#[test]
fn prepared_inspection_reply_keeps_exact_refusal() {
    use PreparedInspectionAction::*;
    use PreparedInspectionRefusal as Refusal;
    assert_eq!(
        prepared_inspection_reply(MissingBinding),
        Err(Refusal::Rejected("prepared runtime missing"))
    );
    assert_eq!(
        prepared_inspection_reply(MissingStatus),
        Err(Refusal::Rejected("prepared runtime status missing"))
    );
    assert_eq!(
        prepared_inspection_reply(InvalidIdentity),
        Err(Refusal::Rejected("prepared runtime identity invalid"))
    );
    assert_eq!(prepared_inspection_reply(Ready), Ok(()));
    for action in [Unavailable, CheckProcess] {
        assert_eq!(
            prepared_inspection_reply(action),
            Err(Refusal::Unavailable(
                "prepared Workspace runtime is no longer ready"
            ))
        );
    }
}
