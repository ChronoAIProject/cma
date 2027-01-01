use std::{
    collections::{BTreeSet, VecDeque},
    sync::Mutex,
    time::{Duration, UNIX_EPOCH},
};

use cma_access::{
    CallerContext,
    revocation_status_rules::RevocationIntentView,
    revocations::{
        execution_page_limit, frozen_member_ordinals, EffectEvidence, ExecutionError, ExecutionResult, FrozenRevocation,
        ResourceRevocationService, RevocationEffect, RevocationLedger, RevocationMember,
        RevocationRecord, RevocationStage, next_retained_ordinal, revocation_effects_supported,
        revocation_members_supported, unix_millis,
    },
};
use cma_runtime_wire::resource_execution_protocol as wire;
use cma_types::{
    Authorization, Caller, SandboxId, SubjectId,
    resource_access::{CredentialContext, CredentialSource, ResourceActor, ResourceSelector},
};

const OPERATION: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const ORIGIN: &str = "2222222222222222222222222222222222222222222222222222222222222222";

#[test]
fn revocation_bounds_accept_the_last_member_and_effect_and_refuse_the_next() {
    assert!(revocation_members_supported(64));
    assert!(!revocation_members_supported(65));
    assert!(revocation_effects_supported(128));
    assert!(!revocation_effects_supported(129));
}

#[test]
fn execution_page_bounds_preserve_limits_cursors_and_refusals() {
    assert_eq!(execution_page_limit(1, None), Ok(1));
    assert_eq!(execution_page_limit(32, None), Ok(32));
    assert_eq!(execution_page_limit(32, Some(128)), Ok(32));
    assert_eq!(execution_page_limit(1, Some(0)), Ok(1));
    assert_eq!(execution_page_limit(0, None), Err(ExecutionError::Capacity));
    assert_eq!(
        execution_page_limit(33, None),
        Err(ExecutionError::Capacity)
    );
    assert_eq!(
        execution_page_limit(32, Some(129)),
        Err(ExecutionError::Capacity)
    );
    assert_eq!(frozen_member_ordinals(0, 0), Ok((0, 0)));
    assert_eq!(frozen_member_ordinals(32, 64), Ok((32, 64)));
    assert_eq!(frozen_member_ordinals(64, 64), Ok((64, 64)));
    assert_eq!(
        frozen_member_ordinals(u32::MAX, u32::MAX),
        Ok((4_294_967_295, 4_294_967_295))
    );
    assert_eq!(
        frozen_member_ordinals(65, 64),
        Err(ExecutionError::EvidenceMismatch)
    );
}

struct Operation {
    key: wire::RevocationKeyV1,
    selector: ResourceSelector,
    members: u32,
    erased: BTreeSet<u32>,
    receipt: Option<u32>,
    revision: u64,
    ancestry: &'static str,
    delegation: Option<&'static str>,
    audience_users: Vec<&'static str>,
    deadline_unix_ms: u64,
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
        ancestry: ORIGIN,
        delegation: None,
        audience_users: Vec::new(),
        deadline_unix_ms: 100,
    }
}

impl RevocationRecord for Operation {
    type Receipt = u32;

    fn frozen(&self) -> FrozenRevocation<'_, RevocationIntentView<'_>> {
        FrozenRevocation {
            intent: RevocationIntentView {
                selector: (1, "sandbox"),
                owner: (0, "owner"),
                actor_kind: 1,
                actor_fields: [Some("owner"), self.delegation, None, None, None],
                key_sha256: OPERATION,
                change_kind: 1,
                change_fields: [Some("token"), None, None],
                change_mode: Some(0),
                audience_kind: Some(2),
                audience_org: None,
                audience_users: self.audience_users.clone(),
                expected_share_revision: self.revision,
                sandbox_id: "sandbox",
                sandbox_created_at: "2026-08-01T00:00:00Z",
                ancestry: self.ancestry,
                original_policy_revision: 3,
                proposed_id: "proposal",
                requested_at: "2026-08-01T00:00:01Z",
                fingerprint: OPERATION,
            },
            key: &self.key,
            epoch: wire::Generation::new(1).unwrap(),
            members: self.members,
            frozen_at_unix_ms: 0,
            deadline_unix_ms: self.deadline_unix_ms,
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
    fn deadline_exceeded_at(&self, now: u64) -> ExecutionResult<bool> {
        Ok(self.receipt.is_none() && now >= self.deadline_unix_ms)
    }
}

struct Member {
    ordinal: u32,
    epoch: u64,
    stopped: bool,
    effects: Option<MemberEffects>,
}

struct MemberEffects {
    registration: wire::Digest,
    basis: wire::ExecutionBasisV1,
    key: wire::MemberKey,
    count: u32,
}

impl RevocationMember<Operation> for Member {
    fn ordinal(&self) -> u32 {
        self.ordinal
    }
    fn epoch(&self) -> wire::Generation {
        wire::Generation::new(self.epoch).unwrap()
    }
    fn completed(&self) -> bool {
        self.stopped
    }
    fn check_barrier(&self, _: &Operation) -> ExecutionResult<()> {
        Ok(())
    }
    fn registration(&self) -> &wire::Digest {
        &self.effects.as_ref().unwrap().registration
    }
    fn basis(&self) -> &wire::ExecutionBasisV1 {
        &self.effects.as_ref().unwrap().basis
    }
    fn key(&self) -> &wire::MemberKey {
        &self.effects.as_ref().unwrap().key
    }
    fn effect_count(&self) -> u32 {
        self.effects.as_ref().map_or(0, |effects| effects.count)
    }
}

struct Effect {
    registration: wire::Digest,
    basis: wire::ExecutionBasisV1,
    execution: wire::ExecutionKey,
    sequence: wire::Generation,
    outcome: Option<wire::EffectOutcome>,
}

impl RevocationEffect for Effect {
    fn validate(&self) -> ExecutionResult<()> {
        Ok(())
    }
    fn evidence(&self) -> EffectEvidence<'_> {
        EffectEvidence {
            registration: &self.registration,
            basis: &self.basis,
            execution: &self.execution,
            sequence: self.sequence,
            outcome: self.outcome,
        }
    }
}

struct Script {
    begin: Mutex<Option<ExecutionResult<Operation>>>,
    reads: Mutex<VecDeque<ExecutionResult<Operation>>>,
    pages: Mutex<VecDeque<(u32, Vec<Member>)>>,
    effects: Mutex<VecDeque<(u32, Vec<Effect>)>>,
}

#[async_trait::async_trait]
impl RevocationLedger for &Script {
    type Operation = Operation;
    type Member = Member;
    type Effect = Effect;
    type Command = &'static str;

    async fn begin(
        &self,
        caller: &CallerContext,
        credential: Option<&str>,
        command: Self::Command,
    ) -> ExecutionResult<Operation> {
        assert_eq!(caller.caller.subject, SubjectId::new("owner"));
        assert_eq!(credential, Some("credential"));
        assert_eq!(command, "close-share");
        self.begin.lock().unwrap().take().expect("unexpected begin")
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
        assert_eq!(limit, 32);
        let (expected_after, members) = self
            .pages
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected evidence read");
        assert_eq!(after, expected_after);
        Ok(members)
    }

    async fn effects_for(
        &self,
        registration: &wire::Digest,
        after: u32,
        limit: u32,
    ) -> ExecutionResult<Vec<Effect>> {
        assert_eq!(registration.as_str(), ORIGIN);
        assert_eq!(limit, 32);
        let (expected_after, effects) = self
            .effects
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected effect read");
        assert_eq!(after, expected_after);
        Ok(effects)
    }
}

async fn status(
    reads: Vec<ExecutionResult<Operation>>,
    pages: Vec<Vec<Member>>,
) -> ExecutionResult<cma_access::revocations::RevocationStatus<u32>> {
    status_with_effects(reads, pages, vec![]).await
}

async fn status_with_effects(
    reads: Vec<ExecutionResult<Operation>>,
    pages: Vec<Vec<Member>>,
    effects: Vec<(u32, Vec<Effect>)>,
) -> ExecutionResult<cma_access::revocations::RevocationStatus<u32>> {
    let pages = pages.into_iter().map(|page| (0, page)).collect();
    status_with_cursors(reads, pages, effects).await
}

async fn status_with_cursors(
    reads: Vec<ExecutionResult<Operation>>,
    pages: Vec<(u32, Vec<Member>)>,
    effects: Vec<(u32, Vec<Effect>)>,
) -> ExecutionResult<cma_access::revocations::RevocationStatus<u32>> {
    let ledger = Script {
        begin: Mutex::new(None),
        reads: Mutex::new(reads.into()),
        pages: Mutex::new(pages.into()),
        effects: Mutex::new(effects.into()),
    };
    let selector = ResourceSelector::Sandbox {
        sandbox_id: SandboxId("sandbox".into()),
    };
    let service = ResourceRevocationService::new(&ledger);
    let result = service
        .status(&caller(), Some("credential"), &selector, OPERATION)
        .await;
    assert!(ledger.reads.lock().unwrap().is_empty());
    assert!(ledger.pages.lock().unwrap().is_empty());
    assert!(ledger.effects.lock().unwrap().is_empty());
    result
}

fn caller() -> CallerContext {
    let subject = SubjectId::new("owner");
    CallerContext {
        credential_source: CredentialSource::Retained,
        caller: Caller::new(subject.clone(), Authorization::none()),
        credential: CredentialContext {
            issuer: "issuer".into(),
            subject: subject.clone(),
            credential_id: "credential".into(),
        },
        actor: ResourceActor::Human { subject },
        memberships: vec![],
    }
}

#[tokio::test]
async fn request_uses_the_returned_operation_and_stops_on_begin_refusal() {
    for created in [false, true] {
        let (begin, reads) = if created {
            (
                Ok(operation(0, &[], None)),
                VecDeque::from([Ok(operation(0, &[], None)), Ok(operation(0, &[], None))]),
            )
        } else {
            (Err(ExecutionError::Disabled), VecDeque::new())
        };
        let ledger = Script {
            begin: Mutex::new(Some(begin)),
            reads: Mutex::new(reads),
            pages: Mutex::new(VecDeque::new()),
            effects: Mutex::new(VecDeque::new()),
        };
        let service = ResourceRevocationService::new(&ledger);
        let observed = service
            .request(&caller(), Some("credential"), "close-share")
            .await;
        if created {
            let observed = observed.unwrap();
            assert_eq!(observed.operation_id, OPERATION);
            assert_eq!(observed.expected_revision, 5);
            assert_eq!(observed.stage, RevocationStage::EvidenceReceived);
        } else {
            assert_eq!(observed.err(), Some(ExecutionError::Disabled));
        }
        assert!(ledger.begin.lock().unwrap().is_none());
        assert!(ledger.reads.lock().unwrap().is_empty());
    }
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
                epoch: 1,
                stopped: completed,
                effects: None,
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
async fn status_walks_retained_ordinals_through_an_erased_tail() {
    let erased = [1, 3, 4];
    assert_eq!(next_retained_ordinal(0, 4, &erased), Some(2));
    assert_eq!(next_retained_ordinal(2, 4, &erased), None);
    assert_eq!(next_retained_ordinal(u32::MAX, u32::MAX, &erased), None);
    let member = || Member {
        ordinal: 2,
        epoch: 1,
        stopped: true,
        effects: None,
    };
    let current = || Ok(operation(4, &erased, Some(57)));
    let complete = status_with_cursors(
        vec![current(), current()],
        vec![(0, vec![member()]), (2, vec![])],
        vec![],
    )
    .await
    .unwrap();
    assert_eq!(complete.stage, RevocationStage::Effective);
    assert_eq!(complete.participants, 4);
    assert_eq!(complete.stopped, 4);
    assert_eq!(complete.receipt, Some(57));

    assert_eq!(
        status(vec![current(), current()], vec![vec![]]).await.err(),
        Some(ExecutionError::Corrupt)
    );
    let erased_member = Member {
        ordinal: 1,
        ..member()
    };
    assert_eq!(
        status(vec![current(), current()], vec![vec![erased_member]])
            .await
            .err(),
        Some(ExecutionError::EvidenceMismatch)
    );
}

#[tokio::test]
async fn status_refuses_a_missing_ordinal_or_foreign_epoch() {
    for (ordinal, epoch) in [(2, 1), (1, 2)] {
        let refused = status(
            vec![Ok(operation(2, &[], None)), Ok(operation(2, &[], None))],
            vec![vec![Member {
                ordinal,
                epoch,
                stopped: false,
                effects: None,
            }]],
        )
        .await;
        assert_eq!(refused.err(), Some(ExecutionError::EvidenceMismatch));
    }
}

#[tokio::test]
async fn status_rechecks_owner_even_when_the_evidence_page_is_invalid() {
    let page = |size| {
        (1..=size)
            .map(|ordinal| Member {
                ordinal,
                epoch: 1,
                stopped: true,
                effects: None,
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
async fn status_refuses_malformed_and_mismatched_operation_ids() {
    let selector = ResourceSelector::Sandbox {
        sandbox_id: SandboxId("sandbox".into()),
    };
    let ledger = Script {
        begin: Mutex::new(None),
        reads: Mutex::new(VecDeque::new()),
        pages: Mutex::new(VecDeque::new()),
        effects: Mutex::new(VecDeque::new()),
    };
    let service = ResourceRevocationService::new(&ledger);
    assert_eq!(
        service
            .status(&caller(), Some("credential"), &selector, "malformed")
            .await
            .err(),
        Some(ExecutionError::AuthorityChanged),
    );

    let mut foreign = operation(1, &[], None);
    foreign.key.operation_id = wire::Digest::new(ORIGIN).unwrap();
    assert_eq!(
        status(vec![Ok(foreign)], vec![]).await.err(),
        Some(ExecutionError::EvidenceMismatch),
    );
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
                epoch: 1,
                stopped: true,
                effects: None,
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
                epoch: 1,
                stopped: false,
                effects: None,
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

#[tokio::test]
async fn status_rejects_changed_ancestry_with_the_same_metadata_and_erased_set() {
    let mut changed = operation(1, &[1], Some(57));
    changed.ancestry = OPERATION;
    let result = status(
        vec![Ok(operation(1, &[1], Some(57))), Ok(changed)],
        vec![vec![]],
    )
    .await;
    assert_eq!(result.err(), Some(ExecutionError::EvidenceMismatch));
}

#[tokio::test]
async fn status_compares_delegation_and_the_ordered_audience() {
    let original = || {
        let mut original = operation(0, &[], None);
        original.audience_users = vec!["first", "second", "first"];
        original
    };
    let mut delegated = original();
    delegated.delegation = Some("delegation");
    let mut reordered = original();
    reordered.audience_users.swap(1, 2);
    let mut shortened = original();
    shortened.audience_users.pop();

    assert!(
        status(vec![Ok(original()), Ok(original())], vec![])
            .await
            .is_ok()
    );
    for changed in [delegated, reordered, shortened] {
        let result = status(vec![Ok(original()), Ok(changed)], vec![]).await;
        assert_eq!(result.err(), Some(ExecutionError::EvidenceMismatch));
    }
}

#[tokio::test]
async fn status_refuses_changes_to_frozen_bounds() {
    let mut changed_watermark = operation(0, &[], None);
    changed_watermark.key.watermark = wire::Generation::new(3).unwrap();
    let mut changed_deadline = operation(0, &[], None);
    changed_deadline.deadline_unix_ms = 101;
    for current in [changed_watermark, changed_deadline] {
        let result = status(vec![Ok(operation(0, &[], None)), Ok(current)], vec![]).await;
        assert_eq!(result.err(), Some(ExecutionError::EvidenceMismatch));
    }
}

#[tokio::test]
async fn status_refuses_replaced_erasure_ordinals_even_when_the_count_agrees() {
    let retained = Member {
        ordinal: 2,
        epoch: 1,
        stopped: true,
        effects: None,
    };
    let result = status(
        vec![
            Ok(operation(2, &[1], Some(57))),
            Ok(operation(2, &[2], Some(57))),
        ],
        vec![vec![retained]],
    )
    .await;
    assert_eq!(result.err(), Some(ExecutionError::EvidenceMismatch));
}

#[tokio::test]
async fn status_counts_only_retained_effects_without_a_terminal_outcome() {
    let opaque = |value| wire::OpaqueId::new(value).unwrap();
    let registration = wire::Digest::new(ORIGIN).unwrap();
    let identity = wire::Digest::new(OPERATION).unwrap();
    let basis = wire::ExecutionBasisV1::IndependentOwner {
        owner: identity.clone(),
        actor: identity.clone(),
        target_ancestry: identity.clone(),
        capability: wire::ProtectedCapability::ReadDetails,
    };
    let execution = wire::ExecutionKey {
        command_id: opaque("command"),
        command_fingerprint: identity.clone(),
        dispatch_sequence: wire::Generation::new(1).unwrap(),
        prompt_id: opaque("prompt"),
        turn_id: opaque("turn"),
        agent_id: opaque("agent"),
        receiver: wire::ReceiverKey {
            kind: wire::ReceiverKind::Runtime,
            instance: opaque("receiver"),
            incarnation: identity,
            boot: opaque("boot"),
        },
        attempt: wire::Generation::new(1).unwrap(),
    };
    let member = || Member {
        ordinal: 1,
        epoch: 1,
        stopped: false,
        effects: Some(MemberEffects {
            registration: registration.clone(),
            basis: basis.clone(),
            key: wire::MemberKey::Execution {
                execution: execution.clone(),
            },
            count: 4,
        }),
    };
    let effect = |sequence, outcome| Effect {
        registration: registration.clone(),
        basis: basis.clone(),
        execution: execution.clone(),
        sequence: wire::Generation::new(sequence).unwrap(),
        outcome,
    };
    let batch = || {
        vec![
            effect(1, None),
            effect(2, Some(wire::EffectOutcome::CommitConfirmed)),
            effect(3, Some(wire::EffectOutcome::Rejected)),
            effect(4, Some(wire::EffectOutcome::Submitted)),
        ]
    };
    let reads = || vec![Ok(operation(1, &[], None)), Ok(operation(1, &[], None))];
    let single = || {
        let mut single = member();
        single.effects.as_mut().unwrap().count = 1;
        single
    };
    // The script has one reply at cursor zero. A second effect read fails the test.
    let missing = status_with_effects(reads(), vec![vec![single()]], vec![(0, vec![])]).await;
    assert_eq!(missing.err(), Some(ExecutionError::Corrupt));

    let tail = status_with_effects(
        reads(),
        vec![vec![single()]],
        vec![(0, vec![effect(1, None)])],
    )
    .await
    .unwrap();
    assert_eq!(tail.unresolved_effects, 1);

    let mut first = batch();
    let second = first.split_off(2);
    let result = status_with_effects(reads(), vec![vec![member()]], vec![(0, first), (2, second)])
        .await
        .unwrap();
    assert_eq!(result.unresolved_effects, 2);
    let second_member = Member {
        ordinal: 2,
        ..member()
    };
    let result = status_with_effects(
        vec![Ok(operation(2, &[], None)), Ok(operation(2, &[], None))],
        vec![vec![member(), second_member]],
        vec![
            (0, batch()),
            (
                0,
                vec![
                    effect(1, Some(wire::EffectOutcome::Rejected)),
                    effect(2, Some(wire::EffectOutcome::CommitConfirmed)),
                    effect(3, None),
                    effect(4, Some(wire::EffectOutcome::Rejected)),
                ],
            ),
        ],
    )
    .await
    .unwrap();
    assert_eq!(result.participants, 2);
    assert_eq!(result.stopped, 0);
    assert_eq!(result.unresolved_effects, 3);
    for invalid in [
        vec![effect(2, None)],
        {
            let mut foreign = effect(1, None);
            foreign.registration = wire::Digest::new(OPERATION).unwrap();
            vec![foreign]
        },
        {
            let mut foreign = effect(1, None);
            foreign.basis = wire::ExecutionBasisV1::IndependentOwner {
                owner: registration.clone(),
                actor: registration.clone(),
                target_ancestry: registration.clone(),
                capability: wire::ProtectedCapability::ReadDetails,
            };
            vec![foreign]
        },
        {
            let mut foreign = effect(1, None);
            foreign.execution.command_id = opaque("other");
            vec![foreign]
        },
        {
            let mut foreign = effect(1, Some(wire::EffectOutcome::CommitConfirmed));
            foreign.execution.receiver.boot = opaque("other-boot");
            vec![foreign]
        },
        {
            let mut extra = batch();
            extra.push(effect(5, None));
            extra
        },
    ] {
        assert_eq!(
            status_with_effects(reads(), vec![vec![member()]], vec![(0, invalid)])
                .await
                .err(),
            Some(ExecutionError::EvidenceMismatch)
        );
    }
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
