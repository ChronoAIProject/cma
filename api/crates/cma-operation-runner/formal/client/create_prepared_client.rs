use cma_operation_runner::fenced_timeout::create_prepared_rules::{
    prepared_adoption_matches, prepared_create_executes, prepared_issuance_can_rule, prepared_issuance_disposition, prepared_member_index, prepared_parent_runtime_matches, prepared_resources_match, prepared_rollback_matches, prepared_runtime_matches,
    PreparedAdoption, PreparedBinding, PreparedParentRuntime, PreparedResources, PreparedRollbackBinding, PreparedRollbackTarget, PreparedWorkspace,
    prepared_member_at, prepared_only_child, prepared_rollback_pin, require_prepared_lineage, MissingPreparedLineage,
};
use cma_operation_runner::fenced_timeout::{OperationResource, PhaseBError, ProviderObjectVersion, QuiescenceTarget};
use cma_sandbox_domain::{lease::{MajorOpKind, OpExecPhase}, status::SandboxStatus};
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

}
