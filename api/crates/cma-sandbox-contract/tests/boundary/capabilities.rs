use cma_runtime_wire::{
    agent_capacity_recovery::{
        CapacityRecoveryConfirmation, CapacityRecoveryError, CapacityRecoveryRequest,
        ConfirmedAgentState, RetainedAgentTarget, RetainedOutputBoundary,
    },
    browser::{BrowserReceipt, BrowserRequest},
    browser_control::{BrowserControlCommand, BrowserControlRequest},
    runtime::RuntimeHandle,
    stale_turn::{StaleTurnHold, StaleTurnTarget},
    wire::v4::StaleTurnStopRequest,
    AgentSlot,
};
use cma_sandbox_contract::{
    browser::BrowserAdapter,
    capacity_recovery::{CapacityRecoveryConnection, RecoveryChannel},
    stale_turn::{StaleTurnEvidence, StaleTurnProducer},
};
use std::{
    future::Future,
    task::{Context, Poll, Waker},
};

struct Port;

#[async_trait::async_trait]
impl BrowserAdapter for Port {
    async fn browser(
        &self,
        _handle: &RuntimeHandle,
        _request: &BrowserRequest,
    ) -> cma_sandbox_contract::error::Result<BrowserReceipt> {
        panic!("the default browser control path called the effect")
    }
}

#[async_trait::async_trait]
impl StaleTurnProducer for Port {
    async fn observe_stale_turn_seal(
        &self,
        _target: &StaleTurnTarget,
        _max_evidence_bytes: usize,
    ) -> Result<StaleTurnEvidence, StaleTurnHold> {
        panic!("the default stop path called the producer")
    }
}

fn ready<T>(future: impl Future<Output = T>) -> T {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("the default port performed an effect"),
    }
}

#[test]
fn default_capabilities_keep_their_closed_refusals_without_dispatch() {
    let runtime = RuntimeHandle::new("retained-runtime");
    let browser = BrowserControlRequest {
        sandbox_id: "sandbox".into(),
        runtime_generation: 1,
        boot_id: "boot".into(),
        agent_id: AgentSlot::new("agent"),
        context_id: None,
        actor: "actor".into(),
        client_id: "client".into(),
        command: BrowserControlCommand::Status,
        operation_id: None,
        expected_revision: None,
        lease_token: None,
        input: None,
    };
    let port: &dyn BrowserAdapter = &Port;
    assert_eq!(
        ready(port.browser_control(&runtime, &browser)),
        Err(cma_sandbox_contract::error::AdapterError::Unsupported("browser control is unavailable".into()))
    );

    let stale = StaleTurnStopRequest {
        rt_op_id: "op".into(),
        target: StaleTurnTarget {
            sandbox_id: "sandbox".into(),
            slot: AgentSlot::new("agent"),
            runtime,
            runtime_boot: "boot".into(),
            runtime_generation: 1,
            conversation_id: "retained".into(),
            conversation_generation: 1,
            command_id: "command".into(),
            operation_sequence: 5,
            turn_sequence: 4,
            writer_epoch: 3,
            stream_id: Some("stream".into()),
        },
    };
    let port: &dyn StaleTurnProducer = &Port;
    assert!(matches!(
        ready(port.decline_unwritten(&stale, 128)),
        Err(StaleTurnHold::Unsupported)
    ));
    assert!(matches!(
        ready(port.request_stale_turn_stop(&stale)),
        Err(StaleTurnHold::Unsupported)
    ));
}

struct Channel(Option<&'static str>);

impl RecoveryChannel for Channel {
    type Channel = Self;

    fn conversation_id(&self) -> Option<&str> {
        self.0
    }

    fn into_channel(self) -> Self {
        self
    }
}

#[test]
fn recovery_preserves_the_verified_channel_and_the_first_refusal() {
    let request = CapacityRecoveryRequest {
        operation_key: "capacity-recovery:fixture".into(),
        writer_fence: 7,
        challenge: "f".repeat(32),
        target: RetainedAgentTarget {
            sandbox_id: "sandbox".into(),
            agent_id: "agent".into(),
            runtime: RuntimeHandle::new("retained-runtime"),
            boot_id: "b".repeat(32),
            provision_generation: 9,
            home_identity: "h".repeat(43),
            conversation_id: "retained-native".into(),
            conversation_generation: 2,
            original_open_operation: "agent:agent:open:v1".into(),
            original_open_sha256: "c".repeat(64),
            active_turn: None,
        },
    };
    let confirmation = CapacityRecoveryConfirmation {
        request: request.clone(),
        native_state: ConfirmedAgentState::Idle,
        output: RetainedOutputBoundary {
            stream_id: "retained-output".into(),
            acknowledged_through: 12,
            first_retained: 13,
            observed_through: 15,
        },
    };
    let accepted = CapacityRecoveryConnection::verified(
        &request,
        Channel(Some("retained-native")),
        confirmation.clone(),
    )
    .unwrap();
    assert_eq!(accepted.confirmation(), &confirmation);
    let (channel, retained) = accepted.into_parts();
    assert_eq!(channel.0, Some("retained-native"));
    assert_eq!(confirmation, retained);
    for id in [None, Some("other")] {
        assert!(matches!(
            CapacityRecoveryConnection::verified(&request, Channel(id), confirmation.clone()),
            Err(CapacityRecoveryError::IdentityConflict)
        ));
    }
    let mut unconfirmed = confirmation;
    unconfirmed.output.first_retained += 1;
    let refusal = unconfirmed.validate_for(&request).unwrap_err();
    let actual = CapacityRecoveryConnection::verified(&request, Channel(None), unconfirmed);
    assert_eq!(actual.err(), Some(refusal));
}

#[test]
fn capacity_recovery_binds_the_exact_observed_channel() {
    use cma_sandbox_contract::capacity_recovery::channel_identity_matches;
    assert!(!channel_identity_matches(None, ""));
    assert!(!channel_identity_matches(Some("retained-a"), "retained-b"));
    assert!(!channel_identity_matches(Some("retained-a "), "retained-a"));
    assert!(channel_identity_matches(Some("retained-a"), "retained-a"));
}
