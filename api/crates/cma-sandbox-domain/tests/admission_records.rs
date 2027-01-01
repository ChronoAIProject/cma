use cma_sandbox_contract::workspace_prepare_observation::{Code, Observation, Stage};
use cma_sandbox_domain::agent_access_records::AgentAccessError;
use cma_sandbox_domain::agent_access_tool_records::proposal::{
    access_proposal_valid, proposal_key_valid, proposal_reason_valid, retry_identifier_valid,
};
use cma_sandbox_domain::agent_access_tool_records::AgentAccessProposal;
use cma_sandbox_domain::agent_startup_ready::AgentStartupReady;
use cma_sandbox_domain::binding_diagnostics::{
    BindingDiagnosticsError, BindingDiagnosticsService, BindingHoldOverview, BindingHoldSource,
};
use cma_sandbox_domain::live_fragment_records::{AgentLiveFragment, AgentLiveFragmentKind};
use cma_sandbox_domain::original_open_receipt::matching::{
    is_plain_open_operation, open_receipt_matches, startup_receipt_admitted, ReceiptFacts,
    StartupFacts,
};
use cma_sandbox_domain::original_open_receipt::OriginalOpenReceipt;
use cma_sandbox_domain::provenance_records::{AgentCreationCategory, AgentCreationOrigin};
use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::workspace_prepare_observations::samples::{
    sample_use, KeptSamples, SampleUse,
};
use cma_sandbox_domain::workspace_prepare_observations::{
    WorkspacePrepareObservation, WorkspacePrepareObservations,
};
use cma_types::operation_keys::DeterministicKeyTree;
use cma_types::{AgentId, Authorization, Caller, Capability, SubjectId};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

const AT: &str = "2026-01-02T03:04:05Z";

fn proposal() -> AgentAccessProposal {
    AgentAccessProposal {
        request_key: "tool:call-1".into(),
        retry_of: Some(format!("aar_{}", "0f".repeat(32))),
        services: vec!["web".into(), "mail".into()],
        reason: "Read the page\n\tand answer.".into(),
    }
}

#[test]
fn a_proposal_has_a_plain_key_and_reason() {
    for byte in 0..=127_u8 {
        let character = char::from(byte);
        assert_eq!(
            proposal_key_valid(&character.to_string()),
            character.is_ascii_alphanumeric() || "-_.:".contains(character),
            "{character:?}"
        );
    }
    assert!(proposal_key_valid(&"k".repeat(128)));
    for refused in ["".into(), "k".repeat(129), "ké".to_string()] {
        assert!(!proposal_key_valid(&refused), "{refused:?}");
    }
    assert!(proposal_reason_valid(&"r".repeat(2048)));
    for refused in [
        "".into(),
        " \n\t".into(),
        "r".repeat(2049),
        "é".repeat(1025),
    ] {
        assert!(!proposal_reason_valid(&refused), "{refused:?}");
    }
    for character in '\0'..=char::MAX {
        assert_eq!(
            proposal_reason_valid(&format!("r{character}")),
            !character.is_control() || matches!(character, '\n' | '\t'),
            "{character:?}"
        );
    }
}

#[test]
fn a_retry_names_an_earlier_request() {
    let id = format!("aar_{}", "0123456789abcdef".repeat(4));
    assert!(retry_identifier_valid(&id));
    for refused in [
        String::new(),
        id[..67].to_owned(),
        format!("{id}0"),
        id.to_uppercase(),
        id.replace("aar_", "aar-"),
        id.replace("aar_", "bar_"),
        format!("{}é", &id[..66]),
    ] {
        assert!(!retry_identifier_valid(&refused), "{refused:?}");
    }
    for place in 0..68 {
        for byte in 0..=127_u8 {
            let mut changed = id.clone().into_bytes();
            changed[place] = byte;
            let changed = String::from_utf8(changed).unwrap();
            let expected = if place < 4 {
                byte == b"aar_"[place]
            } else {
                byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()
            };
            assert_eq!(retry_identifier_valid(&changed), expected, "{changed:?}");
        }
    }
}

#[test]
fn a_proposal_names_each_service_once() {
    assert_eq!(proposal().validate(), Ok(()));
    let first = AgentAccessProposal {
        retry_of: None,
        ..proposal()
    };
    assert_eq!(first.validate(), Ok(()));
    let changes: [fn(&mut AgentAccessProposal); 8] = [
        |proposal| proposal.request_key.clear(),
        |proposal| proposal.request_key.push(' '),
        |proposal| proposal.retry_of = Some("aar_".into()),
        |proposal| proposal.reason = "\n".into(),
        |proposal| proposal.services.clear(),
        |proposal| proposal.services.push("web".into()),
        |proposal| proposal.services.push("a b".into()),
        |proposal| proposal.services = (0..33).map(|index| format!("s{index}")).collect(),
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut changed = proposal();
        change(&mut changed);
        assert!(!access_proposal_valid(&changed), "{index}");
        assert_eq!(changed.validate(), Err(AgentAccessError::Invalid));
    }
}

#[test]
fn every_creation_origin_has_its_category() {
    use AgentCreationCategory as Category;
    let trigger = AgentCreationOrigin::Trigger {
        trigger_id: "trigger".into(),
        launch_id: "launch".into(),
        launching_actor: None,
    };
    let bridge = AgentCreationOrigin::ChannelBridge {
        bridge_id: "bridge".into(),
        partition_id: "partition".into(),
        generation: 1,
        source_reference: "source".into(),
    };
    for (origin, category) in [
        (AgentCreationOrigin::Manual, Category::Manual),
        (trigger, Category::Trigger),
        (bridge, Category::ChannelBridge),
        (AgentCreationOrigin::LegacyUnknown, Category::LegacyUnknown),
    ] {
        assert_eq!(origin.category(), category);
    }
}

#[test]
fn the_first_and_one_terminal_sample_are_kept() {
    let kept = |has_terminal| {
        Some(KeptSamples {
            operation_id: "op",
            request_sha256: "sha",
            has_terminal,
        })
    };
    assert_eq!(
        sample_use(kept(false), "op", "sha", true),
        SampleUse::Terminal
    );
    for (kept, operation, request, terminal) in [
        (kept(false), "op", "sha", false),
        (kept(true), "op", "sha", true),
        (kept(false), "other", "sha", true),
        (kept(false), "op", "other", true),
    ] {
        assert_eq!(
            sample_use(kept, operation, request, terminal),
            SampleUse::Drop
        );
    }

    let binding = RuntimeBinding {
        boot_id: None,
        runtime_id: "runtime".into(),
        runtime_version: "1".into(),
        provision_generation: Some(3),
        bound_at: AT.into(),
    };
    let observation = Observation {
        stage: Stage::PrepareRpc,
        code: Code::Transport,
        wire_retryable: None,
    };
    let sample = |attempt| WorkspacePrepareObservation::new(observation, attempt, Some(&binding));
    assert_eq!(sample(1).runtime_generation, Some(3));
    assert_eq!(
        sample(1).writer_sha256,
        cma_types::content_digest(&binding).ok()
    );
    let unbound = WorkspacePrepareObservation::new(observation, 1, None);
    assert_eq!(
        (unbound.runtime_generation, unbound.writer_sha256),
        (None, None)
    );
    let record = |slot: &mut _, operation: &str, attempt, terminal| {
        WorkspacePrepareObservations::record(
            slot,
            operation.into(),
            "sha".into(),
            sample(attempt),
            terminal,
        );
    };
    let mut slot = None;
    record(&mut slot, "op", 0, false);
    let first = slot.clone().unwrap();
    assert_eq!(
        (first.operation_id.as_str(), first.request_sha256.as_str()),
        ("op", "sha")
    );
    assert_eq!((&first.first, &first.terminal), (&sample(0), &None));
    record(&mut slot, "op", 1, false);
    record(&mut slot, "other", 2, true);
    assert_eq!(slot.as_ref(), Some(&first));
    record(&mut slot, "op", 3, true);
    let ended = slot.clone().unwrap();
    assert_eq!(
        (&ended.first, &ended.terminal),
        (&sample(0), &Some(sample(3)))
    );
    record(&mut slot, "op", 4, true);
    assert_eq!(slot, Some(ended));
    let mut slot = None;
    record(&mut slot, "op", 5, true);
    let both = slot.unwrap();
    assert_eq!(
        (&both.first, &both.terminal),
        (&sample(5), &Some(sample(5)))
    );
}

#[test]
fn a_receipt_without_a_startup_is_named_after_its_agent() {
    let receipt =
        |operation: &str| OriginalOpenReceipt::new(operation.into(), "ab01".repeat(16), AT.into());
    for agent in ["agt_1", "", "é", "agent:", ":open:v1", "a:open:v1"] {
        let own = format!("agent:{agent}:open:v1");
        let id = AgentId(agent.into());
        assert!(is_plain_open_operation(&own, agent), "{own}");
        assert!(receipt(&own).matches(&id, "any"));
        for wrong in [
            format!("{own}1"),
            format!("x{own}"),
            own[..own.len() - 1].to_owned(),
            own.replacen("agent", "Agent", 1),
            format!("agent:{agent}x:open:v1"),
            format!("agent:{agent}:open:v2"),
            String::new(),
        ] {
            assert!(!is_plain_open_operation(&wrong, agent), "{wrong}");
            assert!(!receipt(&wrong).matches(&id, "any"));
        }
    }
    let id = AgentId("agt_1".into());
    let mut undated = receipt("agent:agt_1:open:v1");
    undated.completed_at = "yesterday".into();
    assert!(!undated.matches(&id, "any"));
    let mut undigested = receipt("agent:agt_1:open:v1");
    undigested.request_sha256 = "AB01".repeat(16);
    assert!(!undigested.matches(&id, "any"));
}

#[test]
fn a_startup_gives_a_receipt_for_its_own_conversation() {
    assert!(startup_receipt_admitted(4, 4, 1));
    assert!(startup_receipt_admitted(5, 4, 1));
    assert!(!startup_receipt_admitted(3, 4, 1));
    assert!(!startup_receipt_admitted(4, 4, 0));

    let digest = "ab01".repeat(16);
    let startup = StartupFacts {
        operation_id: "start",
        originating_fence: 4,
        conversation_id: "conversation",
        derived_key: "key",
    };
    let receipt = ReceiptFacts {
        operation_id: "key",
        request_sha256: &digest,
        completed_at: Some(1),
        startup: Some(startup),
    };
    let own = |receipt| open_receipt_matches(receipt, "agent", "conversation");
    assert!(own(receipt));
    assert!(!open_receipt_matches(receipt, "agent", "other"));
    let changes: [fn(&mut ReceiptFacts<'_>, &mut StartupFacts<'_>); 7] = [
        |receipt, _| receipt.operation_id = "other",
        |receipt, _| receipt.request_sha256 = "ab01",
        |receipt, _| receipt.completed_at = None,
        |_, startup| startup.operation_id = " ",
        |_, startup| startup.originating_fence = 0,
        |_, startup| startup.conversation_id = "other",
        |_, startup| startup.derived_key = "other",
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let (mut receipt, mut startup) = (receipt, startup);
        change(&mut receipt, &mut startup);
        receipt.startup = Some(startup);
        assert!(!own(receipt), "{index}");
    }
    let mut blank = receipt;
    blank.startup = Some(StartupFacts {
        conversation_id: " ",
        ..startup
    });
    assert!(!open_receipt_matches(blank, "agent", " "));

    let agent_id = AgentId("agt_1".into());
    let key = |operation: &str, fence| {
        DeterministicKeyTree::new(agent_id.as_str(), operation, fence)
            .supervisor_operation_key("open_agent_complete")
            .as_str()
            .to_owned()
    };
    let ready = |effect_key, authority_fence, runtime_generation| AgentStartupReady {
        agent_id: agent_id.clone(),
        effect_key,
        open_request_sha256: digest.clone(),
        authority_fence,
        runtime_generation,
        conversation_id: "conversation".into(),
        worktree_path: "/home".into(),
        worktree_branch: "cma/wt-1".into(),
        worktree_base_commit: "base".into(),
    };
    let open = |fence, ready: &AgentStartupReady, at: &str| {
        OriginalOpenReceipt::from_startup("start".into(), fence, ready, at.into())
    };
    let opened = open(4, &ready(key("start", 4), 4, 1), AT).unwrap();
    assert_eq!(
        opened.startup_evidence(),
        Some(("start", 4, "conversation"))
    );
    assert!(opened.matches(&agent_id, "conversation"));
    assert!(!opened.matches(&AgentId("agt_2".into()), "conversation"));
    assert!(open(0, &ready(key("start", 0), 4, 1), AT).is_none());
    assert!(open(4, &ready(key("start", 4), 3, 1), AT).is_none());
    assert!(open(4, &ready(key("start", 4), 4, 0), AT).is_none());
    assert!(open(4, &ready(key("start", 3), 4, 1), AT).is_none());
    assert!(open(4, &ready(key("start", 4), 4, 1), "yesterday").is_none());
}

#[test]
fn held_bindings_are_shown_only_with_the_capability() {
    struct Source(AtomicUsize);
    #[async_trait::async_trait]
    impl BindingHoldSource for Source {
        async fn observe(
            &self,
            principal: &SubjectId,
        ) -> Result<BindingHoldOverview, BindingDiagnosticsError> {
            assert_eq!(principal.as_str(), "admin");
            self.0.fetch_add(1, Ordering::SeqCst);
            Err(BindingDiagnosticsError::Unavailable)
        }
    }
    let source = Arc::new(Source(AtomicUsize::new(0)));
    let service = BindingDiagnosticsService::new(source.clone());
    let read = |capabilities: &[Capability]| {
        let caller = Caller::new(
            SubjectId::new("admin"),
            Authorization::new(capabilities.iter().copied()),
        );
        let mut answer = std::pin::pin!(service.read(&caller));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        match std::future::Future::poll(answer.as_mut(), &mut context) {
            std::task::Poll::Ready(answer) => answer.unwrap_err(),
            std::task::Poll::Pending => unreachable!("the source answers at once"),
        }
    };
    for refused in [
        &[][..],
        &[Capability::UseOwnSandboxes, Capability::ControlAnySandbox],
    ] {
        assert!(matches!(read(refused), BindingDiagnosticsError::Forbidden));
    }
    assert_eq!(source.0.load(Ordering::SeqCst), 0);
    assert!(matches!(
        read(&[Capability::ReadAllSandboxes]),
        BindingDiagnosticsError::Unavailable
    ));
    assert_eq!(source.0.load(Ordering::SeqCst), 1);
}

#[test]
fn a_live_fragment_shows_only_the_length_of_its_text() {
    let fragment = AgentLiveFragment {
        agent_id: AgentId("agt_1".into()),
        runtime_generation: 1,
        turn_sequence: 2,
        after_seq: 3,
        message_id: "message".into(),
        kind: AgentLiveFragmentKind::Thought,
        delta: "private words".into(),
    };
    let shown = format!("{fragment:?}");
    assert!(shown.contains("delta_bytes: 13") && shown.contains("Thought"));
    assert!(!shown.contains("private"));
}
