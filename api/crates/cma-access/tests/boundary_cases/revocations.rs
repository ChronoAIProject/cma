use std::{
    collections::{BTreeSet, VecDeque},
    sync::Mutex,
    time::{Duration, UNIX_EPOCH},
};

use cma_access::{
    revocations::{
        unix_millis, EffectEvidence, ExecutionError, ExecutionResult, FrozenRevocation,
        ResourceRevocationService, RevocationEffect, RevocationLedger, RevocationMember,
        RevocationRecord, RevocationStage,
    },
    CallerContext,
};
use cma_runtime_wire::resource_execution_protocol as wire;
use cma_types::{
    resource_access::{CredentialContext, CredentialSource, ResourceActor, ResourceSelector},
    Authorization, Caller, SandboxId, SubjectId,
};

const OPERATION: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const ORIGIN: &str = "2222222222222222222222222222222222222222222222222222222222222222";

struct Operation {
    key: wire::RevocationKeyV1,
    selector: ResourceSelector,
    members: u32,
    erased: BTreeSet<u32>,
    receipt: Option<u32>,
    revision: u64,
}

fn operation(members: u32, erased: &[u32], receipt: Option<u32>) -> Operation {
    Operation {
        key: wire::RevocationKeyV1 {
            operation_id: wire::Digest::new(OPERATION).unwrap(),
            family: wire::GrantFamilyKey {
                origin: wire::Digest::new(ORIGIN).unwrap(),
                share_id: wire::OpaqueId::new("share").unwrap(),
                generation: wire::Generation::new(1).unwrap(),
            },
            watermark: wire::Generation::new(2).unwrap(),
        },
        selector: ResourceSelector::Sandbox {
            sandbox_id: SandboxId("sandbox".into()),
        },
        members,
        erased: erased.iter().copied().collect(),
        receipt,
        revision: 5,
    }
}

impl RevocationRecord for Operation {
    type Intent = u64;
    type Receipt = u32;

    fn frozen(&self) -> FrozenRevocation<'_, u64> {
        FrozenRevocation {
            intent: &self.revision,
            key: &self.key,
            epoch: wire::Generation::new(1).unwrap(),
            members: self.members,
            frozen_at_unix_ms: 0,
            deadline_unix_ms: 100,
        }
    }

    fn selector(&self) -> &ResourceSelector {
        &self.selector
    }
    fn expected_revision(&self) -> u64 {
        self.revision
    }
    fn erased_ordinals(&self) -> &BTreeSet<u32> {
        &self.erased
    }
    fn receipt(&self) -> Option<&u32> {
        self.receipt.as_ref()
    }
    fn validate(&self) -> ExecutionResult<()> {
        Ok(())
    }
    fn next_retained_ordinal(&self, after: u32) -> Option<u32> {
        (after + 1..=self.members).find(|ordinal| !self.erased.contains(ordinal))
    }
    fn deadline_exceeded_at(&self, now: u64) -> ExecutionResult<bool> {
        Ok(self.receipt.is_none() && now >= 100)
    }
}

struct Member {
    ordinal: u32,
    stopped: bool,
}

impl RevocationMember<Operation> for Member {
    fn ordinal(&self) -> u32 {
        self.ordinal
    }
    fn epoch(&self) -> wire::Generation {
        wire::Generation::new(1).unwrap()
    }
    fn completed(&self) -> bool {
        self.stopped
    }
    fn check_barrier(&self, _: &Operation) -> ExecutionResult<()> {
        Ok(())
    }
    fn registration(&self) -> &wire::Digest {
        unreachable!()
    }
    fn basis(&self) -> &wire::ExecutionBasisV1 {
        unreachable!()
    }
    fn key(&self) -> &wire::MemberKey {
        unreachable!()
    }
    fn effect_count(&self) -> u32 {
        0
    }
}

struct Effect;

impl RevocationEffect for Effect {
    fn validate(&self) -> ExecutionResult<()> {
        unreachable!()
    }
    fn evidence(&self) -> EffectEvidence<'_> {
        unreachable!()
    }
}

struct Script {
    reads: Mutex<VecDeque<ExecutionResult<Operation>>>,
    pages: Mutex<VecDeque<Vec<Member>>>,
}

#[async_trait::async_trait]
impl RevocationLedger for &Script {
    type Operation = Operation;
    type Member = Member;
    type Effect = Effect;
    type Command = ();

    async fn begin(&self, _: &CallerContext, _: Option<&str>, _: ()) -> ExecutionResult<Operation> {
        panic!("status is read-only")
    }

    async fn current(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        selector: &ResourceSelector,
        id: &wire::Digest,
    ) -> ExecutionResult<Operation> {
        assert_eq!(context.caller.subject, SubjectId::new("owner"));
        assert_eq!(credential, Some("credential"));
        assert_eq!(
            *selector,
            ResourceSelector::Sandbox {
                sandbox_id: SandboxId("sandbox".into())
            }
        );
        assert_eq!(id.as_str(), OPERATION);
        self.reads
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected current read")
    }

    async fn frozen_members(
        &self,
        id: &wire::Digest,
        after: u32,
        limit: u32,
    ) -> ExecutionResult<Vec<Member>> {
        assert_eq!(id.as_str(), OPERATION);
        assert_eq!(after, 0);
        assert_eq!(limit, 32);
        Ok(self
            .pages
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected evidence read"))
    }

    async fn effects_for(&self, _: &wire::Digest, _: u32, _: u32) -> ExecutionResult<Vec<Effect>> {
        panic!("test members record no effects")
    }
}

async fn status(
    reads: Vec<ExecutionResult<Operation>>,
    pages: Vec<Vec<Member>>,
) -> ExecutionResult<cma_access::revocations::RevocationStatus<u32>> {
    let ledger = Script {
        reads: Mutex::new(reads.into()),
        pages: Mutex::new(pages.into()),
    };
    let selector = ResourceSelector::Sandbox {
        sandbox_id: SandboxId("sandbox".into()),
    };
    let subject = SubjectId::new("owner");
    let caller = CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(subject.clone(), Authorization::none()),
        credential: CredentialContext {
            issuer: "issuer".into(),
            subject: subject.clone(),
            credential_id: "credential".into(),
        },
        actor: ResourceActor::Human { subject },
        memberships: vec![],
    };
    let service = ResourceRevocationService::new(&ledger);
    let result = service
        .status(&caller, Some("credential"), &selector, OPERATION)
        .await;
    assert!(ledger.reads.lock().unwrap().is_empty());
    assert!(ledger.pages.lock().unwrap().is_empty());
    result
}

#[tokio::test]
async fn status_requires_a_complete_cohort_before_publishing_receipt() {
    for (completed, receipt, stage) in [
        (false, None, Some(RevocationStage::Pending)),
        (true, None, Some(RevocationStage::EvidenceReceived)),
        (false, Some(57), None),
        (true, Some(57), Some(RevocationStage::Effective)),
    ] {
        let result = status(
            vec![
                Ok(operation(1, &[], receipt)),
                Ok(operation(1, &[], receipt)),
            ],
            vec![vec![Member {
                ordinal: 1,
                stopped: completed,
            }]],
        )
        .await;
        if let Some(stage) = stage {
            let result = result.unwrap();
            assert_eq!(result.stage, stage);
            assert_eq!(result.participants, 1);
            assert_eq!(result.stopped, u32::from(completed));
            assert_eq!(result.receipt, receipt);
            assert_eq!(result.share_id, "share");
            assert_eq!(result.expected_revision, 5);
        } else {
            assert_eq!(result.err(), Some(ExecutionError::EvidenceMismatch));
        }
    }
}

#[tokio::test]
async fn status_rechecks_owner_even_when_the_evidence_page_is_invalid() {
    let page = |size| {
        (1..=size)
            .map(|ordinal| Member {
                ordinal,
                stopped: true,
            })
            .collect()
    };
    let result = status(
        vec![Ok(operation(32, &[], None)), Ok(operation(32, &[], None))],
        vec![page(32)],
    )
    .await
    .unwrap();
    assert_eq!(result.stopped, 32);
    for size in [0, 33] {
        assert_eq!(
            status(
                vec![Ok(operation(32, &[], None)), Ok(operation(32, &[], None))],
                vec![page(size)]
            )
            .await
            .err(),
            Some(ExecutionError::Corrupt)
        );
        assert_eq!(
            status(
                vec![
                    Ok(operation(32, &[], None)),
                    Err(ExecutionError::AuthorityChanged)
                ],
                vec![page(size)]
            )
            .await
            .err(),
            Some(ExecutionError::AuthorityChanged)
        );
    }
}

#[tokio::test]
async fn status_retries_only_monotone_erasure_of_the_same_operation() {
    let result = status(
        vec![
            Ok(operation(1, &[], Some(57))),
            Ok(operation(1, &[1], Some(57))),
            Ok(operation(1, &[1], Some(57))),
        ],
        vec![
            vec![Member {
                ordinal: 1,
                stopped: true,
            }],
            vec![],
        ],
    )
    .await
    .unwrap();
    assert_eq!(result.stage, RevocationStage::Effective);
    assert_eq!(result.stopped, 1);
    assert_eq!(result.receipt, Some(57));

    let mut changed = operation(1, &[], None);
    changed.revision += 1;
    assert_eq!(
        status(
            vec![Ok(operation(1, &[], None)), Ok(changed)],
            vec![vec![Member {
                ordinal: 1,
                stopped: false
            }]],
        )
        .await
        .err(),
        Some(ExecutionError::EvidenceMismatch)
    );

    assert_eq!(
        status(
            vec![
                Ok(operation(1, &[1], Some(57))),
                Ok(operation(1, &[], Some(57)))
            ],
            vec![vec![]],
        )
        .await
        .err(),
        Some(ExecutionError::EvidenceMismatch)
    );
}

#[test]
fn clock_uses_the_signed_millisecond_storage_range() {
    assert_eq!(
        unix_millis(UNIX_EPOCH - Duration::from_millis(1)),
        Err(ExecutionError::Unavailable)
    );
    assert_eq!(unix_millis(UNIX_EPOCH), Ok(0));
    assert_eq!(
        unix_millis(UNIX_EPOCH + Duration::from_millis(9_223_372_036_854_775_807)),
        Ok(9_223_372_036_854_775_807)
    );
    assert_eq!(
        unix_millis(UNIX_EPOCH + Duration::from_millis(9_223_372_036_854_775_808)),
        Err(ExecutionError::Unavailable)
    );
}
