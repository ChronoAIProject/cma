use cma_core_store::agent_log_storage::publication_admission::rules::{
    exact_publication_request, DigestKind, Fingerprint, Request,
};
use cma_core_store::agent_worker_transaction::adoption_witness::rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus, OpExecPhase};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

fn digest<'a>(bytes: &'a [u8]) -> (result: Fingerprint<'a>)
    ensures result.kind is Generic, result.bytes@ == bytes@,
{
    Fingerprint { kind: DigestKind::Generic, bytes }
}

fn request<'a>(key: &'a str, at: &'a str, bytes: &'a [u8]) -> (result: Request<'a>)
    ensures result.key@ == key@, result.appended_at@ == at@, result.digest.kind is Generic, result.digest.bytes@ == bytes@,
{
    Request { key, appended_at: at, digest: digest(bytes) }
}

fn witness<'a>(version: i64, key: &'a str, at: &'a str, bytes: &'a [u8], effect: &'a [u8], expires: Option<u64>) -> (result: StoredWitness<'a>)
    ensures
        result.version == version, result.request.key == key, result.request.appended_at == at,
        result.request.digest.kind is Generic, result.request.digest.bytes@ == bytes@,
        result.lineage.kind is Generic, result.lineage.bytes@ == bytes@,
        result.source.kind is Generic, result.source.bytes@ == bytes@,
        result.effect.kind is Generic, result.effect.bytes@ == effect@,
        result.expires == expires, result.appended == Some(4u64),
{
    StoredWitness {
        version, lineage: digest(bytes), source: digest(bytes), effect: digest(effect),
        request: Request { key, appended_at: at, digest: digest(bytes) }, expires, appended: Some(4),
    }
}

fn a_stored_witness_is_complete(key: &str, other: &str, at: &str, bytes: &[u8], short: &[u8])
    requires
        0 < key.spec_bytes().len() <= 512, at.spec_bytes().len() <= 64, key@ != other@,
        bytes@.len() == 32, short@.len() == 31,
{
    let exact = witness_accepted(&witness(1, key, at, bytes, bytes, Some(9)), key);
    let foreign = witness_accepted(&witness(1, key, at, bytes, bytes, Some(9)), other);
    let version = witness_accepted(&witness(2, key, at, bytes, bytes, Some(9)), key);
    let effect = witness_accepted(&witness(1, key, at, bytes, short, Some(9)), key);
    let undated = witness_accepted(&witness(1, key, at, bytes, bytes, None), key);
    assert(exact && !foreign && !version && !effect && !undated); // checks witness_shape_rule with adoption_witness_client::a_stored_witness_is_complete in adoption_witness::a_stored_witness_keeps_its_exact_form
}

fn a_digest_has_one_form(bytes: &[u8], short: &[u8])
    requires bytes@.len() == 32, short@.len() == 31,
{
    let full = full_digest(&digest(bytes));
    let cut = full_digest(&digest(short));
    let foreign = full_digest(&Fingerprint { kind: DigestKind::UserDefined(128), bytes });
    assert(full && !cut && !foreign); // checks witness_digest_rule with adoption_witness_client::a_digest_has_one_form in adoption_witness::a_stored_witness_keeps_its_exact_form
}

fn a_lease_ends_at_its_second() {
    let before = lease_time(Some(10), Some(9));
    let at = lease_time(Some(10), Some(10));
    let unread = lease_time(None, Some(9));
    let clock = lease_time(Some(10), None);
    assert(before is Open && at is Ended && unread is Unknown && clock is Unknown); // checks witness_time_rule with adoption_witness_client::a_lease_ends_at_its_second in adoption_witness::a_lease_ends_at_its_recorded_second
}

fn the_earlier_end_counts() {
    let lease = expiry_ms(5, 7);
    let deadline = expiry_ms(7, 5);
    let first = expiry_ms(0, 7);
    let early = expiry_ms(-1, 7);
    assert(lease == Some(5u64) && deadline == Some(5u64) && first == Some(0u64) && early is None); // checks witness_expiry_rule with adoption_witness_client::the_earlier_end_counts in adoption_witness::a_witness_binds_the_earlier_lease_end
}

fn a_retry_names_the_same_operation(key: &str, other: &str, at: &str, bytes: &[u8], changed: &[u8])
    requires key@ != other@, bytes@ != changed@,
{
    let stored = request(key, at, bytes);
    let same = operation_matches(&stored, &request(key, at, bytes));
    let renamed = operation_matches(&stored, &request(other, at, bytes));
    let moved = operation_matches(&stored, &request(key, other, bytes));
    let edited = operation_matches(&stored, &request(key, at, changed));
    assert(same && !renamed && !edited && (moved <==> at@ == other@)); // checks witness_operation_rule with adoption_witness_client::a_retry_names_the_same_operation in adoption_witness::a_retry_must_name_the_same_operation
}

fn a_position_has_three_parts(agent: &str, other: &str)
    requires agent@ != other@,
{
    let stored = Position { incarnation: agent, revision: 4, last_seq: 9 };
    let same = same_position(&stored, &Position { incarnation: agent, ..stored });
    let foreign = same_position(&stored, &Position { incarnation: other, ..stored });
    let revised = same_position(&stored, &Position { revision: 5, ..stored });
    let longer = same_position(&stored, &Position { last_seq: 10, ..stored });
    assert(same && !foreign && !revised && !longer); // checks witness_position_rule with adoption_witness_client::a_position_has_three_parts in adoption_witness::a_witness_continues_only_its_unchanged_agent
}

fn an_admitted_witness_needs_its_live_lease<'a>(agent: &'a str, holder: &'a str, other: &str, end: &'a str, now: &'a str)
    requires holder@ != other@,
{
    let position = Position { incarnation: agent, revision: 4, last_seq: 9 };
    let lease = LeaseFacts { fence: 7, owner: holder, expires_at: Some(end) };
    let live = source_current(State::Admitted, &position, (7, end), &position, Some(lease), holder, now, |a: &'a str, b: &'a str| -> (r: bool) ensures r { true });
    let ended = source_current(State::Admitted, &position, (7, end), &position, Some(lease), holder, now, |a: &'a str, b: &'a str| -> (r: bool) ensures !r { false });
    let retired = source_current(State::Retired, &position, (7, end), &position, Some(lease), holder, now, |a: &'a str, b: &'a str| -> (r: bool) ensures r { true });
    let foreign = source_current(State::Admitted, &position, (7, end), &position, Some(lease), other, now, |a: &'a str, b: &'a str| -> (r: bool) ensures r { true });
    let refenced = source_current(State::Admitted, &position, (6, end), &position, Some(lease), holder, now, |a: &'a str, b: &'a str| -> (r: bool) ensures r { true });
    let absent = source_current(State::Admitted, &position, (7, end), &position, None, holder, now, |a: &'a str, b: &'a str| -> (r: bool) ensures r { true });
    assert(live && !ended && !retired && !foreign && !refenced && !absent); // checks witness_source_rule with adoption_witness_client::an_admitted_witness_needs_its_live_lease in adoption_witness::a_witness_continues_only_its_unchanged_agent
}

fn a_published_row_is_its_source(agent: &str, holder: &str, end: &str, bytes: &[u8], changed: &[u8])
    requires bytes@ != changed@,
{
    let position = Position { incarnation: agent, revision: 4, last_seq: 9 };
    let lease = Some(LeaseFacts { fence: 7, owner: holder, expires_at: Some(end) });
    let (stored, same, other) = (digest(bytes), digest(bytes), digest(changed));
    let exact = source_match(&position, &position, (&stored, Some(&same)), (7, end), lease);
    let edited = source_match(&position, &position, (&stored, Some(&other)), (7, end), lease);
    let unread = source_match(&position, &position, (&stored, None), (7, end), lease);
    let refenced = source_match(&position, &position, (&stored, Some(&same)), (8, end), lease);
    let moved = source_match(&position, &Position { last_seq: 10, ..position }, (&stored, None), (7, end), lease);
    assert(exact is Matches && edited is Differs && unread is Unreadable && refenced is Differs && moved is Differs); // checks witness_match_rule with adoption_witness_client::a_published_row_is_its_source in adoption_witness::a_published_row_is_checked_against_its_witness
}

fn a_later_attempt_replaces_a_retired_witness(agent: &str, bytes: &[u8], changed: &[u8])
    requires bytes@ != changed@,
{
    let stored = Position { incarnation: agent, revision: 4, last_seq: 9 };
    let later = Position { revision: 5, ..stored };
    let (effect, same, other) = (digest(bytes), digest(bytes), digest(changed));
    let allowed = replacement_permitted(State::Retired, &stored, &later, (&effect, Some(&same)), 7, Some(8));
    let admitted = replacement_permitted(State::Admitted, &stored, &later, (&effect, Some(&same)), 7, Some(8));
    let revision = replacement_permitted(State::Retired, &stored, &stored, (&effect, Some(&same)), 7, Some(8));
    let edited = replacement_permitted(State::Retired, &stored, &later, (&effect, Some(&other)), 7, Some(8));
    let fence = replacement_permitted(State::Retired, &stored, &later, (&effect, Some(&same)), 7, Some(7));
    assert(allowed && !admitted && !revision && !edited && !fence); // checks witness_replacement_rule with adoption_witness_client::a_later_attempt_replaces_a_retired_witness in adoption_witness::a_retired_witness_allows_only_the_same_effect
}

fn a_retired_witness_keeps_its_fence(agent: &str, bytes: &[u8], changed: &[u8])
    requires bytes@ != changed@,
{
    let stored = Position { incarnation: agent, revision: 4, last_seq: 9 };
    let (effect, same, other) = (digest(bytes), digest(bytes), digest(changed));
    let admitted = replacement_fence(State::Admitted, true, &stored, &stored, (&effect, Some(&same)));
    let published = replacement_fence(State::Published, false, &stored, &stored, (&effect, None));
    let retired = replacement_fence(State::Retired, true, &stored, &stored, (&effect, Some(&same)));
    let off = replacement_fence(State::Retired, false, &stored, &stored, (&effect, None));
    let unread = replacement_fence(State::Retired, true, &stored, &stored, (&effect, None));
    let edited = replacement_fence(State::Retired, true, &stored, &stored, (&effect, Some(&other)));
    assert(admitted is Refuse && published is Allow && retired is CheckLineage && off is Refuse && unread is Unreadable && edited is Refuse); // checks witness_fence_rule with adoption_witness_client::a_retired_witness_keeps_its_fence in adoption_witness::a_retired_witness_allows_only_the_same_effect
}

fn logs_follow_the_witness() {
    let two = log_positions(9, 2, 11);
    let gap = log_positions(9, 2, 12);
    let none = log_positions(9, 0, 9);
    let full = log_positions(u64::MAX, 1, 0);
    let ghost placed = two is Some && two->0@ =~= seq![10u64, 11u64];
    assert(placed && gap is None && none is Some && full is None); // checks witness_logs_rule with adoption_witness_client::logs_follow_the_witness in adoption_witness::original_logs_follow_the_witnessed_sequence
}

fn a_startup_has_its_original_open() {
    let start = StepFacts { status: AgentStatus::Starting, operation: Some((MajorOpKind::StartAgent, OpExecPhase::Executing)), original_open: Some("open"), conversation: None, stopping: None, deleted_at: None };
    let running = startup_step(&start);
    let unopened = startup_step(&StepFacts { original_open: None, ..start });
    let idle = startup_step(&StepFacts { operation: None, ..start });
    let ready = startup_step(&StepFacts { status: AgentStatus::Ready, ..start });
    assert(running && !unopened && !idle && !ready); // checks startup_step_rule with adoption_witness_client::a_startup_has_its_original_open in adoption_witness::only_an_executing_start_or_restart_is_pending
}

fn a_stopped_agent_has_no_step() {
    let restart = StepFacts { status: AgentStatus::Restarting, operation: Some((MajorOpKind::RestartAgent, OpExecPhase::Executing)), original_open: None, conversation: Some("c"), stopping: None, deleted_at: None };
    let running = step_pending(&restart);
    let unknown = step_pending(&StepFacts { conversation: None, ..restart });
    let stopping = step_pending(&StepFacts { stopping: Some("owner"), ..restart });
    let deleted = step_pending(&StepFacts { deleted_at: Some("12:00"), ..restart });
    let start = step_pending(&StepFacts { status: AgentStatus::Starting, operation: Some((MajorOpKind::StartAgent, OpExecPhase::Executing)), original_open: Some("open"), ..restart });
    assert(running && start && !unknown && !stopping && !deleted); // checks pending_step_rule with adoption_witness_client::a_stopped_agent_has_no_step in adoption_witness::only_an_executing_start_or_restart_is_pending
}

fn an_open_witness_blocks_the_claim() {
    let admitted = claim_blocked(Some(State::Admitted), true);
    let retired = claim_blocked(Some(State::Retired), false);
    let adoptable = claim_blocked(Some(State::Retired), true);
    let published = claim_blocked(Some(State::Published), false);
    let none = claim_blocked(None, false);
    assert(admitted && retired && !adoptable && !published && !none); // checks witness_claim_rule with adoption_witness_client::an_open_witness_blocks_the_claim in adoption_witness::an_open_witness_blocks_the_next_claim
}

/// The same inputs have one answer.
proof fn source_current_has_one_answer<'a, F: Fn(&'a str, &'a str) -> bool>(
    state: State, witness: &Position<'a>, held: (u64, &'a str), current: &Position<'a>, lease: Option<LeaseFacts<'a>>, holder: &str, now: &'a str, later: F, one: bool, other: bool,
)
    requires
        forall |expires: &'a str, now: &'a str| later.requires((expires, now)),
        forall |expires: &'a str, now: &'a str, yes: bool| !(#[trigger] later.ensures((expires, now), yes) && later.ensures((expires, now), !yes)),
        witness_source_rule(state, witness, held, current, lease, holder, now, later, one),
        witness_source_rule(state, witness, held, current, lease, holder, now, later, other),
    ensures
        one == other,
{
}

}
