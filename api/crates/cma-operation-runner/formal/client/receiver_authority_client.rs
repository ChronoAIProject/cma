use cma_operation_runner::fenced_timeout::receiver_authority_rules::*;
use cma_operation_runner::fenced_timeout::sandbox_dispatch_rules::AuthorityDecision;
use cma_operation_runner::fenced_timeout::{OperationContext, QuiescenceTarget};
use cma_operation_runner::receiver::WorkerReceiverAuthority;
use cma_runtime_wire::owner_protocol::sandbox_owner_token_result;
use cma_sandbox_domain::lease::lease_facts;
use cma_sandbox_domain::placement::{buckets_sorted, WorkScope};
use vstd::prelude::*;

verus! {

pub fn check_sandbox_authority(
    cold: &OperationContext, pause: &OperationContext, receiver: WorkerReceiverAuthority<'_>,
)
    requires
        cold.quiescence_target matches QuiescenceTarget::Allocation { claim: None, controller: None, .. },
        lease_facts(&cold.lease).1 is ProvisionSandbox,
        lease_facts(&pause.lease).1 is PauseSandbox,
        pause.owner_epoch > 0,
        sandbox_owner_token_result(receiver.token, true),
        receiver.token.epoch == pause.owner_epoch,
        receiver.token.member@ == lease_facts(&pause.lease).4,
        receiver.token.sandbox@ == pause.sandbox_id.0@,
        receiver.handle@.len() > 0,
        pause.quiescence_target matches QuiescenceTarget::RetainedRuntime { runtime_id, boot_id, home_identity }
            && (runtime_id@, boot_id@, home_identity@)
                == (receiver.handle@, receiver.token.boot@, receiver.token.home@),
        receiver.token.generation == pause.runtime_generation,
{
    use AuthorityDecision::*;
    let undispatched = SandboxAuthorityObservation::UndispatchedCreate;
    let attached = SandboxAuthorityObservation::Receiver(receiver);
    let no_clock = sandbox_authority(cold, undispatched, None);
    let expired = sandbox_authority(cold, undispatched, Some(0));
    let exact = sandbox_authority(pause, attached, Some(1));
    let foreign = sandbox_authority(pause, SandboxAuthorityObservation::Receiver(
        WorkerReceiverAuthority { token: SandboxOwnerToken { epoch: 0, ..receiver.token }, ..receiver }
    ), None);
    let pause_expired = sandbox_authority(pause, attached, Some(0));
    let cold_live = sandbox_authority(cold, undispatched, Some(1));
    assert(no_clock is Observe && expired is Refuse && exact is Authorize && foreign is Refuse && pause_expired is Refuse && cold_live is Authorize); // checks sandbox_authority_result with receiver_authority_client::check_sandbox_authority in fenced_timeout::receiver_authority::authority_is_bounded_to_the_exact_receiver_or_undispatched_provision
    let not_cold = sandbox_authority(pause, undispatched, None);
    assert(not_cold is Refuse);
}

pub fn check_scope_claim(expected: &OperationContext, foreign: &OperationContext)
    requires expected.owner_epoch != foreign.owner_epoch,
{
    let exact = scope_claim(expected, expected, None);
    let moved = scope_claim(expected, expected, Some(false));
    let changed = scope_claim(expected, foreign, Some(true));
    assert(exact is Observe && moved is Refuse && changed is Refuse); // checks scope_claim_result with receiver_authority_client::check_scope_claim in fenced_timeout::receiver_authority::scope_matches_the_claim_before_sampling_placement
}

pub fn check_scope_read_identity(claim: &OperationContext, parent: &str, member: &str, foreign: &str)
    requires claim.sandbox_id.0@ == parent@,
        lease_facts(&claim.lease).4 == member@,
        foreign@ != member@,
{
    let exact = scope_read_identity(true, claim, parent, member);
    let unplaced = scope_read_identity(false, claim, parent, member);
    let wrong_member = scope_read_identity(true, claim, parent, foreign);
    assert(exact && !unplaced && !wrong_member); // checks scope_read_identity_result with receiver_authority_client::check_scope_read_identity in fenced_timeout::receiver_authority::scope_matches_the_claim_before_sampling_placement
}

pub fn check_scope_renewed_read(earlier: &OperationContext, expired: &OperationContext)
    requires lease_facts(&expired.lease).5 < lease_facts(&earlier.lease).5,
{
    let same = scope_renewed_read(earlier, earlier, None);
    let current = scope_renewed_read(earlier, earlier, Some(true));
    let shorter = scope_renewed_read(earlier, expired, Some(true));
    let moved = scope_renewed_read(earlier, earlier, Some(false));
    assert(same is Observe && current is Authorize && shorter is Refuse && moved is Refuse); // checks scope_renewed_read_result with receiver_authority_client::check_scope_renewed_read in fenced_timeout::receiver_authority::scope_matches_the_claim_before_sampling_placement
}

pub fn check_scope_binding() {
    let exact = scope_binding(2, 2, None);
    let ahead = scope_binding(2, 3, None);
    let behind = scope_binding(2, 1, Some(false));
    let witnessed = scope_binding(2, 3, Some(true));
    assert(exact is Authorize && ahead is Observe && behind is Refuse && witnessed is Authorize); // checks scope_binding_result with receiver_authority_client::check_scope_binding in fenced_timeout::receiver_authority::epoch_drift_requires_binding_and_exact_receiver
}

pub fn check_scope_receiver_binding(expected: ReceiverBinding<'_>, foreign_home: &str)
    requires expected.home@ != foreign_home@,
{
    let pending = scope_receiver_binding(expected, expected, None);
    let moved = scope_receiver_binding(expected, expected, Some(false));
    let changed = scope_receiver_binding(expected, ReceiverBinding { home: foreign_home, ..expected }, Some(true));
    assert(pending is Observe && moved is Refuse && changed is Refuse); // checks scope_receiver_binding_result with receiver_authority_client::check_scope_receiver_binding in fenced_timeout::receiver_authority::epoch_drift_requires_binding_and_exact_receiver
}

pub fn check_scope_entry(witness: &str) {
    let expired = scope_entry(0, Some(witness));
    let entered = scope_entry(1, Some(witness));
    let quiet = scope_entry(1, None);
    assert(expired is None && entered == Some(Some(witness)) && quiet == Some(None)); // checks scope_entry_result with receiver_authority_client::check_scope_entry in fenced_timeout::receiver_authority::entry_preserves_the_witness_and_nested_completion
}

pub fn check_scope_assigns_shard(scope: &WorkScope<'_>, member: &str, shard: u16, canonical: u16)
    requires buckets_sorted(scope.buckets@),
{
    let observed = scope_assigns_shard(scope, member, shard, canonical);
    let wrong_shard = scope_assigns_shard(scope, scope.member_instance_id, 4, 5);
    assert(!wrong_shard && (observed <==> member@ == scope.member_instance_id@ && shard == canonical && scope.buckets@.contains(shard))); // checks scope_assigns_shard_result with receiver_authority_client::check_scope_assigns_shard in fenced_timeout::receiver_authority::placement_needs_the_lease_member_and_canonical_bucket
}

pub fn check_scope_completion() {
    let stopped = scope_completion::<u8>(None);
    let quiet = scope_completion::<u8>(Some(None));
    let output = scope_completion(Some(Some(7u8)));
    assert(stopped is PlacementEnded && quiet == ScopeCompletion::Complete(None) && output == ScopeCompletion::Complete(Some(7u8))); // checks scope_completion_result with receiver_authority_client::check_scope_completion in fenced_timeout::receiver_authority::entry_preserves_the_witness_and_nested_completion
}

}
