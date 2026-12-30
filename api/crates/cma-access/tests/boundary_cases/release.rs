use std::sync::Mutex;

use cma_access::{
    release::{issue_release, ReleaseIssuance},
    revocations::{ExecutionError, ExecutionResult},
};
use cma_runtime_wire::resource_execution_protocol as wire;

struct Ledger {
    refusals: [Option<ExecutionError>; 3],
    calls: Mutex<Vec<&'static str>>,
}

#[async_trait::async_trait]
impl ReleaseIssuance for Ledger {
    type Authority = wire::ExecutionBasisV1;

    fn require_admitting(&self, _: &Self::Authority) -> ExecutionResult<()> {
        self.calls.lock().unwrap().push("admitting");
        self.refusals[0].clone().map_or(Ok(()), Err)
    }

    async fn validate_live(&self, _: &Self::Authority) -> ExecutionResult<()> {
        self.calls.lock().unwrap().push("live");
        self.refusals[1].clone().map_or(Ok(()), Err)
    }

    fn basis<'a>(&self, authority: &'a Self::Authority) -> &'a wire::ExecutionBasisV1 {
        self.calls.lock().unwrap().push("basis");
        authority
    }

    async fn issue(
        &self,
        _: &Self::Authority,
        permit: &wire::ReleasePermitV1,
    ) -> ExecutionResult<wire::ReleasePermitV1> {
        self.calls.lock().unwrap().push("store");
        self.refusals[2].clone().map_or_else(
            || {
                let mut issued = permit.clone();
                issued.sequence = wire::Generation::new(2).unwrap();
                Ok(issued)
            },
            Err,
        )
    }
}

fn permit() -> wire::ReleasePermitV1 {
    let opaque = |value| wire::OpaqueId::new(value).unwrap();
    let proof = wire::Digest::new(&"c".repeat(64)).unwrap();
    let receiver = wire::ReceiverKey {
        kind: wire::ReceiverKind::ReleaseProducer,
        instance: opaque("producer"),
        incarnation: proof.clone(),
        boot: opaque("boot"),
    };
    wire::ReleasePermitV1 {
        protocol: 1,
        release: wire::ReleaseKey {
            response_id: opaque("response"),
            content_fingerprint: proof.clone(),
            receiver: receiver.clone(),
        },
        basis: wire::ExecutionBasisV1::IndependentOwner {
            owner: proof.clone(),
            actor: proof.clone(),
            target_ancestry: proof.clone(),
            capability: wire::ProtectedCapability::ReadDetails,
        },
        registration: proof,
        challenge: wire::ReceiverChallengeV1 {
            protocol: 1,
            receiver,
            nonce: opaque("nonce"),
            created_tick_ms: 3,
            deadline_tick_ms: 7,
        },
        sequence: wire::Generation::new(1).unwrap(),
    }
}

#[tokio::test]
async fn release_preserves_refusal_order_and_returns_the_store_issued_permit() {
    let permit = permit();
    let authority = permit.basis.clone();
    let mut invalid = permit.clone();
    invalid.protocol = 0;
    let mut other = permit.clone();
    other.basis = wire::ExecutionBasisV1::IndependentOwner {
        owner: wire::Digest::new(&"d".repeat(64)).unwrap(),
        actor: permit.registration.clone(),
        target_ancestry: permit.registration.clone(),
        capability: wire::ProtectedCapability::ReadDetails,
    };
    for (refusals, attempted, calls, expected) in [
        (
            [
                Some(ExecutionError::Disabled),
                Some(ExecutionError::Unavailable),
                None,
            ],
            &invalid,
            vec!["admitting"],
            Some(ExecutionError::Disabled),
        ),
        (
            [None, Some(ExecutionError::Unavailable), None],
            &invalid,
            vec!["admitting", "live"],
            Some(ExecutionError::Unavailable),
        ),
        (
            [None, None, None],
            &invalid,
            vec!["admitting", "live"],
            Some(ExecutionError::Protocol(wire::ProtocolError::Unsupported)),
        ),
        (
            [None, None, None],
            &other,
            vec!["admitting", "live", "basis"],
            Some(ExecutionError::AuthorityChanged),
        ),
        (
            [None, None, Some(ExecutionError::Unknown)],
            &permit,
            vec!["admitting", "live", "basis", "store"],
            Some(ExecutionError::Unknown),
        ),
        (
            [None, None, None],
            &permit,
            vec!["admitting", "live", "basis", "store"],
            None,
        ),
    ] {
        let ledger = Ledger {
            refusals,
            calls: Mutex::new(vec![]),
        };
        let result = issue_release(&ledger, &authority, attempted).await;
        assert_eq!(*ledger.calls.lock().unwrap(), calls);
        match expected {
            Some(expected) => assert_eq!(result.err(), Some(expected)),
            None => {
                let issued = result.unwrap();
                assert_eq!(issued.wire().sequence.get(), 2);
                assert_eq!(issued.wire().basis, authority);
                assert_eq!(issued.wire().release.response_id.as_str(), "response");
            }
        }
    }
}
