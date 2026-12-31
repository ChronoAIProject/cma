use std::cell::RefCell;

use cma_sandbox_ops::{
    outbox_payable_mint_rules::ReferenceResource,
    outbox_pending_authorization::{
        authorize_pending, read_pending_marker, PendingAuthorizationPort,
    },
    outbox_pending_authorization_rules::*,
};
use mongodb::bson::{doc, Bson, Document};

fn expected_marker() -> Document {
    doc! {
        "op_id": "create", "origin_fence": 7_i64, "allocation_id": "allocation",
        "runtime_generation": 3_i64, "request_digest": "digest", "single_post": true,
    }
}

fn home_origin() -> PendingHomeOrigin<'static> {
    PendingHomeOrigin {
        sandbox: "sandbox",
        operation: "create",
        fence: 7,
    }
}

fn release() -> PendingHomeRelease<'static> {
    PendingHomeRelease {
        operation: Some("create"),
        fence: Some(7),
    }
}

#[test]
fn pending_marker_matches_original_bson_equality() {
    let expected = expected_marker();
    let reordered = doc! {
        "single_post": true, "request_digest": "digest", "runtime_generation": 3_i64,
        "allocation_id": "allocation", "op_id": "create", "origin_fence": 7_i64,
    };
    assert_eq!(reordered, expected);
    let mut variants = vec![expected.clone(), reordered];
    for (key, replacement) in [
        ("op_id", Bson::String("other".into())),
        ("origin_fence", Bson::Int32(7)),
        ("allocation_id", Bson::String("other".into())),
        ("runtime_generation", Bson::Int64(5)),
        ("request_digest", Bson::String("other".into())),
        ("single_post", Bson::Boolean(false)),
        ("unexpected", Bson::Boolean(true)),
    ] {
        let mut variant = expected.clone();
        variant.insert(key, replacement);
        variants.push(variant);
    }
    let mut missing = expected.clone();
    missing.remove("single_post");
    variants.push(missing);
    for candidate in &variants {
        for stored in [[&expected, candidate], [candidate, &expected]] {
            assert_eq!(
                pending_failed_home(
                    "sandbox",
                    home_origin(),
                    release(),
                    read_pending_marker(&expected),
                    stored.map(read_pending_marker),
                ),
                stored[0] == &expected && stored[1] == &expected,
            );
        }
    }
    let valid = [read_pending_marker(&expected); 2];
    for (sandbox, operation, fence) in [
        ("foreign", Some("create"), Some(7)),
        ("sandbox", Some("foreign"), Some(7)),
        ("sandbox", None, Some(7)),
        ("sandbox", Some("create"), Some(8)),
        ("sandbox", Some("create"), None),
    ] {
        assert!(!pending_failed_home(
            sandbox,
            home_origin(),
            PendingHomeRelease { operation, fence },
            read_pending_marker(&expected),
            valid,
        ));
    }
}

type Error = &'static str;

struct Recorder {
    status: &'static str,
    allow_lease: bool,
    targets: Vec<Option<u8>>,
    cause: Option<&'static str>,
    digest: Option<&'static str>,
    marker: Document,
    original_marker_error: bool,
    events: RefCell<Vec<String>>,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            status: "failed",
            allow_lease: true,
            targets: vec![Some(5)],
            cause: Some("deadline"),
            digest: Some("digest"),
            marker: expected_marker(),
            original_marker_error: false,
            events: RefCell::default(),
        }
    }
}

impl Recorder {
    fn record(&self, event: impl Into<String>) {
        self.events.borrow_mut().push(event.into());
    }
}

impl PendingAuthorizationPort for Recorder {
    type Error = Error;
    type Dispatch = u8;

    fn status(&self) -> Option<&str> {
        self.record("status");
        Some(self.status)
    }

    fn require_lease(
        &self,
        states: &[&str],
        operations: &[&str],
        phase: &str,
    ) -> Result<(), Error> {
        self.record(format!(
            "{}/{}/{phase}",
            states.join(","),
            operations.join(",")
        ));
        if self.allow_lease {
            Ok(())
        } else {
            Err("lease")
        }
    }

    fn grouped_targets(&self) -> Vec<Option<&u8>> {
        self.record("targets");
        self.targets.iter().map(Option::as_ref).collect()
    }

    fn home_origin<'a>(&self, target: &'a u8) -> PendingHomeOrigin<'a> {
        assert_eq!(*target, 5);
        home_origin()
    }

    fn original_marker(&self, target: &u8) -> Result<Document, Error> {
        assert_eq!(*target, 5);
        self.record("original");
        if self.original_marker_error {
            Err("marker")
        } else {
            Ok(expected_marker())
        }
    }

    fn release(&self) -> Result<PendingHomeRelease<'_>, Error> {
        self.record("release");
        Ok(release())
    }

    fn stored_markers(&self) -> [Option<&Document>; 2] {
        self.record("markers");
        [Some(&self.marker); 2]
    }

    fn revive_cause(&self) -> Option<&str> {
        self.record("cause");
        self.cause
    }

    fn revive_digest(&self) -> Option<&str> {
        self.record("digest");
        self.digest
    }

    fn superseded(&self) -> Error {
        "superseded"
    }

    fn invalid_kind(&self) -> Error {
        "kind"
    }
}

fn run(
    port: Recorder,
    resource: ReferenceResource<'_>,
    intent: PendingDebtIntent,
) -> (Result<(), Error>, Vec<String>) {
    let result = authorize_pending(&port, resource, intent);
    (result, port.events.into_inner())
}

#[test]
fn pending_authorization_preserves_lease_and_evidence_order() {
    let sandbox = ReferenceResource::Sandbox("sandbox");
    for (resource, intent, status, expected) in [
        (
            sandbox,
            PendingDebtIntent::Home,
            "failed",
            "failed/provision_sandbox,claim_prepared_sandbox/fencing_rollback",
        ),
        (
            sandbox,
            PendingDebtIntent::HomeReservation,
            "failed",
            "failed/provision_sandbox,claim_prepared_sandbox/fencing_rollback",
        ),
        (
            sandbox,
            PendingDebtIntent::Credential,
            "failed",
            "retiring/retire_sandbox/executing",
        ),
        (
            ReferenceResource::Workspace("workspace"),
            PendingDebtIntent::Channel,
            "removed",
            "removing,removed/remove_workspace/executing",
        ),
        (
            ReferenceResource::Agent("agent"),
            PendingDebtIntent::Channel,
            "deleted",
            "deleting,deleted/delete_agent/executing",
        ),
    ] {
        let port = Recorder {
            status,
            ..Recorder::default()
        };
        let (answer, events) = run(port, resource, intent);
        assert_eq!(answer, Ok(()));
        let expected = match resource {
            ReferenceResource::Sandbox(_) => vec!["status", expected],
            _ => vec![expected],
        };
        assert_eq!(events, expected);
    }
    let (invalid, events) = run(
        Recorder::default(),
        ReferenceResource::Agent("agent"),
        PendingDebtIntent::Credential,
    );
    assert_eq!(invalid, Err("kind"));
    assert!(events.is_empty());
    let grouped = PendingDebtIntent::HomeGroup;
    let (valid, events) = run(Recorder::default(), sandbox, grouped);
    assert_eq!(valid, Ok(()));
    let expected = [
        "status",
        "failed/provision_sandbox/fencing_rollback",
        "targets",
        "original",
        "release",
        "markers",
    ];
    assert_eq!(events, expected);
    let (no_lease, events) = run(
        Recorder {
            allow_lease: false,
            ..Recorder::default()
        },
        sandbox,
        grouped,
    );
    assert_eq!(no_lease, Err("lease"));
    assert_eq!(events, &expected[..2]);
    let (multiple, events) = run(
        Recorder {
            targets: vec![Some(5), Some(5)],
            ..Recorder::default()
        },
        sandbox,
        grouped,
    );
    assert_eq!(multiple, Err("superseded"));
    assert_eq!(events, &expected[..3]);
    let (marker, events) = run(
        Recorder {
            original_marker_error: true,
            ..Recorder::default()
        },
        sandbox,
        grouped,
    );
    assert_eq!(marker, Err("marker"));
    assert_eq!(events, &expected[..4]);

    for (cause, digest, answer, reads) in [
        (None, Some("valid"), Err("superseded"), 3),
        (Some("timeout"), Some("valid"), Err("superseded"), 3),
        (Some("deadline"), None, Err("superseded"), 4),
        (Some("deadline"), Some(" \u{2003} "), Err("superseded"), 4),
        (Some("effect_refused"), Some(" digest "), Ok(()), 4),
    ] {
        let port = Recorder {
            status: "paused",
            cause,
            digest,
            ..Recorder::default()
        };
        let (result, events) = run(port, sandbox, PendingDebtIntent::Credential);
        assert_eq!(result, answer);
        assert_eq!(
            events,
            [
                "status",
                "paused/revive_sandbox/fencing_rollback",
                "cause",
                "digest"
            ][..reads]
        );
    }
}
