use super::*;
use crate::config::RuntimeConfig;
use crate::mutation_journal::HistoricalAgentRemoval;
use crate::mutation_journal::Operation;
use crate::mutation_ledger::{
    Descendants, Mutation, MutationEntry, MutationLifetime, MutationOutcome, MutationScope,
};
use crate::mutation_store::{Begin, Store};
use layer3_adapter::wire::v4::{MutationRefusal, PurgeAgentSlotPayload, PurgeAgentSlotReceipt};
use layer3_adapter::wire::{FencedReceipt, FencedRequest};
use layer3_adapter::{AgentCloseRequest, AgentSlot};
use sha2::{Digest, Sha256};

struct Fixture(RuntimeConfig);
impl Fixture {
    fn new() -> Self {
        Self(RuntimeConfig::for_test(
            std::env::temp_dir().canonicalize().unwrap().join(format!(
                "cma-recovery-confirmation-{}",
                uuid::Uuid::new_v4()
            )),
        ))
    }
    async fn ticket(&self, agent: &str) -> Ticket {
        let operation = Operation::close_agent(&AgentCloseRequest::new(
            format!("agent:{agent}:close:v1"),
            AgentSlot::new(agent),
        ));
        let store = Store::new(self.0.clone(), None);
        store
            .admit(1, std::slice::from_ref(&operation))
            .await
            .unwrap();
        match store
            .begin::<HistoricalAgentRemoval>(&operation)
            .await
            .unwrap()
        {
            Begin::New(ticket) | Begin::Started(ticket) => ticket,
            other => panic!("expected pending ticket: {other:?}"),
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for path in [&self.0.home, &self.0.state_root, &self.0.checkpoint_root] {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

impl Fixture {
    fn bind_home(&mut self) {
        self.0.home_identity = Some("a".repeat(43));
        std::fs::create_dir_all(&self.0.home).unwrap();
        std::fs::create_dir_all(&self.0.state_root).unwrap();
        crate::persistent_home::initialize(&self.0).unwrap();
    }

    async fn indexed(&self, create: bool) -> (Store, Arc<Ledger>) {
        let ledger = Arc::new(
            Ledger::open(
                self.0.state_root.join("indexed"),
                self.0.clone(),
                create,
                32_768,
            )
            .await
            .unwrap(),
        );
        (
            Store::new(self.0.clone(), Some(Arc::clone(&ledger))),
            ledger,
        )
    }
}

async fn close_indexed(store: Store, ledger: Arc<Ledger>) {
    drop(store);
    Arc::try_unwrap(ledger).ok().unwrap().close().await.unwrap();
}

fn purge() -> (PurgeAgentSlotPayload, Mutation) {
    let request = PurgeAgentSlotPayload {
        rt_op_id: "c".repeat(64),
        slot: AgentSlot::new("slot"),
        worktree: None,
    };
    let mutation = Mutation {
        scope: MutationScope::AgentSlot {
            workspace: "workspace".into(),
            slot: "slot".into(),
        },
        action: "purge_agent_slot",
        rt_op_id: request.rt_op_id.clone(),
        originating_fence: 1,
        fingerprint: Sha256::digest(serde_json::to_vec(&request).unwrap()).into(),
        descendants: Descendants::Preserve,
        lifetime: MutationLifetime::Home,
        historical_workspace: None,
        historical_worktree: None,
    };
    (request, mutation)
}

#[tokio::test]
async fn v4_a2_contract_consumes_exact_ws0_types() {
    use layer3_adapter::wire::v4::{
        MutationProvenance, OpenAgentCompleteReceipt, OpenAgentCompleteResponse,
        PurgeAgentSlotRequest, PurgeAgentSlotResponse, RuntimeIdentity,
    };

    let mut fixture = Fixture::new();
    fixture.bind_home();
    let (store, ledger) = fixture.indexed(true).await;
    let (payload, mutation) = purge();
    let provenance = MutationProvenance {
        originating_fence: mutation.originating_fence,
        runtime: RuntimeIdentity {
            sandbox_id: fixture.0.sandbox_id.clone(),
            generation: fixture.0.generation,
            home_identity: fixture.0.home_identity.clone().unwrap(),
            boot_id: "b".repeat(32),
        },
        workspace_id: Some("workspace".into()),
    };
    let request: PurgeAgentSlotRequest = FencedRequest::new_v4(1, payload, provenance.clone());
    let decoded: PurgeAgentSlotRequest =
        serde_json::from_slice(&serde_json::to_vec(&request).unwrap()).unwrap();
    assert_eq!(decoded.provenance, Some(provenance));
    let ledger_ref = store.mutation_ledger().unwrap();
    let permit = ledger_ref
        .admit_mutation(request.authority_fence, mutation)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger_ref.begin_mutation(&permit).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    let response: PurgeAgentSlotResponse = FencedReceipt::new(
        permit.accepted_fence(),
        PurgeAgentSlotReceipt {
            rt_op_id: request.request.rt_op_id,
            slot: request.request.slot,
        },
    );
    let receipt = serde_json::to_value(response.receipt).unwrap();
    ledger_ref
        .finish_mutation(
            &permit,
            MutationOutcome::Completed {
                receipt: receipt.clone(),
            },
        )
        .await
        .unwrap()
        .unwrap();
    let MutationEntry::Settled(MutationOutcome::Completed { receipt: retained }) =
        ledger_ref.begin_mutation(&permit).await.unwrap().unwrap()
    else {
        panic!("expected a retained purge receipt");
    };
    assert_eq!(retained, receipt);
    let open_receipt: OpenAgentCompleteReceipt = serde_json::from_value(serde_json::json!({
        "rt_op_id": "d".repeat(64),
        "resources": {
            "agent_id": "slot", "worktree_path": "/test/worktree", "branch": "test",
            "base_commit": "a".repeat(40), "home": "/test/agent"
        },
        "conversation_id": "test-conversation"
    }))
    .unwrap();
    let (_, mut mutation) = purge();
    mutation.rt_op_id.clone_from(&open_receipt.rt_op_id);
    mutation.action = "open_agent_complete";
    mutation.lifetime = MutationLifetime::Runtime {
        boot_id: "b".repeat(32),
    };
    mutation.fingerprint = Sha256::digest(b"synthetic open payload").into();
    let opening = ledger_ref
        .admit_mutation(2, mutation.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger_ref.begin_mutation(&opening).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    ledger_ref
        .finish_mutation(
            &opening,
            MutationOutcome::Completed {
                receipt: serde_json::to_value(&open_receipt).unwrap(),
            },
        )
        .await
        .unwrap()
        .unwrap();
    let takeover = ledger_ref
        .admit_mutation(3, mutation)
        .await
        .unwrap()
        .unwrap();
    let MutationEntry::Settled(MutationOutcome::Completed { receipt }) =
        ledger_ref.begin_mutation(&takeover).await.unwrap().unwrap()
    else {
        panic!("expected a retained open receipt");
    };
    let open: OpenAgentCompleteResponse = FencedReceipt::new(
        takeover.accepted_fence(),
        serde_json::from_value(receipt).unwrap(),
    );
    assert_eq!(open.receipt, open_receipt);
    assert_eq!(open.authority_fence, 3);
    close_indexed(store, ledger).await;
}

#[tokio::test]
async fn v4_a2_replay_checks_fence_before_effect() {
    let mut fixture = Fixture::new();
    fixture.bind_home();
    let (store, ledger) = fixture.indexed(true).await;
    let (_, mutation) = purge();
    let ledger_ref = store.mutation_ledger().unwrap();
    let old = ledger_ref
        .admit_mutation(1, mutation.clone())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger_ref.begin_mutation(&old).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    let effect = fixture.0.home.join("effect");
    let published = effect.clone();
    store
        .publish_mutation(&old, move || {
            std::fs::write(published, b"published once").unwrap();
            Ok(())
        })
        .await
        .unwrap()
        .unwrap();
    // The physical commit survived, but the process stopped before saving its receipt.
    close_indexed(store, ledger).await;

    let (store, ledger) = fixture.indexed(false).await;
    let ledger_ref = store.mutation_ledger().unwrap();
    let current = ledger_ref
        .admit_mutation(2, mutation.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(current.accepted_fence(), 2);
    let refusal = MutationRefusal::StaleFence { current_fence: 2 };
    assert_eq!(
        store
            .publish_mutation(&old, || -> Result<()> { panic!("stale publisher ran") })
            .await
            .unwrap(),
        Err(refusal.clone())
    );
    assert!(matches!(
        ledger_ref.begin_mutation(&current).await.unwrap().unwrap(),
        MutationEntry::Started
    ));
    let retained = effect.clone();
    store
        .publish_mutation(&current, move || {
            assert_eq!(std::fs::read(retained).unwrap(), b"published once");
            Ok(())
        })
        .await
        .unwrap()
        .unwrap();
    let receipt = serde_json::json!({"rt_op_id": mutation.rt_op_id, "slot": "slot"});
    ledger_ref
        .finish_mutation(
            &current,
            MutationOutcome::Completed {
                receipt: receipt.clone(),
            },
        )
        .await
        .unwrap()
        .unwrap();
    let mut conflicting = mutation.clone();
    conflicting.fingerprint = [0; 32];
    assert_eq!(
        ledger_ref
            .admit_mutation(1, conflicting.clone())
            .await
            .unwrap()
            .unwrap_err(),
        refusal
    );
    assert_eq!(
        ledger_ref
            .admit_mutation(2, conflicting)
            .await
            .unwrap_err()
            .code,
        "runtime_mutation_replay_mismatch"
    );
    assert!(matches!(
        ledger_ref.begin_mutation(&current).await.unwrap().unwrap(),
        MutationEntry::Settled(MutationOutcome::Completed { receipt: observed }) if observed == receipt
    ));
    assert_eq!(std::fs::read(effect).unwrap(), b"published once");
    close_indexed(store, ledger).await;
}

#[tokio::test]
async fn v4_a2_legacy_path_is_absent() {
    let mut fixture = Fixture::new();
    fixture.bind_home();
    let (store, ledger) = fixture.indexed(true).await;
    let (_, mutation) = purge();
    let ledger_ref = store.mutation_ledger().unwrap();
    let permit = ledger_ref
        .admit_mutation(1, mutation)
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ledger_ref.begin_mutation(&permit).await.unwrap().unwrap(),
        MutationEntry::New
    ));
    let legacy = Store::new(fixture.0.clone(), None);
    let error = legacy
        .publish_mutation(&permit, || -> Result<()> {
            panic!("legacy storage authorized a fenced effect")
        })
        .await
        .unwrap_err();
    assert_eq!(error.code, "runtime_mutation_ledger_required");
    assert!(!fixture.0.state_root.join("runtime-mutations").exists());
    assert!(matches!(
        ledger_ref.begin_mutation(&permit).await.unwrap().unwrap(),
        MutationEntry::Started
    ));
    close_indexed(store, ledger).await;
}

#[tokio::test]
async fn uncommitted_ticket_preserves_ledger_format_worker_and_unknown_failures() {
    let fixture = Fixture::new();
    for code in [
        "mutation_ledger_storage_hold",
        "mutation_ledger_format_hold",
        "mutation_ledger_busy",
        "mutation_ledger_writer_held",
        "mutation_ledger_invalid",
        "mutation_journal_corrupt",
        "unexpected_permanent_failure",
    ] {
        let (ticket, terminal) = fixture.ticket("pending").await.track_terminal();
        drop(ticket);
        let result: Result<()> = Err(RuntimeError::rejected(code, "fixed test detail"));
        let error = terminal.absorb(result).unwrap_err();
        assert_eq!(error.code, code);
        assert_eq!(error.detail, "fixed test detail");
        assert!(!error.retryable);
    }
    // Every prior attempt still returned this Started operation, with no receipt.
    drop(fixture.ticket("pending").await);
}

#[tokio::test]
async fn durable_failure_confirmation_belongs_only_to_its_exact_ticket() {
    let fixture = Fixture::new();
    let (finished, confirmed) = fixture.ticket("finished").await.track_terminal();
    let (pending, unconfirmed) = fixture.ticket("pending").await.track_terminal();
    let error = RuntimeError::rejected("effect_failed", "durable effect failure");
    finished.fail(&error).await.unwrap();
    confirmed.absorb::<()>(Err(error.clone())).unwrap();
    drop(pending);
    assert_eq!(
        unconfirmed.absorb::<()>(Err(error)).unwrap_err().code,
        "effect_failed"
    );
    drop(fixture.ticket("pending").await);
}

#[tokio::test]
async fn rejected_terminal_encoding_does_not_confirm_a_recovery_result() {
    let fixture = Fixture::new();
    let (ticket, terminal) = fixture.ticket("pending").await.track_terminal();
    let error = RuntimeError::unavailable("effect_retry", "not a terminal result");
    let failure = ticket.fail(&error).await.unwrap_err();
    let code = failure.code.clone();
    assert_eq!(terminal.absorb::<()>(Err(failure)).unwrap_err().code, code);
    drop(fixture.ticket("pending").await);
}
