use super::{timing, variant, window, Class, Row, Variant, MIN_TRIALS};

pub(super) const READINESS: Row = Row {
    id: "8.2-1",
    variants: &[
        variant(
            "roll_5k",
            Class::Workload,
            &[timing("readyz", None, None, Some(2_000))],
            &["rolling_restart"],
        ),
        Variant {
            minimum_cases: 1,
            minimum_processes: MIN_TRIALS,
            ..variant(
                "startup_50k",
                Class::Workload,
                &[timing("readyz", None, None, Some(2_000))],
                &[],
            )
        },
    ],
    replay_operations: &[],
};

pub(super) const MIXED: Row = Row {
    id: "8.2-2",
    variants: &[variant(
        "mixed_50",
        Class::Workload,
        &[window(900_000)],
        &[],
    )],
    replay_operations: &[],
};

pub(super) const IDLE: Row = Row {
    id: "8.2-3",
    variants: &[variant(
        "idle_100",
        Class::Workload,
        &[window(1_800_000)],
        &[],
    )],
    replay_operations: &[],
};

pub(super) const TAKEOVER: Row = Row {
    id: "8.2-4",
    variants: &[variant(
        "takeover_20",
        Class::Workload,
        &[timing("takeover", None, None, Some(5_000))],
        &["am_abrupt_loss"],
    )],
    replay_operations: &[],
};

pub(super) const PUBLIC_REPLAY: Row = Row {
    id: "8.3-1",
    variants: &[
        variant(
            "replay_create",
            Class::Conformance,
            &[timing("e2e", None, None, None)],
            &["other_approved"],
        ),
        variant(
            "replay_message",
            Class::Conformance,
            &[timing("e2e", None, None, None)],
            &["other_approved"],
        ),
    ],
    replay_operations: &[],
};

pub(super) const RUNTIME_RECEIPT: Row = Row {
    id: "8.3-2",
    variants: &[
        variant(
            "repository_receipt",
            Class::Conformance,
            &[timing("checkpoint", None, None, Some(15))],
            &["runtime_response_uncertain"],
        ),
        variant(
            "session_receipt",
            Class::Conformance,
            &[timing("checkpoint", None, None, Some(15))],
            &["runtime_response_uncertain"],
        ),
    ],
    replay_operations: &[],
};

pub(super) const SETTLEMENT: Row = Row {
    id: "8.3-3",
    variants: &[
        variant(
            "local_slot_release",
            Class::Conformance,
            &[timing("e2e", None, None, None)],
            &["outbox_compensation_replay"],
        ),
        variant(
            "credential_retirement",
            Class::Conformance,
            &[timing("e2e", None, None, None)],
            &["outbox_compensation_replay"],
        ),
        variant(
            "delayed_credential_retirement",
            Class::Conformance,
            &[
                timing("e2e", None, None, None),
                timing("observed_delay", None, None, None),
            ],
            &["issuer_delayed"],
        ),
    ],
    replay_operations: &[],
};

pub(super) const STALE_AUTHORITY: Row = Row {
    id: "8.3-4",
    variants: &[
        variant(
            "stale_authority_pause",
            Class::Conformance,
            &[timing("e2e", None, None, None)],
            &["runtime_authority_conformance"],
        ),
        variant(
            "stale_authority_retire",
            Class::Conformance,
            &[timing("e2e", None, None, None)],
            &["runtime_authority_conformance"],
        ),
    ],
    replay_operations: &[],
};

pub(super) const STREAM_RESUME: Row = Row {
    id: "8.3-5",
    variants: &[variant(
        "sse_resume",
        Class::Conformance,
        &[
            timing("resume_1", None, None, Some(300)),
            timing("resume_2", None, None, Some(300)),
            timing("resume_3", None, None, Some(300)),
            timing("resume_4", None, None, Some(300)),
            timing("resume_5", None, None, Some(300)),
            timing("gap_1", None, None, None),
            timing("gap_2", None, None, None),
            timing("gap_3", None, None, None),
            timing("gap_4", None, None, None),
            timing("gap_5", None, None, None),
        ],
        &["stream_reconnect_drain"],
    )],
    replay_operations: &[],
};
