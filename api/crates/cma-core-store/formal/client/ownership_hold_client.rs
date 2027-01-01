use cma_core_store::agent_failure_pacing::ownership::rules::*;
use cma_sandbox_domain::status::SandboxStatus;
use vstd::prelude::*;

verus! {

fn quiet_sandbox<'a>() -> (sandbox: HoldSandbox<'a>)
    ensures
        sandbox.id == "box-a" && sandbox.owner == "owner-a" && sandbox.status is Active && sandbox.runtime,
        !sandbox.operation && !sandbox.checkpoint_capture && !sandbox.runtime_update && !sandbox.runtime_provision,
        !sandbox.suspended_runtime && !sandbox.home_recovery && !sandbox.unpublished_recovery && !sandbox.archive_pending,
{
    HoldSandbox {
        id: "box-a", owner: "owner-a", status: SandboxStatus::Active, runtime: true, operation: false,
        checkpoint_capture: false, runtime_update: false, runtime_provision: false, suspended_runtime: false,
        home_recovery: false, unpublished_recovery: false, archive_pending: false,
    }
}

fn any_lifecycle_work_ends_the_hold() {
    let agent = HoldAgent { reattachable: true, deleted: false, sandbox: "box-a", owner: "owner-a" };
    let sandbox = quiet_sandbox();
    let exact = hold_eligible(&agent, &sandbox);
    let stopped = hold_eligible(&HoldAgent { reattachable: false, ..agent }, &sandbox);
    let deleted = hold_eligible(&HoldAgent { deleted: true, ..agent }, &sandbox);
    let moved = hold_eligible(&HoldAgent { sandbox: "box-ab", ..agent }, &sandbox);
    let foreign = hold_eligible(&HoldAgent { owner: "owner-ab", ..agent }, &sandbox);
    let paused = hold_eligible(&agent, &HoldSandbox { status: SandboxStatus::Paused, ..sandbox });
    let unbound = hold_eligible(&agent, &HoldSandbox { runtime: false, ..sandbox });
    let busy = hold_eligible(&agent, &HoldSandbox { operation: true, ..sandbox });
    let capture = hold_eligible(&agent, &HoldSandbox { checkpoint_capture: true, ..sandbox });
    let update = hold_eligible(&agent, &HoldSandbox { runtime_update: true, ..sandbox });
    let provision = hold_eligible(&agent, &HoldSandbox { runtime_provision: true, ..sandbox });
    let suspended = hold_eligible(&agent, &HoldSandbox { suspended_runtime: true, ..sandbox });
    let home = hold_eligible(&agent, &HoldSandbox { home_recovery: true, ..sandbox });
    let unpublished = hold_eligible(&agent, &HoldSandbox { unpublished_recovery: true, ..sandbox });
    let archive = hold_eligible(&agent, &HoldSandbox { archive_pending: true, ..sandbox });
    proof {
        reveal_strlit("box-a"); reveal_strlit("box-ab"); reveal_strlit("owner-a"); reveal_strlit("owner-ab");
        assert("box-a"@.len() != "box-ab"@.len());
        assert("owner-a"@.len() != "owner-ab"@.len());
    }
    assert(exact && !stopped && !deleted && !moved && !foreign && !paused && !unbound && !busy && !capture && !update && !provision && !suspended && !home && !unpublished && !archive); // checks hold_eligible_rule with ownership_hold_client::any_lifecycle_work_ends_the_hold in ownership_hold::any_changed_custody_ends_the_hold
}

fn key_texts_and_numbers_are_bounded() {
    let numbers = HoldNumbers { generation: 1, attempts: 0, command_generation: 0, provision_generation: None, high_water: 0 };
    let texts: [usize; 2] = [1, 512];
    let long: [usize; 2] = [1, 513];
    let empty: [usize; 2] = [0, 1];
    let exact = hold_key_valid(&texts, Some(512), &numbers);
    let over = hold_key_valid(&long, None, &numbers);
    let under = hold_key_valid(&empty, None, &numbers);
    let boot = hold_key_valid(&texts, Some(0), &numbers);
    let generation = hold_key_valid(&texts, None, &HoldNumbers { generation: 0, ..numbers });
    let attempts = hold_key_valid(&texts, None, &HoldNumbers { attempts: 0x1_0000_0000, ..numbers });
    let command = hold_key_valid(&texts, None, &HoldNumbers { command_generation: -1, ..numbers });
    let provision = hold_key_valid(&texts, None, &HoldNumbers { provision_generation: Some(0), ..numbers });
    let water = hold_key_valid(&texts, None, &HoldNumbers { high_water: -1, ..numbers });
    proof { assert(texts@[0] == 1 && texts@[1] == 512 && long@[1] == 513 && empty@[0] == 0); }
    assert(exact && !over && !under && !boot && !generation && !attempts && !command && !provision && !water); // checks hold_key_valid_rule with ownership_hold_client::key_texts_and_numbers_are_bounded in ownership_hold::stored_hints_outside_the_known_format_do_not_hold
}

fn the_key_names_one_agent_and_runtime() {
    let numbers = HoldNumbers { generation: 1, attempts: 2, command_generation: 3, provision_generation: Some(4), high_water: 5 };
    let key = HoldKey {
        owner: "a", sandbox: "a", workspace: "a", worktree: "a", conversation: "a", ready_at: "a", runtime_id: "a",
        runtime_version: "a", bound_at: "a", boot_id: Some("a"), numbers };
    let exact = hold_key_matches(&key, &key);
    let owner = hold_key_matches(&HoldKey { owner: "ab", ..key }, &key);
    let sandbox = hold_key_matches(&HoldKey { sandbox: "ab", ..key }, &key);
    let workspace = hold_key_matches(&HoldKey { workspace: "ab", ..key }, &key);
    let worktree = hold_key_matches(&HoldKey { worktree: "ab", ..key }, &key);
    let conversation = hold_key_matches(&HoldKey { conversation: "ab", ..key }, &key);
    let ready = hold_key_matches(&HoldKey { ready_at: "ab", ..key }, &key);
    let runtime = hold_key_matches(&HoldKey { runtime_id: "ab", ..key }, &key);
    let version = hold_key_matches(&HoldKey { runtime_version: "ab", ..key }, &key);
    let bound = hold_key_matches(&HoldKey { bound_at: "ab", ..key }, &key);
    let boot = hold_key_matches(&HoldKey { boot_id: None, ..key }, &key);
    let attempt = hold_key_matches(&HoldKey { numbers: HoldNumbers { attempts: 3, ..numbers }, ..key }, &key);
    let provision = hold_key_matches(&HoldKey { numbers: HoldNumbers { provision_generation: None, ..numbers }, ..key }, &key);
    proof { reveal_strlit("a"); reveal_strlit("ab"); assert("a"@.len() != "ab"@.len()); }
    assert(exact && !owner && !sandbox && !workspace && !worktree && !conversation && !ready && !runtime && !version && !bound && !boot && !attempt && !provision); // checks hold_key_matches_rule with ownership_hold_client::the_key_names_one_agent_and_runtime in ownership_hold::any_changed_custody_ends_the_hold
}

fn the_stored_shape_is_exact() {
    let exact = hold_shape(11, 15, 4096);
    let field = hold_shape(12, 15, 4096);
    let key = hold_shape(11, 14, 4096);
    let large = hold_shape(11, 15, 4097);
    assert(exact && !field && !key && !large); // checks hold_shape_rule with ownership_hold_client::the_stored_shape_is_exact in ownership_hold::stored_hints_outside_the_known_format_do_not_hold
}

fn a_hint_lasts_one_minute_under_the_current_protocol() {
    let hint = HoldHint {
        version: 1, classifier: 1, owner_protocol: 1, receiver_lease_ms: 10_000, owner_epoch: 1, claimed_revision: 1,
        observed_at_ms: 1_000, until_ms: 61_000 };
    let exact = hold_hint_valid(&hint, 1, 10_000);
    let version = hold_hint_valid(&HoldHint { version: 2, ..hint }, 1, 10_000);
    let classifier = hold_hint_valid(&HoldHint { classifier: 2, ..hint }, 1, 10_000);
    let protocol = hold_hint_valid(&hint, 2, 10_000);
    let lease = hold_hint_valid(&hint, 1, 9_999);
    let epoch = hold_hint_valid(&HoldHint { owner_epoch: 0, ..hint }, 1, 10_000);
    let revision = hold_hint_valid(&HoldHint { claimed_revision: 0, ..hint }, 1, 10_000);
    let long = hold_hint_valid(&HoldHint { until_ms: 61_001, ..hint }, 1, 10_000);
    let extreme = hold_hint_valid(&HoldHint { observed_at_ms: i64::MIN, ..hint }, 1, 10_000);
    assert(exact && !version && !classifier && !protocol && !lease && !epoch && !revision && !long && !extreme); // checks hold_hint_valid_rule with ownership_hold_client::a_hint_lasts_one_minute_under_the_current_protocol in ownership_hold::stored_hints_outside_the_known_format_do_not_hold
}

fn a_hint_holds_until_just_before_its_end() {
    let early = hold_time(1_000, 61_000, 999);
    let first = hold_time(1_000, 61_000, 1_000);
    let last = hold_time(1_000, 61_000, 60_999);
    let over = hold_time(1_000, 61_000, 61_000);
    assert(early is Future && first is Held && last is Held && over is Expired); // checks hold_time_rule with ownership_hold_client::a_hint_holds_until_just_before_its_end in ownership_hold::a_current_hint_holds_only_its_exact_agent
}

fn an_observation_has_one_of_two_names(hexadecimal: &[u8], other: &[u8])
    requires hexadecimal@.len() == 64, forall |i: int| 0 <= i < 64 ==> #[trigger] hexadecimal@[i] == 97u8, other@.len() == 36,
{
    let digits = observation_named(hexadecimal, false);
    let canonical = observation_named(other, true);
    let neither = observation_named(other, false);
    assert(digits && canonical && !neither); // checks hold_observation_rule with ownership_hold_client::an_observation_has_one_of_two_names in ownership_hold::a_hint_needs_its_values_its_observation_and_its_key
}

fn a_hint_needs_its_values_its_observation_and_its_key() {
    let hint = HoldHint {
        version: 1, classifier: 1, owner_protocol: 1, receiver_lease_ms: 10_000, owner_epoch: 1, claimed_revision: 1,
        observed_at_ms: 1_000, until_ms: 61_000 };
    let exact = hint_accepted(&hint, 1, 10_000, true, true);
    let values = hint_accepted(&HoldHint { version: 2, ..hint }, 1, 10_000, true, true);
    let observation = hint_accepted(&hint, 1, 10_000, false, true);
    let key = hint_accepted(&hint, 1, 10_000, true, false);
    assert(exact && !values && !observation && !key); // checks hold_hint_accepted_rule with ownership_hold_client::a_hint_needs_its_values_its_observation_and_its_key in ownership_hold::a_hint_needs_its_values_its_observation_and_its_key
}

}
