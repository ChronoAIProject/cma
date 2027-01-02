use cma_operation_runner::fenced_timeout::create_prepared_rules::{
    prepared_adoption_matches, prepared_create_executes, prepared_issuance_can_rule, prepared_issuance_disposition, prepared_member_index, prepared_parent_runtime_matches, prepared_resources_match, prepared_rollback_matches, prepared_runtime_matches,
    PreparedAdoption, PreparedBinding, PreparedParentRuntime, PreparedResources, PreparedRollbackBinding, PreparedRollbackTarget, PreparedWorkspace,
    prepared_member_at, prepared_only_child, prepared_rollback_pin, require_prepared_lineage, settle_prepared_reread,
    prepared_admitted_checkpoint_member, prepared_checkpoint_member, prepared_checkpoint_roster, prepared_cleanup_checkpoint_matches, prepared_exact_checkpoint, prepared_journal_request_matches, prepared_member_assignment, prepared_rollback_checkpoint_matches,
    MissingPreparedLineage, PreparedCleanupCheckpoint, PreparedJournalClaim, PreparedJournalRequest,
    prepared_credential_settlement, PreparedCredentialSettlement, PreparedRereadError,
};
use cma_operation_runner::fenced_timeout::{OperationResource, PhaseBError, ProviderObjectVersion, QuiescenceTarget};
use cma_sandbox_contract::{native_authority::{ClaimField, same_native_claim_fields}, native_pool::NativePoolMember};
use cma_sandbox_domain::{lease::{MajorOpKind, OpExecPhase}, status::SandboxStatus};
use cma_operation_runner::fenced_timeout::{
    Confirmed,
    create_prepared_rules::{prepared_inspection_ready, prepared_parent_read, prepared_publication_wakes, prepared_retry_delay_ms},
};
use vstd::prelude::*;

verus! {

pub fn check_prepared_create_phase(kind: MajorOpKind, phase: OpExecPhase) {
    let admitted = prepared_create_executes(kind, phase);
    let accepted = prepared_create_executes(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing);
    let rollback = prepared_create_executes(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::FencingRollback);
    let cold = prepared_create_executes(MajorOpKind::ProvisionSandbox, OpExecPhase::Executing);
    assert((admitted ==> kind is ClaimPreparedSandbox && phase is Executing) && (accepted && !rollback && !cold)); // checks prepared_create_executes_result with create_prepared_client::check_prepared_create_phase in fenced_timeout::prepared_create::starts_only_for_executing_prepared_create
}

pub fn check_initial_prepared_lineage(lineage: Option<u64>) {
    let selected = require_prepared_lineage(lineage);
    let exact = require_prepared_lineage(Some(41u64));
    let absent = require_prepared_lineage(None::<u64>);
    assert((lineage matches Some(retained) ==> selected == Ok(retained)) && (lineage is None ==> selected == Err(MissingPreparedLineage)) && exact == Ok(41u64) && absent == Err(MissingPreparedLineage)); // checks prepared_lineage_result with create_prepared_client::check_initial_prepared_lineage in fenced_timeout::prepared_create::requires_initial_lineage_before_provider_or_issuer_work
}

pub fn check_prepared_reread<L, E>(
    original: PreparedParentRuntime, current: PreparedParentRuntime, held: Result<Option<L>, E>,
) {
    let ghost held_result = held;
    let result = settle_prepared_reread(original, current, held);
    let parent = PreparedParentRuntime {
        revision: 7,
        runtime: Some(PreparedBinding {
            handle: "runtime", image: "image", boot: Some("boot"), generation: Some(1), bound_at: "time",
        }),
    };
    let changed_revision = PreparedParentRuntime { revision: 8, runtime: parent.runtime };
    let missing_runtime = PreparedParentRuntime { revision: 7, runtime: None };
    let keep = settle_prepared_reread(parent, parent, Ok::<_, u8>(Some(41u8)));
    let absent = settle_prepared_reread(parent, parent, Ok::<Option<u8>, u8>(None));
    let error = settle_prepared_reread(parent, parent, Err::<Option<u8>, _>(17u8));
    let revision_wins = settle_prepared_reread(parent, changed_revision, Err::<Option<u8>, _>(17u8));
    let runtime_wins = settle_prepared_reread(parent, missing_runtime, Err::<Option<u8>, _>(17u8));
    assert((original.revision != current.revision ==> result == Err(PreparedRereadError::ChangedParent)) && (result matches Ok(value) ==> held_result == Ok(value)) && (result matches Err(PreparedRereadError::HeldRead(failure)) ==> held_result == Err(failure)) && keep == Ok(Some(41u8)) && absent == Ok(None) && error == Err(PreparedRereadError::HeldRead(17u8)) && revision_wins == Err(PreparedRereadError::ChangedParent) && runtime_wins == Err(PreparedRereadError::ChangedParent)); // checks prepared_reread_result with create_prepared_client::check_prepared_reread in fenced_timeout::prepared_create::joins_observations_before_dispatch
}

pub fn check_prepared_parent(expected: PreparedParentRuntime, observed: PreparedParentRuntime) {
    let unchanged = prepared_parent_runtime_matches(expected, observed);
    assert(unchanged ==> expected.revision == observed.revision);
    let runtime = PreparedBinding {
        handle: "runtime-a", image: "image-a", boot: Some("boot-a"),
        generation: Some(1), bound_at: "time-a",
    };
    let pinned = PreparedParentRuntime { revision: 7, runtime: Some(runtime) };
    let rebound = PreparedParentRuntime {
        runtime: Some(PreparedBinding { bound_at: "time-b", ..runtime }),
        ..pinned
    };
    let exact = prepared_parent_runtime_matches(pinned, pinned);
    let wrong_time = prepared_parent_runtime_matches(pinned, rebound);
    let missing_binding = prepared_parent_runtime_matches(pinned, PreparedParentRuntime {
        revision: 7, runtime: None,
    });
    assert((unchanged && expected.runtime is Some && observed.runtime is Some ==> expected.runtime->Some_0.bound_at@ == observed.runtime->Some_0.bound_at@) && (exact && !wrong_time && !missing_binding)); // checks prepared_parent_runtime_matches_result with create_prepared_client::check_prepared_parent in fenced_timeout::prepared_create::joins_observations_before_dispatch
}

pub fn check_prepared_resources(expected: PreparedResources, observed: PreparedResources, stream: u128) {
    let accepted = prepared_resources_match(expected, observed, stream);
    let resources = PreparedResources {
        fence: 5, operation: "operation", agent: "agent", conversation: "conv-a",
        commit: "commit", worktree: "worktree", branch: "branch", home: "home",
    };
    let exact = prepared_resources_match(resources, resources, 1);
    let no_output = prepared_resources_match(resources, resources, 0);
    let other_conversation = prepared_resources_match(resources, PreparedResources {
        conversation: "conv-b", ..resources
    }, 1);
    let other_branch = prepared_resources_match(resources, PreparedResources {
        branch: "other-branch", ..resources
    }, 1);
    assert((accepted ==> expected.conversation@ == observed.conversation@ && expected.branch@ == observed.branch@) && exact && !no_output && !other_conversation && !other_branch); // checks prepared_resources_match_result with create_prepared_client::check_prepared_resources in fenced_timeout::prepared_create::resource_receipt_requires_original_conversation_and_output
    assert(accepted ==> expected.agent@ == observed.agent@ && observed.fence == expected.fence && stream != 0);
}

pub fn check_prepared_rollback_binding(target: PreparedRollbackTarget, observed: PreparedRollbackBinding) {
    let allowed = prepared_rollback_matches(target, observed);
    let saved = PreparedRollbackTarget {
        kind: MajorOpKind::ClaimPreparedSandbox, sandbox: "sandbox-a", allocation: "allocation-a",
        claim_uid: "claim-a", claim_version: "7", generation: 3,
    };
    let exact = PreparedRollbackBinding {
        parent: "sandbox-a", allocation: "allocation-a", claim_uid: "claim-a", claim_version: "7",
        claim_generation: 3, runtime_generation: Some(3), boot: Some("boot-a"),
    };
    let original = prepared_rollback_matches(saved, exact);
    let same_uid_new_version = prepared_rollback_matches(saved, PreparedRollbackBinding { claim_version: "8", ..exact });
    let wrong_runtime = prepared_rollback_matches(saved, PreparedRollbackBinding { runtime_generation: Some(4), ..exact });
    assert((allowed ==> target.claim_version@ == observed.claim_version@) && original && !same_uid_new_version && !wrong_runtime); // checks prepared_rollback_matches_result with create_prepared_client::check_prepared_rollback_binding in fenced_timeout::prepared_create::rollback_matches_the_admitted_claim_version_and_bound_generation
    assert(allowed ==> observed.claim_generation == target.generation && observed.runtime_generation == Some(target.generation));
}

pub fn check_prepared_runtime(workspace: PreparedWorkspace, expected: PreparedBinding, observed: PreparedBinding, generation: u64) {
    let allowed = prepared_runtime_matches(workspace, generation, expected, observed);
    let ready = PreparedWorkspace {
        commit: Some("base"), setup_ready: true, skills_present: true, conversation: Some("conversation"),
    };
    let retained = PreparedBinding {
        handle: "runtime", image: "image", boot: Some("original"), generation: Some(1), bound_at: "instant",
    };
    let exact = prepared_runtime_matches(ready, 1, retained, retained);
    let different_boot = prepared_runtime_matches(ready, 1, retained, PreparedBinding { boot: Some("replaced"), ..retained });
    let missing_skills = prepared_runtime_matches(PreparedWorkspace { skills_present: false, ..ready }, 1, retained, retained);
    assert((allowed ==> workspace.skills_present) && (allowed && expected.boot is Some && observed.boot is Some ==> expected.boot->Some_0@ == observed.boot->Some_0@) && exact && !different_boot && !missing_skills); // checks prepared_runtime_matches_result with create_prepared_client::check_prepared_runtime in fenced_timeout::prepared_create::prepared_runtime_keeps_the_original_boot_and_ready_workspace
    assert(allowed ==> expected.generation == Some(generation) && observed.generation == Some(generation));
}

pub fn check_prepared_adoption(facts: PreparedAdoption) {
    let allowed = prepared_adoption_matches(facts);
    let prepared = PreparedAdoption {
        resource: &OperationResource::Sandbox, kind: MajorOpKind::ClaimPreparedSandbox,
        phase: OpExecPhase::Executing, status: SandboxStatus::Provisioning,
        reservation_claimed: true, sandbox: "original", target: "original", reservation: "original",
        installed: Some("install-a"), admitted_installation: Some("install-a"),
        credential_generation: Some(1),
    };
    let exact = prepared_adoption_matches(prepared);
    let wrong_installation = prepared_adoption_matches(PreparedAdoption { installed: Some("install-b"), ..prepared });
    let no_installation = prepared_adoption_matches(PreparedAdoption { installed: None, admitted_installation: None, ..prepared });
    let foreign_reservation = prepared_adoption_matches(PreparedAdoption { reservation: "other", ..prepared });
    assert((allowed ==> facts.installed is Some && facts.admitted_installation is Some && facts.installed->Some_0@ == facts.admitted_installation->Some_0@ && facts.reservation@ == facts.sandbox@) && exact && !wrong_installation && !no_installation && !foreign_reservation); // checks prepared_adoption_matches_result with create_prepared_client::check_prepared_adoption in fenced_timeout::prepared_create::prepared_adoption_requires_original_installation_and_claim
    assert(allowed ==> facts.credential_generation == Some(1)
        && facts.target@ == facts.sandbox@);
}

pub fn check_prepared_issuance_can_rule<T, D, W>(inspected: &Result<T, PhaseBError<D, W>>) {
    let allowed = prepared_issuance_can_rule(inspected);
    let lost: Result<(), PhaseBError<u8, u8>> = Err(PhaseBError::CustodyLost);
    let retry: Result<(), PhaseBError<u8, u8>> = Err(PhaseBError::RetryAfter(3));
    let lost_allowed = prepared_issuance_can_rule(&lost);
    let retry_allowed = prepared_issuance_can_rule(&retry);
    assert(((*inspected) is Ok ==> allowed) && !lost_allowed && retry_allowed); // checks prepared_issuance_can_rule_result with create_prepared_client::check_prepared_issuance_can_rule in fenced_timeout::prepared_create::failed_issuance_respects_custody_and_terminal_precedence
}

pub fn check_prepared_issuance_disposition<T, D, W>(inspected: Result<T, PhaseBError<D, W>>, ruling: PhaseBError<D, W>) {
    let ghost fatal = ruling is Fatal;
    let observed = prepared_issuance_disposition(inspected, ruling);
    let fatal_ruling = prepared_issuance_disposition(
        Err::<(), PhaseBError<u8, u8>>(PhaseBError::RetryAfter(3)), PhaseBError::Fatal,
    );
    let inspection_retry = prepared_issuance_disposition(
        Err::<(), PhaseBError<u8, u8>>(PhaseBError::RetryAfter(3)), PhaseBError::RetryAfter(7),
    );
    let mint_retry = prepared_issuance_disposition(Ok(()), PhaseBError::<u8,u8>::RetryAfter(7));
    assert((fatal ==> observed is Fatal) && fatal_ruling is Fatal && inspection_retry == PhaseBError::RetryAfter(3) && mint_retry == PhaseBError::RetryAfter(7)); // checks prepared_issuance_disposition_result with create_prepared_client::check_prepared_issuance_disposition in fenced_timeout::prepared_create::failed_issuance_respects_custody_and_terminal_precedence
}

pub fn check_prepared_credential_settlement(
    inspected: Result<u32, PhaseBError<u8, u8>>,
    material: Result<Result<u16, u64>, PhaseBError<u8, u8>>,
) {
    let ghost sibling = inspected;
    let ghost mint = material;
    let result = prepared_credential_settlement(inspected, material);
    let outer_failed = prepared_credential_settlement::<u32, u16, u64, u8, u8>(
        Err(PhaseBError::RetryAfter(3)), Err(PhaseBError::Fatal),
    );
    let lost = prepared_credential_settlement::<u32, u16, u64, u8, u8>(
        Err(PhaseBError::CustodyLost), Ok(Err(5)),
    );
    let pending = prepared_credential_settlement::<u32, u16, u64, u8, u8>(
        Err(PhaseBError::RetryAfter(3)), Ok(Err(5)),
    );
    let ghost original_error_kept = outer_failed == PreparedCredentialSettlement::Refused(PhaseBError::RetryAfter(3));
    let ghost loss_refused = lost == PreparedCredentialSettlement::Refused(PhaseBError::CustodyLost);
    let ghost ruling_inputs_kept =
        pending == PreparedCredentialSettlement::NeedsRuling(Err(PhaseBError::RetryAfter(3)), 5);
    let ghost exact_success = (sibling is Ok && mint is Ok && mint->Ok_0 is Ok)
        ==> result == PreparedCredentialSettlement::Ready(sibling->Ok_0, mint->Ok_0->Ok_0);
    assert(original_error_kept && loss_refused && ruling_inputs_kept && exact_success); // checks prepared_credential_settlement_result with create_prepared_client::check_prepared_credential_settlement in fenced_timeout::prepared_create::prepared_credential_routing_preserves_inputs_and_custody
}

pub fn check_prepared_checkpoint_member(
    name: &str, uid: &str, replacement_uid: &str, members: &[(&str, &str)],
)
    requires uid@ != replacement_uid@,
{
    let only = [(name, replacement_uid)];
    let one_member = prepared_member_index((name, uid), only.as_slice());
    assert(only@ =~= seq![(name, replacement_uid)]);

    let original = ("member", "uid");
    let replacement = ("member", "different-uid");
    let different_name = ("different-name", "uid");
    let recorded = [replacement, original];
    let foreign = [replacement, different_name];
    let absent: [(&str, &str); 0] = [];
    let recorded_slice = recorded.as_slice();
    let present = prepared_member_index(original, recorded_slice);
    let substituted = prepared_member_index(original, foreign.as_slice());
    let empty = prepared_member_index(original, absent.as_slice());
    assert(recorded@ =~= seq![replacement, original]);
    assert(foreign@ =~= seq![replacement, different_name]);
    assert(absent@ =~= Seq::<(&str, &str)>::empty());
    assert(recorded_slice@ =~= seq![replacement, original]);
    assert(recorded_slice@[1].0@ == original.0@ && recorded_slice@[1].1@ == original.1@);
    assert(recorded_slice@[0].1@ != original.1@);
    assert(cma_operation_runner::fenced_timeout::create_prepared_rules::prepared_member_at(
        original, recorded_slice@, 1,
    ));
    let target = (name, uid);
    let selected = prepared_member_index(target, members);
    let ghost limit = match selected { Some(index) => index as int, None => members@.len() as int };
    assert forall|i: int| 0 <= i < limit implies
        (#[trigger] members@[i]).0@ != target.0@ || members@[i].1@ != target.1@ by {
        assert(!prepared_member_at(target, members@, i));
    }
    let ghost matches_original = match selected {
        Some(index) => index < members@.len()
            && members@[index as int].0@ == target.0@
            && members@[index as int].1@ == target.1@,
        None => true,
    };
    assert(matches_original && one_member is None && present == Some(1) && substituted is None && empty is None); // checks prepared_member_index_result with create_prepared_client::check_prepared_checkpoint_member in fenced_timeout::prepared_create::prepared_checkpoint_refuses_same_name_replacement
}

pub fn check_prepared_rollback_pin(target: &QuiescenceTarget) {
    proof {
        reveal_strlit("allocation");
        reveal_strlit("assigned-claim");
        reveal_strlit("claim-version");
    }
    let selected = prepared_rollback_pin(target);
    let exact = QuiescenceTarget::Allocation {
        allocation_id: "allocation".to_string(), claim: Some(ProviderObjectVersion {
            uid: "assigned-claim".to_string(), resource_version: "claim-version".to_string(),
        }), controller: None,
    };
    let redirected = QuiescenceTarget::Allocation {
        allocation_id: "allocation".to_string(),
        claim: Some(ProviderObjectVersion {
            uid: "assigned-claim".to_string(), resource_version: "claim-version".to_string(),
        }),
        controller: Some(ProviderObjectVersion {
            uid: "controller".to_string(), resource_version: "controller-version".to_string(),
        }),
    };
    let unassigned = QuiescenceTarget::Allocation {
        allocation_id: "allocation".to_string(), claim: None, controller: None,
    };
    let original = prepared_rollback_pin(&exact);
    let other = prepared_rollback_pin(&redirected);
    let absent = prepared_rollback_pin(&unassigned);
    let ghost has_original_claim = match target {
        QuiescenceTarget::Allocation { controller, claim, .. } => controller is None && claim is Some,
        _ => false,
    };
    assert((selected is Some ==> has_original_claim) && (original matches Some((name, pinned)) && name@ == "allocation"@ && pinned.uid@ == "assigned-claim"@ && pinned.resource_version@ == "claim-version"@) && other is None && absent is None); // checks prepared_rollback_pin_result with create_prepared_client::check_prepared_rollback_pin in fenced_timeout::prepared_create::prepared_rollback_needs_a_claim_without_controller_override
}

pub fn check_prepared_only_child(children: &[u64]) {
    let selected = prepared_only_child(children);
    let one = [17u64];
    let many = [17u64, 23];
    let empty: [u64; 0] = [];
    let sole = prepared_only_child(one.as_slice());
    let two = prepared_only_child(many.as_slice());
    let none = prepared_only_child(empty.as_slice());
    assert(one@ =~= seq![17u64]);
    assert(many@ =~= seq![17u64, 23u64]);
    assert(empty@ =~= Seq::<u64>::empty());
    assert((selected matches Some(child) ==> children@.len() == 1 && *child == children@[0]) && (sole matches Some(child) && *child == 17) && two is None && none is None); // checks prepared_only_child_result with create_prepared_client::check_prepared_only_child in fenced_timeout::prepared_create::prepared_hierarchy_requires_exactly_one_child
}

pub fn check_prepared_journal_request(stored: PreparedJournalRequest, offered: PreparedJournalRequest) {
    let admitted = prepared_journal_request_matches(stored, offered);
    assert(admitted ==> stored.origin_fence == offered.origin_fence && stored.write_fence == offered.write_fence);
    assert(admitted ==> stored.action_key@ == offered.action_key@);

    let request = [ClaimField::Text("original-home"), ClaimField::Number(7)];
    let changed_request = [ClaimField::Text("replacement-home"), ClaimField::Number(7)];
    let request_fields = request.as_slice();
    let changed_fields = changed_request.as_slice();
    assert(request_fields@ =~= seq![ClaimField::Text("original-home"), ClaimField::Number(7)]);
    assert(changed_fields@ =~= seq![ClaimField::Text("replacement-home"), ClaimField::Number(7)]);
    assert(request_fields@[0] == ClaimField::Text("original-home"));
    assert(changed_fields@[0] == ClaimField::Text("replacement-home"));

    let recorded = [ClaimField::Text("original-home"), ClaimField::Text("claim"), ClaimField::Text("claim-uid"), ClaimField::Text("1")];
    let replacement = [ClaimField::Text("replacement-home"), ClaimField::Text("claim"), ClaimField::Text("claim-uid"), ClaimField::Text("1")];
    let new_version = [ClaimField::Text("original-home"), ClaimField::Text("claim"), ClaimField::Text("claim-uid"), ClaimField::Text("2")];
    let receipt = recorded.as_slice();
    let changed_receipt = replacement.as_slice();
    let changed_receipt_version = new_version.as_slice();
    assert(receipt@ =~= seq![ClaimField::Text("original-home"), ClaimField::Text("claim"), ClaimField::Text("claim-uid"), ClaimField::Text("1")]);
    assert(changed_receipt@ =~= seq![ClaimField::Text("replacement-home"), ClaimField::Text("claim"), ClaimField::Text("claim-uid"), ClaimField::Text("1")]);
    assert(changed_receipt_version@ =~= seq![ClaimField::Text("original-home"), ClaimField::Text("claim"), ClaimField::Text("claim-uid"), ClaimField::Text("2")]);
    let native = PreparedJournalClaim { request: request_fields, recorded: Some(receipt) };
    let expected = PreparedJournalRequest {
        sandbox: "sandbox", allocation: "allocation", operation: "operation", origin_fence: 5,
        generation: 7, holder: "writer", owner_epoch: 3, write_fence: 8, action_key: "action",
        runtime: Some("runtime"), native_claim: Some(native),
    };
    let no_claim = PreparedJournalRequest { native_claim: None, ..expected };
    let changed_writer = PreparedJournalRequest { write_fence: 9, ..expected };
    let changed_origin = PreparedJournalRequest { origin_fence: 4, ..expected };
    let changed_action = PreparedJournalRequest { action_key: "different-action", ..expected };
    let changed_home = PreparedJournalRequest {
        native_claim: Some(PreparedJournalClaim { request: changed_fields, ..native }), ..expected
    };
    let changed_receipt_home = PreparedJournalRequest {
        native_claim: Some(PreparedJournalClaim {
            recorded: Some(changed_receipt), ..native
        }), ..expected
    };
    let absent_receipt = PreparedJournalRequest {
        native_claim: Some(PreparedJournalClaim { recorded: None, ..native }), ..expected
    };
    let changed_version = PreparedJournalRequest {
        native_claim: Some(PreparedJournalClaim {
            recorded: Some(changed_receipt_version), ..native
        }), ..expected
    };
    let exact = prepared_journal_request_matches(expected, expected);
    let exact_absence = prepared_journal_request_matches(no_claim, no_claim);
    let missing_claim = prepared_journal_request_matches(expected, no_claim);
    let foreign_writer = prepared_journal_request_matches(expected, changed_writer);
    let foreign_origin = prepared_journal_request_matches(expected, changed_origin);
    let foreign_action = prepared_journal_request_matches(expected, changed_action);
    let foreign_home = prepared_journal_request_matches(expected, changed_home);
    let foreign_receipt_home = prepared_journal_request_matches(expected, changed_receipt_home);
    let missing_receipt = prepared_journal_request_matches(expected, absent_receipt);
    let different_version = prepared_journal_request_matches(expected, changed_version);
    assert(exact && exact_absence && !missing_claim && !foreign_writer && !foreign_origin && !foreign_action && !foreign_home);
    assert(!foreign_receipt_home && !missing_receipt && !different_version); // checks prepared_journal_request_result with create_prepared_client::check_prepared_journal_request in fenced_timeout::prepared_create::rollback_journal_requires_the_exact_provider_request
}

pub fn check_prepared_member_assignment(
    claim: (&str, &str, Option<&str>), receipt: (&str, &str, Option<&str>),
) {
    let result = prepared_member_assignment(claim, receipt);
    let ghost expected = match (claim.2, receipt.2) {
        (Some(name), Some(recorded)) if claim.0@ == receipt.0@ && claim.1@ == receipt.1@ && name@ == recorded@ => Some(name),
        _ => None,
    };
    assert(result == expected); // checks prepared_member_assignment_result with create_prepared_client::check_prepared_member_assignment in fenced_timeout::prepared_create::rollback_member_requires_the_original_claim_assignment
}

pub fn check_prepared_cleanup_checkpoint(
    proved: PreparedCleanupCheckpoint, stored: Option<PreparedCleanupCheckpoint>,
) {
    let accepted = prepared_cleanup_checkpoint_matches(proved, stored);
    let ghost exact_members = match stored {
        None => false,
        Some(kept) => {
            &&& proved.members@.len() == kept.members@.len()
            &&& forall|i: int| 0 <= i < proved.members@.len() ==> {
                let expected = #[trigger] proved.members@[i];
                let observed = kept.members@[i];
                expected.name@ == observed.name@ && expected.uid@ == observed.uid@
                    && match (expected.pvc_uid, observed.pvc_uid) {
                        (None, None) => true,
                        (Some(left), Some(right)) => left@ == right@,
                        _ => false,
                    }
            }
        }
    };
    assert(accepted ==> exact_members); // checks prepared_cleanup_checkpoint_result with create_prepared_client::check_prepared_cleanup_checkpoint in fenced_timeout::prepared_create::rollback_requires_the_entire_stored_checkpoint
}


pub fn check_prepared_rollback_checkpoint(
    proved: PreparedCleanupCheckpoint, stored: Option<PreparedCleanupCheckpoint>,
    admitted: &NativePoolMember,
) {
    let accepted = prepared_rollback_checkpoint_matches(proved, stored, admitted);
    let missing = prepared_rollback_checkpoint_matches(proved, None, admitted);
    let ghost exact_checkpoint = match stored {
        None => false,
        Some(kept) => {
            &&& same_native_claim_fields(proved.authority.request, kept.authority.request)
            &&& match (proved.authority.recorded, kept.authority.recorded) {
                (None, None) => true,
                (Some(expected), Some(observed)) => same_native_claim_fields(expected, observed),
                _ => false,
            }
            &&& proved.members@.len() == kept.members@.len()
            &&& forall|i: int| 0 <= i < proved.members@.len() ==> {
                let expected = #[trigger] proved.members@[i];
                let actual = kept.members@[i];
                expected.name@ == actual.name@ && expected.uid@ == actual.uid@
                    && match (expected.pvc_uid, actual.pvc_uid) {
                        (None, None) => true,
                        (Some(expected), Some(actual)) => expected@ == actual@,
                        _ => false,
                    }
            }
        }
    };
    let ghost member_present = exists|i: int| 0 <= i < proved.members@.len()
        && (#[trigger] proved.members@[i]).name@ == admitted.name@
        && proved.members@[i].uid@ == admitted.uid@;
    proof {
        if let Some(kept) = stored {
            assert forall|i: int| 0 <= i < proved.members@.len() implies {
                let expected = #[trigger] proved.members@[i];
                let actual = kept.members@[i];
                let same_member = expected.name@ == actual.name@ && expected.uid@ == actual.uid@
                    && match (expected.pvc_uid, actual.pvc_uid) {
                        (None, None) => true,
                        (Some(expected), Some(actual)) => expected@ == actual@,
                        _ => false,
                    };
                same_member == (prepared_checkpoint_member(expected) == prepared_checkpoint_member(actual))
            } by {}
            if exact_checkpoint {
                assert(prepared_checkpoint_roster(proved.members@, kept.members@));
            }
        }
        assert(exact_checkpoint == prepared_exact_checkpoint(proved, stored));
        if member_present {
            let i = choose|i: int| 0 <= i < proved.members@.len()
                && (#[trigger] proved.members@[i]).name@ == admitted.name@
                && proved.members@[i].uid@ == admitted.uid@;
            assert(prepared_admitted_checkpoint_member(proved.members@, admitted, i));
            assert(exists|i: int| #[trigger] prepared_admitted_checkpoint_member(proved.members@, admitted, i));
        }
        if exists|i: int| #[trigger] prepared_admitted_checkpoint_member(proved.members@, admitted, i) {
            let i = choose|i: int| #[trigger] prepared_admitted_checkpoint_member(proved.members@, admitted, i);
            assert(0 <= i < proved.members@.len() && proved.members@[i].name@ == admitted.name@
                && proved.members@[i].uid@ == admitted.uid@);
            assert(member_present);
        }
    }
    let target = NativePoolMember {
        name: "member".to_string(), uid: "original".to_string(), pvc_uid: None,
    };
    let replacement = NativePoolMember {
        name: "member".to_string(), uid: "replacement".to_string(), pvc_uid: None,
    };
    let with_pvc = NativePoolMember {
        name: "member".to_string(), uid: "original".to_string(), pvc_uid: Some("pvc".to_string()),
    };
    let ghost original = target;
    let ghost wrong = replacement;
    let ghost replaced_pvc = with_pvc;
    let exact_members = [target];
    let wrong_members = [replacement];
    let changed_members = [with_pvc];
    let request = [ClaimField::Text("original-home")];
    let authority = PreparedJournalClaim { request: request.as_slice(), recorded: None };
    let exact = PreparedCleanupCheckpoint { authority, members: exact_members.as_slice() };
    let same_name = PreparedCleanupCheckpoint { authority, members: wrong_members.as_slice() };
    let changed_pvc = PreparedCleanupCheckpoint { authority, members: changed_members.as_slice() };
    let admitted_member = &exact_members[0];
    let accepts_original = prepared_rollback_checkpoint_matches(exact, Some(exact), admitted_member);
    let accepts_replacement = prepared_rollback_checkpoint_matches(same_name, Some(same_name), admitted_member);
    let accepts_changed_pvc = prepared_rollback_checkpoint_matches(exact, Some(changed_pvc), admitted_member);
    proof {
        reveal_strlit("original");
        reveal_strlit("replacement");
        assert(exact.members@ =~= seq![original]);
        assert(same_name.members@ =~= seq![wrong]);
        assert(changed_pvc.members@ =~= seq![replaced_pvc]);
        assert(admitted_member.uid@ != wrong.uid@);
        assert(prepared_exact_checkpoint(exact, Some(exact)));
        assert(prepared_admitted_checkpoint_member(exact.members@, admitted_member, 0));
        assert(exists|i: int| #[trigger] prepared_admitted_checkpoint_member(exact.members@, admitted_member, i));
        assert forall|i: int| #[trigger] prepared_admitted_checkpoint_member(same_name.members@, admitted_member, i)
            implies false by {
            assert(i == 0);
        }
        assert(prepared_checkpoint_member(exact.members@[0]) != prepared_checkpoint_member(changed_pvc.members@[0]));
        assert(!prepared_checkpoint_roster(exact.members@, changed_pvc.members@));
        assert(!prepared_exact_checkpoint(exact, Some(changed_pvc)));
    }
    assert((accepted <==> (exact_checkpoint && member_present)) && !missing && accepts_original && !accepts_replacement && !accepts_changed_pvc); // checks prepared_rollback_checkpoint_result with create_prepared_client::check_prepared_rollback_checkpoint in fenced_timeout::prepared_create::rollback_checkpoint_must_include_the_admitted_member
}

pub fn check_prepared_inspection_status(status: Option<(bool, bool)>) {
    let result = prepared_inspection_ready(status);
    let ready = prepared_inspection_ready(Some((true, false)));
    let installing = prepared_inspection_ready(Some((false, false)));
    let restoring = prepared_inspection_ready(Some((true, true)));
    let both_pending = prepared_inspection_ready(Some((false, true)));
    let absent = prepared_inspection_ready(None);
    assert((result ==> (status matches Some((installed, restoring)) && installed && !restoring)) && ready && !installing && !restoring && !both_pending && !absent); // checks prepared_inspection_ready_result with create_prepared_client::check_prepared_inspection_status in fenced_timeout::prepared_create::inspection_requires_present_ready_status
}

pub fn check_prepared_publication_wake(confirmation: Confirmed<()>) {
    let result = prepared_publication_wakes(confirmation);
    let applied = prepared_publication_wakes(Confirmed::Applied(()));
    let replayed = prepared_publication_wakes(Confirmed::Replayed(()));
    let stale = prepared_publication_wakes(Confirmed::StaleFence);
    let superseded = prepared_publication_wakes(Confirmed::Superseded);
    assert((result <==> (confirmation is Applied || confirmation is Replayed)) && applied && replayed && !stale && !superseded); // checks prepared_publication_wakes_result with create_prepared_client::check_prepared_publication_wake in fenced_timeout::prepared_create::wakes_agents_only_after_confirmed_publication
}

pub fn check_prepared_retry_delay(attempt: u32) {
    let delay = prepared_retry_delay_ms(attempt);
    let first = prepared_retry_delay_ms(0);
    let second = prepared_retry_delay_ms(1);
    let last_increase = prepared_retry_delay_ms(2);
    let capped = prepared_retry_delay_ms(3);
    let max = prepared_retry_delay_ms(u32::MAX);
    assert((attempt >= 3 ==> delay == 2_000) && (first, second, last_increase, capped, max) == (250, 500, 1_000, 2_000, 2_000)); // checks prepared_retry_delay_result with create_prepared_client::check_prepared_retry_delay in fenced_timeout::prepared_create::prepared_create_keeps_the_bounded_retry_schedule
}

pub fn check_prepared_parent_read(observed: Result<Option<u8>, u8>, delay: u8) {
    let result = prepared_parent_read::<_, _, u8, u8>(observed, delay);
    let parent = prepared_parent_read::<_, u8, u8, u8>(Ok(Some(41u8)), 7);
    let absent = prepared_parent_read::<u8, u8, u8, u8>(Ok(None), 7);
    let failed = prepared_parent_read::<u8, _, u8, u8>(Err(3u8), 7);
    assert((observed is Err ==> result == Err(PhaseBError::RetryAfter(delay))) && parent == Ok(41u8) && absent == Err(PhaseBError::CustodyLost) && failed == Err(PhaseBError::RetryAfter(7u8))); // checks prepared_parent_read_result with create_prepared_client::check_prepared_parent_read in fenced_timeout::prepared_create::parent_read_distinguishes_absence_and_unavailability
}

}
