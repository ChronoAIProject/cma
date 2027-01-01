use cma_core_store::agent_runtime_attachment::{
    decode, invalid, matches_startup, parse_stream, rules::*, RuntimeAttachment,
};
use layer2_core::{
    agent_ownership::OwnershipToken,
    sandbox::{
        store::{AgentStartupClaim, AgentStartupReady, SandboxStoreError},
        AgentStatus, RuntimeBinding,
    },
};
use mongodb::bson::{self, doc, Bson, Document};
use uuid::Uuid;

const STREAM: &str = "2048fdcc-f81d-401f-8f45-8c5f9c468770";

fn row() -> Document {
    doc! {
        "version": 1_i64, "runtime_id": "runtime-fixture", "provision_generation": 6_i64,
        "boot_id": "a".repeat(32), "rt_op_id": "b".repeat(64), "authority_fence": 9_i64,
        "conversation_id": "conversation-fixture", "conversation_generation": 8_i64,
        "stream_id": STREAM,
    }
}

#[test]
fn runtime_attachment_decodes_distinct_receiver_and_conversation_generations() {
    let witness = decode(&row()).unwrap();
    assert_eq!(witness.provision_generation, 6);
    assert_eq!(witness.conversation_generation, 8);
    assert_eq!(witness.authority_fence, 9);
    assert_eq!(
        witness.stream_id.unwrap().to_string(),
        row().get_str("stream_id").unwrap()
    );
    let mut no_stream = row();
    no_stream.insert("stream_id", Bson::Null);
    assert!(decode(&no_stream).unwrap().stream_id.is_none());
}

#[test]
fn runtime_attachment_rejects_bad_shape_and_stream() {
    assert_eq!(
        invalid(),
        SandboxStoreError::Corrupt("invalid persisted Agent runtime attachment".into())
    );
    for (key, value) in [
        ("version", Bson::Int64(2)),
        ("provision_generation", Bson::Int32(6)),
        ("authority_fence", Bson::Int64(0)),
        ("boot_id", "not-a-boot-id".into()),
        ("rt_op_id", "b".repeat(63).into()),
        ("conversation_id", " unbound".into()),
        ("stream_id", Uuid::nil().to_string().into()),
        ("stream_id", "2048FDCC-F81D-401F-8F45-8C5F9C468770".into()),
        ("unknown", Bson::Null),
    ] {
        let mut corrupt = row();
        corrupt.insert(key, value);
        assert_eq!(decode(&corrupt), Err(invalid()), "accepted bad {key}");
    }
    for (key, _) in row() {
        let mut missing = row();
        missing.remove(&key);
        assert_eq!(decode(&missing), Err(invalid()), "accepted a missing {key}");
    }
    assert_eq!(parse_stream(STREAM).unwrap().to_string(), STREAM);
    for refused in ["", "stream", "2048fdccf81d401f8f458c5f9c468770"] {
        assert!(parse_stream(refused).is_err());
    }
    assert!(stream_accepted(1, true) && !stream_accepted(0, true) && !stream_accepted(1, false));
}

#[test]
fn numbers_and_names_of_an_attachment_are_bounded() {
    let good = AttachmentNumbers {
        version: Some(1),
        provision_generation: Some(6),
        authority_fence: Some(9),
        conversation_generation: Some(i64::MAX),
    };
    assert!(numbers_accepted(&good));
    for bad in [None, Some(0), Some(-1)] {
        assert!(!numbers_accepted(&AttachmentNumbers {
            version: bad,
            ..good
        }));
        assert!(!numbers_accepted(&AttachmentNumbers {
            provision_generation: bad,
            ..good
        }));
        assert!(!numbers_accepted(&AttachmentNumbers {
            authority_fence: bad,
            ..good
        }));
        assert!(!numbers_accepted(&AttachmentNumbers {
            conversation_generation: bad,
            ..good
        }));
    }
    assert!(!numbers_accepted(&AttachmentNumbers {
        version: Some(2),
        ..good
    }));
    for (bytes, trimmed, control, expected) in [
        (1, true, false, true),
        (512, true, false, true),
        (0, true, false, false),
        (513, true, false, false),
        (1, false, false, false),
        (1, true, true, false),
    ] {
        assert_eq!(name_accepted(bytes, trimmed, control), expected);
    }
    for (name, accepted) in [
        ("a".repeat(512), true),
        ("a".repeat(513), false),
        (String::new(), false),
        ("\u{a0}name".into(), false),
        ("na\tme".into(), false),
        ("na me".into(), true),
    ] {
        for key in ["runtime_id", "conversation_id"] {
            let mut named = row();
            named.insert(key, &name);
            assert_eq!(decode(&named).is_ok(), accepted, "{key} {name:?}");
        }
    }
    assert!(hex_accepted(b"0123456789abcdef", 16) && hex_accepted(b"", 0));
    assert!(!hex_accepted(b"0123456789abcdef", 15));
    for byte in [b'/', b':', b'`', b'g', b'A', b'F', b' '] {
        assert!(!hex_accepted(&[b'0', byte], 2));
    }
    assert_eq!(
        [None, Some(-1), Some(0), Some(i64::MAX)].map(stored_generation),
        [None, None, Some(0), Some(i64::MAX as u64)]
    );
}

#[test]
fn each_stored_type_is_read_as_its_stream() {
    assert_eq!(StoredStream::from(None), StoredStream::Other);
    for (name, value) in super::bson_values::every_value() {
        let expected = match name {
            "Null" => StoredStream::Null,
            "String" => StoredStream::Text("1"),
            _ => StoredStream::Other,
        };
        assert_eq!(StoredStream::from(Some(&value)), expected, "{name}");
    }
    assert_eq!(stream_field(StoredStream::Null), Ok(None));
    assert_eq!(stream_field(StoredStream::Text(STREAM)), Ok(Some(STREAM)));
    assert_eq!(stream_field(StoredStream::Other), Err(()));
}

#[test]
fn an_attachment_belongs_to_its_sandbox_and_agent() {
    let attached = AttachedRuntime {
        runtime: "runtime",
        provision: 6,
        boot: "boot",
    };
    let bound = BoundRuntime {
        runtime: "runtime",
        provision: Some(6),
        boot: Some("boot"),
    };
    assert!(runtime_attached(Some(bound), &attached));
    for other in [
        None,
        Some(BoundRuntime {
            runtime: "other",
            ..bound
        }),
        Some(BoundRuntime {
            provision: Some(7),
            ..bound
        }),
        Some(BoundRuntime {
            provision: None,
            ..bound
        }),
        Some(BoundRuntime {
            boot: Some("other"),
            ..bound
        }),
        Some(BoundRuntime {
            boot: None,
            ..bound
        }),
    ] {
        assert!(!runtime_attached(other, &attached), "{other:?}");
    }
    use AgentStatus::*;
    for (status, live) in [
        (Starting, false),
        (Ready, true),
        (Working, true),
        (WaitingApproval, true),
        (Paused, false),
        (Stopping, false),
        (Stopped, false),
        (Restarting, false),
        (Deleting, false),
        (Failed, false),
        (Deleted, false),
    ] {
        assert_eq!(
            agent_attached(status, false, false, "agent", "agent"),
            live,
            "{status:?}"
        );
        assert!(!agent_attached(status, true, false, "agent", "agent"));
        assert!(!agent_attached(status, false, true, "agent", "agent"));
        assert!(!agent_attached(status, false, false, "agent", "other"));
    }
    for (stored, generation, expected) in [
        (Some("open"), Some(8), true),
        (Some("other"), Some(8), false),
        (Some("open"), Some(7), false),
        (None, Some(8), false),
        (Some("open"), None, false),
    ] {
        assert_eq!(
            conversation_attached(stored, generation, "open", 8),
            expected
        );
    }
    assert!(workspace_attached(true, "sandbox", "sandbox"));
    assert!(!workspace_attached(false, "sandbox", "sandbox"));
    assert!(!workspace_attached(true, "other", "sandbox"));
    let expected = WorktreeParents {
        sandbox: "sandbox",
        workspace: "workspace",
        agent: Some("agent"),
    };
    assert!(worktree_attached(true, &expected, &expected));
    assert!(!worktree_attached(false, &expected, &expected));
    for other in [
        WorktreeParents {
            sandbox: "other",
            ..expected
        },
        WorktreeParents {
            workspace: "other",
            ..expected
        },
        WorktreeParents {
            agent: Some("other"),
            ..expected
        },
        WorktreeParents {
            agent: None,
            ..expected
        },
    ] {
        assert!(!worktree_attached(true, &other, &expected), "{other:?}");
    }
    let proved = ("path", "branch", "commit");
    assert!(tree_proved(proved, proved));
    for other in [
        ("other", "branch", "commit"),
        ("path", "other", "commit"),
        ("path", "branch", "other"),
    ] {
        assert!(!tree_proved(other, proved));
    }
}

/// One finished startup: its claim, the proof of its open and the row that it leaves behind.
pub(super) struct Startup {
    pub(super) owner: OwnershipToken,
    pub(super) claim: AgentStartupClaim,
    pub(super) proof: AgentStartupReady,
    pub(super) attachment: Document,
    pub(super) row: Document,
}

pub(super) fn startup() -> Startup {
    startup_of(super::startup_open_codec::claim())
}

/// The stored startup of a claim that has finished.
pub(super) fn startup_of(mut claim: AgentStartupClaim) -> Startup {
    claim.receiver_epoch = Some(3);
    claim.agent.workspace_id = claim.workspace.id.clone();
    claim.agent.worktree_id = claim.worktree.id.clone();
    claim.agent.sandbox_id = claim.sandbox.id.clone();
    let owner = OwnershipToken {
        agent_id: claim.agent.id.clone(),
        instance_id: claim.lease.owner_member.clone(),
        epoch: 3,
        protocol: 2,
    };
    let proof = AgentStartupReady {
        agent_id: claim.agent.id.clone(),
        effect_key: "b".repeat(64),
        open_request_sha256: "c".repeat(64),
        authority_fence: 9,
        runtime_generation: 8,
        conversation_id: "conversation-fixture".into(),
        worktree_path: claim.worktree.path.clone(),
        worktree_branch: claim.worktree.branch.clone(),
        worktree_base_commit: claim.worktree.base_commit.clone(),
    };
    let runtime = claim.sandbox.runtime.clone().unwrap();
    let provision = i64::try_from(runtime.provision_generation.unwrap()).unwrap();
    let boot = runtime.boot_id.unwrap();
    let home = claim.sandbox.lifecycle.home.as_ref().unwrap();
    let home = home.attachment().unwrap().identity().unwrap().to_string();
    let fence = i64::try_from(claim.lease.op_fence).unwrap();
    let origin = i64::try_from(claim.lease.originating_fence()).unwrap();
    let mut attachment = row();
    attachment.insert("runtime_id", runtime.runtime_id);
    attachment.insert("provision_generation", provision);
    attachment.insert("boot_id", &boot);
    let row = doc! {
        "op_lease": {"op_fence": fence},
        "agent_settled_operation": {"op_fence": fence, "operation_id": &claim.lease.op_id},
        "startup_ready_receipt": {
            "operation_id": &claim.lease.op_id,
            "owner_member": &owner.instance_id,
            "receiver_epoch": 3_i64,
            "originating_fence": origin,
            "agent_created_at": &claim.agent.created_at,
            "open_request_sha256": &proof.open_request_sha256,
            "open_provenance": {
                "originating_fence": origin,
                "runtime": {
                    "sandbox_id": claim.sandbox.id.as_str(),
                    "generation": provision,
                    "boot_id": boot,
                    "home_identity": home,
                },
                "workspace_id": claim.workspace.id.as_str(),
            },
            "worktree_source": bson::serialize_to_document(&claim.worktree).unwrap(),
            "proof": bson::serialize_to_document(&proof).unwrap(),
            "first_command": Bson::Null,
            "first_command_hold": Bson::Null,
        },
    };
    Startup {
        owner,
        claim,
        proof,
        attachment,
        row,
    }
}

impl Startup {
    fn attached(&self) -> RuntimeAttachment {
        decode(&self.attachment).unwrap()
    }

    fn matches(&self) -> Result<bool, layer2_core::sandbox::store::SandboxStoreError> {
        let agent = super::startup_open_codec::claim().agent;
        let agent = layer2_core::sandbox::Agent {
            workspace_id: self.claim.workspace.id.clone(),
            worktree_id: self.claim.worktree.id.clone(),
            sandbox_id: self.claim.sandbox.id.clone(),
            ..agent
        };
        matches_startup(
            &self.row,
            &self.owner,
            &agent,
            &self.attached(),
            &self.claim,
            &self.proof,
        )
    }

    /// Change one value below the named path of the row.
    pub(super) fn with(mut self, path: &str, value: Option<Bson>) -> Self {
        let mut at = &mut self.row;
        let mut parts: Vec<_> = path.split('.').collect();
        let last = parts.pop().unwrap();
        for part in parts {
            at = at.get_document_mut(part).unwrap();
        }
        match value {
            Some(value) => at.insert(last, value),
            None => at.remove(last),
        };
        self
    }
}

#[test]
fn a_startup_names_its_agent_receiver_and_open() {
    assert_eq!(startup().matches(), Ok(true));
    let changes: [(&str, fn(&mut Startup)); 16] = [
        ("agent", |startup| {
            startup.claim.agent.id = layer2_core::AgentId("other".into())
        }),
        ("owner", |startup| {
            startup.claim.agent.owner = layer2_core::SubjectId("other".into())
        }),
        ("creation", |startup| {
            startup.claim.agent.created_at = "other".into()
        }),
        ("fingerprint", |startup| {
            startup.claim.agent.creation_fingerprint = "other".into()
        }),
        ("epoch", |startup| startup.claim.receiver_epoch = Some(4)),
        ("missing epoch", |startup| {
            startup.claim.receiver_epoch = None
        }),
        ("member", |startup| {
            startup.claim.lease.owner_member = "other".into()
        }),
        ("proved agent", |startup| {
            startup.proof.agent_id = layer2_core::AgentId("other".into())
        }),
        ("proved operation", |startup| {
            startup.proof.effect_key = "other".into()
        }),
        ("proved fence", |startup| startup.proof.authority_fence = 10),
        ("proved conversation", |startup| {
            startup.proof.conversation_id = "other".into()
        }),
        ("proved generation", |startup| {
            startup.proof.runtime_generation = 9
        }),
        ("runtime", |startup| startup.claim.sandbox.runtime = None),
        ("attached runtime", |startup| {
            startup.attachment.insert("runtime_id", "other");
        }),
        ("attached boot", |startup| {
            startup.attachment.insert("boot_id", "f".repeat(32));
        }),
        ("attached provision", |startup| {
            startup.attachment.insert("provision_generation", 13_i64);
        }),
    ];
    for (name, change) in changes {
        let mut startup = startup();
        change(&mut startup);
        assert_eq!(startup.matches(), Ok(false), "{name}");
    }
    let stored = StartupAgent {
        agent: "agent",
        owner: "owner",
        created_at: "created",
        fingerprint: "fingerprint",
        workspace: "workspace",
        worktree: "worktree",
        sandbox: "sandbox",
    };
    assert!(startup_agent(&stored, &stored));
    for claimed in [
        StartupAgent {
            workspace: "other",
            ..stored
        },
        StartupAgent {
            worktree: "other",
            ..stored
        },
        StartupAgent {
            sandbox: "other",
            ..stored
        },
    ] {
        assert!(!startup_agent(&stored, &claimed), "{claimed:?}");
    }
    assert!(startup_receiver(Some(3), "member", 3, "member"));
    let opened = OpenedConversation {
        agent: "agent",
        operation: "operation",
        fence: 9,
        conversation: "conversation",
        generation: 8,
    };
    assert!(startup_opened(&opened, &opened));
}

#[test]
fn a_settled_startup_is_proved_by_its_receipt() {
    let other = || Some(Bson::from("other"));
    // A part of another startup leaves the attachment without a proof.
    for (path, value) in [
        ("op_lease", None),
        ("op_lease.op_fence", Some(Bson::Int64(99))),
        ("op_lease.op_fence", Some(Bson::Int64(-1))),
        ("op_lease.op_fence", None),
        ("op_lease.op_id", other()),
        ("agent_settled_operation", None),
        ("agent_settled_operation.op_fence", Some(Bson::Int64(99))),
        ("agent_settled_operation.operation_id", other()),
        ("agent_settled_operation.operation_id", None),
        ("startup_ready_receipt", None),
        ("startup_ready_receipt.operation_id", other()),
        ("startup_ready_receipt.owner_member", other()),
        ("startup_ready_receipt.receiver_epoch", Some(Bson::Int64(4))),
        ("startup_ready_receipt.receiver_epoch", Some(Bson::Int32(3))),
        (
            "startup_ready_receipt.originating_fence",
            Some(Bson::Int64(99)),
        ),
        ("startup_ready_receipt.agent_created_at", other()),
        ("startup_ready_receipt.open_request_sha256", None),
        (
            "startup_ready_receipt.open_provenance.originating_fence",
            Some(Bson::Int64(99)),
        ),
        (
            "startup_ready_receipt.open_provenance.runtime.sandbox_id",
            other(),
        ),
        (
            "startup_ready_receipt.open_provenance.runtime.generation",
            Some(Bson::Int64(99)),
        ),
        (
            "startup_ready_receipt.open_provenance.runtime.boot_id",
            other(),
        ),
        (
            "startup_ready_receipt.open_provenance.runtime.home_identity",
            other(),
        ),
        (
            "startup_ready_receipt.open_provenance.workspace_id",
            other(),
        ),
        ("startup_ready_receipt.open_provenance.workspace_id", None),
        ("startup_ready_receipt.worktree_source.branch", other()),
        ("startup_ready_receipt.first_command_hold", other()),
        ("startup_ready_receipt.proof.conversation_id", other()),
    ] {
        assert_eq!(
            startup().with(path, value.clone()).matches(),
            Ok(false),
            "{path} {value:?}"
        );
    }
    // A part of the receipt that cannot be read is corrupt.
    for path in [
        "startup_ready_receipt.open_provenance",
        "startup_ready_receipt.worktree_source",
        "startup_ready_receipt.proof",
        "startup_ready_receipt.first_command",
        "startup_ready_receipt.first_command_hold",
    ] {
        assert_eq!(
            startup().with(path, None).matches(),
            Err(invalid()),
            "{path}"
        );
        let unread = startup().with(path, Some(Bson::Int64(1)));
        assert_eq!(unread.matches(), Err(invalid()), "{path}");
    }
    let mut homeless = startup();
    homeless.claim.sandbox.lifecycle.home = None;
    assert_eq!(homeless.matches(), Ok(false));
    let all = RepeatedValues {
        worktree: true,
        first_command: true,
        first_command_hold: true,
        proof: true,
    };
    assert!(startup_proved(true, true, all));
    assert!(!startup_proved(
        true,
        true,
        RepeatedValues {
            first_command: false,
            ..all
        }
    ));
}

#[test]
fn a_checkpoint_gives_only_the_same_stream() {
    for (same_agent, checkpoint, reopened, provision, expected) in [
        (true, 8, false, 9, true),
        (true, 8, true, 8, true),
        (true, 8, true, 9, false),
        (true, 7, false, 1, false),
        (true, 9, false, 1, false),
        (false, 8, false, 1, false),
    ] {
        assert_eq!(
            output_attached(same_agent, checkpoint, 8, reopened, provision),
            expected
        );
    }
    assert!(stream_kept(None, 5) && stream_kept(Some(5), 5) && !stream_kept(Some(6), 5));
}

#[test]
fn a_runtime_is_compared_in_every_field() {
    let mut attached = row();
    attached.insert("stream_id", Bson::Null);
    let attached = decode(&attached).unwrap();
    let mut sandbox = super::retained_decisions::sandbox();
    assert!(!attached.matches_runtime(&sandbox));
    let runtime = RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "runtime-fixture".into(),
        runtime_version: "version".into(),
        provision_generation: Some(6),
        bound_at: "2026-01-01T00:00:00Z".into(),
    };
    let mut matches = |runtime| {
        sandbox.runtime = Some(runtime);
        attached.matches_runtime(&sandbox)
    };
    assert!(matches(runtime.clone()));
    // The two names change places, so a swapped borrow is refused as well.
    let changes: [fn(&mut RuntimeBinding); 6] = [
        |runtime| runtime.boot_id = Some("runtime-fixture".into()),
        |runtime| runtime.boot_id = None,
        |runtime| runtime.runtime_id = "a".repeat(32),
        |runtime| runtime.provision_generation = Some(7),
        |runtime| runtime.provision_generation = None,
        |runtime| {
            runtime.boot_id = Some("runtime-fixture".into());
            runtime.runtime_id = "a".repeat(32);
        },
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut other = runtime.clone();
        change(&mut other);
        assert!(!matches(other), "change {at}");
    }
    // The version and the time of the binding are no part of the comparison.
    let mut later = runtime;
    later.runtime_version = "other".into();
    later.bound_at = "2026-01-02T00:00:00Z".into();
    assert!(matches(later));
}
