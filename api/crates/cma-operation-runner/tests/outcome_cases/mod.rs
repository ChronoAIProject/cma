use cma_operation_runner::workspace::runtime::{classify_runtime_initialization, RuntimeReply};
use cma_operation_runner::workspace::{
    self, Attempt, Command, Initialization, Outcome, Publication, Receipt, Reply, Source,
};
use cma_runtime_wire::fenced::{FencedReceipt, FencedRequest};
use cma_runtime_wire::wire::v4::{
    CommandPlan, InitializeWorkspacePayload, InitializeWorkspaceReceipt, PublishedWorkspace,
    WorkspacePlan,
};
use cma_runtime_wire::{CommandReceipt, WorkspaceSource};

const ATTEMPT: Attempt<'static> = Attempt {
    operation_id: "operation-9",
    workspace_id: "workspace-2",
    name: "checkout",
    authority_fence: 9,
};

const EXPECTED: Initialization<'static> = Initialization {
    request: ATTEMPT,
    workspace_id: "workspace-2",
    name: "checkout",
    path: "/home/cma/checkout",
    source: Source::Other,
    command_count: 0,
};

const COMMIT_40: &str = "0123456789abcdef0123456789abcdef01234567";
const UPPER_40: &str = "0123456789ABCDEF0123456789ABCDEF01234567";
const OTHER_40: &str = "1123456789abcdef0123456789abcdef01234567";
const COMMIT_64: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const UPPER_64: &str = "0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF";

const RECEIPT: Receipt<'static> = Receipt {
    attempt: ATTEMPT,
    path: "/home/cma/checkout",
    resolved_commit: COMMIT_40,
    source_commit: None,
    commands: &[],
};

#[test]
fn initialization_runtime_evidence_uses_the_received_envelope() {
    let request = FencedRequest::<_, (), ()>::new(
        9,
        InitializeWorkspacePayload {
            rt_op_id: "operation-9".into(),
            workspace: WorkspacePlan {
                workspace_id: "workspace-2".into(),
                name: "checkout".into(),
                source: WorkspaceSource::PublicRepositorySnapshot {
                    url: "https://github.com/example/repository".into(),
                    commit: COMMIT_40.into(),
                },
                clone_depth: 1,
                repository_connection_id: None,
            },
            setup: CommandPlan {
                commands: vec!["echo first".into(), "echo second".into()],
                timeout_seconds: 10,
                total_timeout_seconds: 20,
                output_limit_bytes: 1024,
            },
        },
    );
    let mut reply = FencedReceipt::<_, ()>::new(
        8,
        InitializeWorkspaceReceipt {
            rt_op_id: "operation-9".into(),
            workspace: PublishedWorkspace {
                workspace_id: "workspace-2".into(),
                name: "checkout".into(),
                path: "/home/cma/checkout".into(),
                resolved_commit: COMMIT_40.into(),
                source_commit: Some(COMMIT_40.into()),
            },
            setup_commands: (0..2)
                .map(|index| CommandReceipt {
                    index,
                    exit_code: 0,
                    stdout_sha256: COMMIT_64.into(),
                    stderr_sha256: UPPER_64.into(),
                })
                .collect(),
        },
    );
    let classify = |reply: &FencedReceipt<InitializeWorkspaceReceipt, ()>| {
        classify_runtime_initialization(
            request.request_identity(),
            "workspace-2",
            "checkout",
            "/home/cma/checkout",
            RuntimeReply::Receipt(reply.reply_evidence()),
        )
    };
    assert_eq!(classify(&reply), Outcome::InvalidReceipt);
    reply.authority_fence = 9;
    assert_eq!(classify(&reply), Outcome::Complete);
    reply.receipt.setup_commands.swap(0, 1);
    assert_eq!(classify(&reply), Outcome::InvalidReceipt);
    reply.receipt.setup_commands.swap(0, 1);
    reply.receipt.workspace.source_commit = Some(UPPER_40.into());
    assert_eq!(classify(&reply), Outcome::InvalidReceipt);
}

#[test]
fn initialization_construction_input_preserves_the_accepted_response() {
    let selected = workspace::construction_input::<u32, &str>;
    assert_eq!(selected(Outcome::Complete, Ok(19)), Ok(Some(19)));
    assert_eq!(selected(Outcome::InvalidReceipt, Ok(19)), Ok(None));
    assert_eq!(selected(Outcome::Discarded, Err("discard")), Err("discard"));
}

#[test]
fn initialization_publication_requires_a_constructed_workspace() {
    let cases = [
        (Outcome::Stale, Err(7), Publication::Conflict),
        (Outcome::Discarded, Err(7), Publication::Discard(7)),
        (
            Outcome::Unavailable,
            Err(7),
            Publication::RetryUnavailable(7),
        ),
        (Outcome::Complete, Ok(Some(9)), Publication::Ready(9)),
        (
            Outcome::Complete,
            Ok(None),
            Publication::RetryInvalidReceipt,
        ),
        (
            Outcome::InvalidReceipt,
            Ok(None),
            Publication::RetryInvalidReceipt,
        ),
        (
            Outcome::InvalidReceipt,
            Ok(Some(9)),
            Publication::RetryInvalidReceipt,
        ),
    ];
    for (outcome, constructed, expected) in cases {
        assert_eq!(
            workspace::initialization_publication(outcome, constructed),
            expected
        );
    }
}

#[test]
fn initialization_discard_binds_all_four_request_fields() {
    let classify = |reply| workspace::classify_initialization(EXPECTED, reply);
    assert_eq!(classify(Reply::Stale), Outcome::Stale);
    assert_eq!(classify(Reply::Unavailable), Outcome::Unavailable);
    assert_eq!(classify(Reply::Discard(ATTEMPT)), Outcome::Discarded);
    for wrong in [
        Attempt {
            operation_id: "operation-10",
            ..ATTEMPT
        },
        Attempt {
            workspace_id: "workspace-3",
            ..ATTEMPT
        },
        Attempt {
            name: "other",
            ..ATTEMPT
        },
        Attempt {
            authority_fence: 8,
            ..ATTEMPT
        },
        Attempt {
            authority_fence: 10,
            ..ATTEMPT
        },
    ] {
        assert_eq!(classify(Reply::Discard(wrong)), Outcome::Unavailable);
        assert_eq!(
            classify(Reply::Receipt(Receipt {
                attempt: wrong,
                ..RECEIPT
            })),
            Outcome::InvalidReceipt
        );
    }

    // A discard pertains to the request. Success must also match the current row.
    let changed_row = Initialization {
        path: "/home/cma/moved",
        name: "moved",
        ..EXPECTED
    };
    assert_eq!(
        workspace::classify_initialization(changed_row, Reply::Discard(ATTEMPT)),
        Outcome::Discarded
    );
    assert_eq!(
        workspace::classify_initialization(changed_row, Reply::Receipt(RECEIPT)),
        Outcome::InvalidReceipt
    );
}

#[test]
fn initialization_completion_binds_current_workspace_and_path() {
    assert_eq!(
        workspace::classify_initialization(EXPECTED, Reply::Receipt(RECEIPT)),
        Outcome::Complete
    );
    for expected in [
        Initialization {
            workspace_id: "workspace-3",
            ..EXPECTED
        },
        Initialization {
            name: "other",
            ..EXPECTED
        },
        Initialization {
            path: "/home/cma/other",
            ..EXPECTED
        },
    ] {
        assert_eq!(
            workspace::classify_initialization(expected, Reply::Receipt(RECEIPT)),
            Outcome::InvalidReceipt
        );
    }
}

#[test]
fn initialization_resolved_commit_uses_ascii_hex_width() {
    for (resolved_commit, expected) in [
        (COMMIT_40, Outcome::Complete),
        (UPPER_64, Outcome::Complete),
        ("", Outcome::InvalidReceipt),
        (
            "0123456789abcdef0123456789abcdef0123456",
            Outcome::InvalidReceipt,
        ),
        (
            "0123456789abcdef0123456789abcdef012345678",
            Outcome::InvalidReceipt,
        ),
        (
            "g123456789abcdef0123456789abcdef01234567",
            Outcome::InvalidReceipt,
        ),
        (
            "é23456789abcdef0123456789abcdef01234567",
            Outcome::InvalidReceipt,
        ),
    ] {
        assert_eq!(
            workspace::classify_initialization(
                EXPECTED,
                Reply::Receipt(Receipt {
                    resolved_commit,
                    ..RECEIPT
                })
            ),
            expected,
            "{resolved_commit}"
        );
    }
}

#[test]
fn initialization_source_commit_preserves_each_source_rule() {
    for (source, source_commit, expected) in [
        (Source::Other, None, Outcome::Complete),
        (Source::Other, Some(COMMIT_40), Outcome::InvalidReceipt),
        (
            Source::Snapshot { reference: None },
            None,
            Outcome::InvalidReceipt,
        ),
        (
            Source::Snapshot { reference: None },
            Some(COMMIT_64),
            Outcome::Complete,
        ),
        (
            Source::Snapshot { reference: None },
            Some("main"),
            Outcome::InvalidReceipt,
        ),
        (
            Source::Snapshot {
                reference: Some("refs/heads/main"),
            },
            Some(COMMIT_40),
            Outcome::Complete,
        ),
        (
            Source::Snapshot {
                reference: Some(COMMIT_40),
            },
            Some(UPPER_40),
            Outcome::Complete,
        ),
        (
            Source::Snapshot {
                reference: Some(COMMIT_40),
            },
            Some(OTHER_40),
            Outcome::InvalidReceipt,
        ),
        (
            Source::Snapshot {
                reference: Some(COMMIT_40),
            },
            Some(COMMIT_64),
            Outcome::InvalidReceipt,
        ),
        (
            Source::PublicSnapshot { commit: COMMIT_40 },
            Some(COMMIT_40),
            Outcome::Complete,
        ),
        (
            Source::PublicSnapshot { commit: COMMIT_40 },
            Some(UPPER_40),
            Outcome::InvalidReceipt,
        ),
        (
            Source::PublicSnapshot { commit: COMMIT_40 },
            None,
            Outcome::InvalidReceipt,
        ),
        // This layer compares the retained public pin exactly. Request
        // admission separately validates that pin.
        (
            Source::PublicSnapshot {
                commit: "retained-pin",
            },
            Some("retained-pin"),
            Outcome::Complete,
        ),
    ] {
        assert_eq!(
            workspace::classify_initialization(
                Initialization { source, ..EXPECTED },
                Reply::Receipt(Receipt {
                    source_commit,
                    ..RECEIPT
                }),
            ),
            expected,
            "{source:?}, {source_commit:?}"
        );
    }
}

#[test]
fn initialization_receipt_matches_each_ordered_command() {
    const FIRST: Command<'static> = Command {
        index: 0,
        exit_code: 0,
        stdout_sha256: COMMIT_64,
        stderr_sha256: UPPER_64,
    };
    const SECOND: Command<'static> = Command { index: 1, ..FIRST };
    let classify = |commands: &[Command<'_>]| {
        workspace::classify_initialization(
            Initialization {
                command_count: 2,
                ..EXPECTED
            },
            Reply::Receipt(Receipt {
                commands,
                ..RECEIPT
            }),
        )
    };
    assert_eq!(classify(&[FIRST, SECOND]), Outcome::Complete);
    assert_eq!(classify(&[FIRST]), Outcome::InvalidReceipt);
    assert_eq!(classify(&[FIRST, SECOND, SECOND]), Outcome::InvalidReceipt);
    assert_eq!(classify(&[SECOND, FIRST]), Outcome::InvalidReceipt);
    for wrong in [
        Command {
            index: u32::MAX,
            ..SECOND
        },
        Command {
            exit_code: -1,
            ..SECOND
        },
        Command {
            stdout_sha256: COMMIT_40,
            ..SECOND
        },
        Command {
            stderr_sha256: COMMIT_40,
            ..SECOND
        },
        Command {
            stderr_sha256: "g123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            ..SECOND
        },
    ] {
        assert_eq!(classify(&[FIRST, wrong]), Outcome::InvalidReceipt);
    }
}
