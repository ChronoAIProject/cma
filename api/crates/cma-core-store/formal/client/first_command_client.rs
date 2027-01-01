use cma_conversation_types::sandbox::agent_io::AgentSourceKind;
use cma_core_store::agent_admission::{first_command::rules::*, rules::PromptPurpose};
use cma_sandbox_domain::{lease::MajorOpKind, status::AgentStatus};
use vstd::prelude::*;

verus! {

fn a_missing_or_other_name_never_counts() {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let own = is_exactly(Some("owner"), "owner");
    let other = is_exactly(Some("other"), "owner");
    let missing = is_exactly(None, "owner");
    assert(own && !other && !missing); // checks first_command_name_rule with first_command_client::a_missing_or_other_name_never_counts in agent_first_command::every_request_takes_its_own_path
}

fn a_lifecycle_request_speaks_only_for_its_owner() {
    proof { reveal_strlit("owner"); reveal_strlit("other"); }
    let own = FirstRequest { has_message: true, origin: RequestOrigin::Lifecycle, subject: Some("owner"), owner: "owner" };
    let onboarding = admission_path(own);
    let foreign = admission_path(FirstRequest { subject: Some("other"), ..own });
    let nobody = admission_path(FirstRequest { subject: None, ..own });
    let trigger = admission_path(FirstRequest { origin: RequestOrigin::Trigger, subject: None, ..own });
    let manual = admission_path(FirstRequest { origin: RequestOrigin::Other, subject: None, ..own });
    let silent = admission_path(FirstRequest { has_message: false, subject: None, ..own });
    assert(onboarding == Ok::<AdmissionPath, Unattributed>(AdmissionPath::Onboarding) && foreign is Err && nobody is Err && trigger == Ok::<AdmissionPath, Unattributed>(AdmissionPath::Trigger) && manual == Ok::<AdmissionPath, Unattributed>(AdmissionPath::NonLifecycle) && silent == Ok::<AdmissionPath, Unattributed>(AdmissionPath::NoFirstMessage)); // checks first_command_path_rule with first_command_client::a_lifecycle_request_speaks_only_for_its_owner in agent_first_command::every_request_takes_its_own_path
}

fn a_trigger_and_the_onboarding_bind_their_message() {
    let trigger = path_attaches(AdmissionPath::Trigger);
    let onboarding = path_attaches(AdmissionPath::Onboarding);
    let manual = path_attaches(AdmissionPath::NonLifecycle);
    let silent = path_attaches(AdmissionPath::NoFirstMessage);
    assert(trigger && onboarding && !manual && !silent); // checks first_command_binding_rule with first_command_client::a_trigger_and_the_onboarding_bind_their_message in agent_first_command::every_request_takes_its_own_path
}

fn only_a_starting_agent_has_a_startup() {
    let starting = agent_is_starting(AgentStatus::Starting);
    let ready = agent_is_starting(AgentStatus::Ready);
    let restarting = agent_is_starting(AgentStatus::Restarting);
    assert(starting && !ready && !restarting); // checks first_command_starting_rule with first_command_client::only_a_starting_agent_has_a_startup in agent_first_command::a_startup_is_read_only_for_a_starting_agent
}

fn another_operation_holds_no_startup() {
    let start = operation_starts_agent(MajorOpKind::StartAgent);
    let restart = operation_starts_agent(MajorOpKind::RestartAgent);
    let stop = operation_starts_agent(MajorOpKind::StopAgent);
    assert(start && !restart && !stop); // checks first_command_operation_rule with first_command_client::another_operation_holds_no_startup in agent_first_command::a_startup_is_read_only_for_a_starting_agent
}

fn a_later_operation_writes_no_evidence(admitted: u64)
    requires 0 < admitted < u64::MAX,
{
    let own = startup_is_held(admitted, admitted);
    let later = startup_is_held(admitted + 1, admitted);
    let earlier = startup_is_held(admitted - 1, admitted);
    assert(own && !later && !earlier); // checks first_command_fence_rule with first_command_client::a_later_operation_writes_no_evidence in agent_first_command::the_evidence_is_written_under_the_admitted_fence
}

fn only_a_startup_holds_its_command_back(fence: u64, revision: u64)
    requires fence > 1, revision > 1,
{
    let startup = first_reservation(Some(fence), Some(revision));
    let ready = first_reservation(None, None);
    assert(startup == (Reservation { fence, policy: revision, authorized: revision, waits: true }) && ready == (Reservation { fence: 1, policy: 0, authorized: 1, waits: false })); // checks first_command_reservation_rule with first_command_client::only_a_startup_holds_its_command_back in agent_first_command::a_startup_reserves_under_its_own_operation
}

fn a_startup_without_a_command_holds_nothing() {
    let blank = StoredEvidence { same_input: None, has_command: false, has_hold: false, has_input: false };
    let nothing = first_evidence(blank);
    let admitted = first_evidence(StoredEvidence { same_input: Some(true), ..blank });
    let held = first_evidence(StoredEvidence { has_hold: true, ..blank });
    let asked = first_evidence(StoredEvidence { has_input: true, ..blank });
    let command = first_evidence(StoredEvidence { has_command: true, has_hold: true, has_input: true, same_input: Some(true) });
    let changed = first_evidence(StoredEvidence { has_command: true, has_hold: true, has_input: true, same_input: Some(false) });
    assert(nothing is NoCommand && admitted is NoCommand && held is UnexpectedFunding && asked is UnexpectedFunding && command is Command && changed is ChangedInput); // checks first_command_evidence_rule with first_command_client::a_startup_without_a_command_holds_nothing in agent_first_command::a_startup_without_a_command_has_no_other_evidence
}

fn a_kept_message_is_the_admitted_one() {
    proof { reveal_strlit("payload"); reveal_strlit("other"); }
    let task = StoredPurpose::Named(PromptPurpose::Task);
    let own = KeptMessage { admitted_purpose: task, purpose: Some(PromptPurpose::Task), admitted_payload: Some("payload"), payload: "payload", admitted_desktop: Some(false), desktop: false };
    let same = message_is_admitted(own);
    let purpose = message_is_admitted(KeptMessage { purpose: Some(PromptPurpose::Setup), ..own });
    let dropped = message_is_admitted(KeptMessage { purpose: None, ..own });
    let legacy = message_is_admitted(KeptMessage { admitted_purpose: StoredPurpose::Null, purpose: None, ..own });
    let missing = message_is_admitted(KeptMessage { admitted_purpose: StoredPurpose::Missing, purpose: None, ..own });
    let unknown = message_is_admitted(KeptMessage { admitted_purpose: StoredPurpose::Other, ..own });
    let payload = message_is_admitted(KeptMessage { admitted_payload: Some("other"), ..own });
    let desktop = message_is_admitted(KeptMessage { admitted_desktop: Some(true), ..own });
    let unnamed = message_is_admitted(KeptMessage { admitted_desktop: None, ..own });
    assert(same && !purpose && !dropped && legacy && !missing && !unknown && !payload && !desktop && !unnamed); // checks first_command_message_rule with first_command_client::a_kept_message_is_the_admitted_one in agent_first_command::a_changed_first_message_is_refused
}

fn every_sender_needs_its_own_evidence() {
    proof { reveal_strlit("operation"); reveal_strlit("owner"); reveal_strlit("other"); }
    let sent = Some(OwnMessage { is_bound: false, is_command: true });
    let owner = source_is_admitted(CommandSource::Owner { reference: "operation", subject: Some("owner"), owner: "owner", message: sent }, "operation");
    let settled = source_is_admitted(CommandSource::Owner { reference: "operation", subject: Some("owner"), owner: "owner", message: None }, "operation");
    let elsewhere = source_is_admitted(CommandSource::Owner { reference: "other", subject: Some("owner"), owner: "owner", message: sent }, "operation");
    let foreign = source_is_admitted(CommandSource::Owner { reference: "operation", subject: Some("other"), owner: "owner", message: sent }, "operation");
    let bound = source_is_admitted(CommandSource::Owner { reference: "operation", subject: Some("owner"), owner: "owner", message: Some(OwnMessage { is_bound: true, is_command: true }) }, "operation");
    let exact = BoundMessage { agent: true, command: true, receipt: true };
    let trigger = source_is_admitted(CommandSource::Bound(Some(exact)), "operation");
    let receipt = source_is_admitted(CommandSource::Bound(Some(BoundMessage { receipt: false, ..exact })), "operation");
    let unbound = source_is_admitted(CommandSource::Bound(None), "operation");
    let nobody = source_is_admitted(CommandSource::Other, "operation");
    assert(owner && settled && !elsewhere && !foreign && !bound && trigger && !receipt && !unbound && !nobody); // checks first_command_source_rule with first_command_client::every_sender_needs_its_own_evidence in agent_first_command::every_sender_proves_its_first_command
}

fn a_first_command_keeps_every_identity() {
    proof { reveal_strlit("operation"); reveal_strlit("command"); reveal_strlit("response"); reveal_strlit("agent"); reveal_strlit("other"); reveal_strlit(""); }
    let source = CommandSource::Bound(Some(BoundMessage { agent: true, command: true, receipt: true }));
    let own = StoredCommand { operation: "operation", fence: 1, names_operation: true, command: ("command", "command"), response: (Some("response"), "response"), agent: ("agent", "agent"), same_receipt: true, source };
    let admitted = command_is_admitted(own);
    let unnumbered = command_is_admitted(StoredCommand { fence: 0, ..own });
    let unnamed = command_is_admitted(StoredCommand { operation: "", ..own });
    let moved = command_is_admitted(StoredCommand { names_operation: false, ..own });
    let command = command_is_admitted(StoredCommand { command: ("other", "command"), ..own });
    let response = command_is_admitted(StoredCommand { response: (None, "response"), ..own });
    let agent = command_is_admitted(StoredCommand { agent: ("other", "agent"), ..own });
    let receipt = command_is_admitted(StoredCommand { same_receipt: false, ..own });
    let sender = command_is_admitted(StoredCommand { source: CommandSource::Other, ..own });
    assert(admitted && !unnumbered && !unnamed && !moved && !command && !response && !agent && !receipt && !sender); // checks first_command_stored_rule with first_command_client::a_first_command_keeps_every_identity in agent_first_command::a_command_that_disagrees_with_its_admission_is_refused
}

fn only_an_open_startup_holds_the_command() {
    proof { reveal_strlit("pending_startup"); reveal_strlit("queued"); }
    let open = command_waits(Some("pending_startup"));
    let queued = command_waits(Some("queued"));
    let unnamed = command_waits(None);
    assert(open && !queued && !unnamed); // checks first_command_waiting_rule with first_command_client::only_an_open_startup_holds_the_command in agent_first_command::a_waiting_hold_is_unused
}

fn a_lost_or_other_hold_is_noticed() {
    proof { reveal_strlit("hold"); reveal_strlit("other"); }
    let none = hold_is_recorded(StoredHold::Null, None);
    let own = hold_is_recorded(StoredHold::Key("hold"), Some("hold"));
    let lost = hold_is_recorded(StoredHold::Key("hold"), None);
    let added = hold_is_recorded(StoredHold::Null, Some("hold"));
    let other = hold_is_recorded(StoredHold::Key("other"), Some("hold"));
    let damaged = hold_is_recorded(StoredHold::Other, None);
    assert(none && own && !lost && !added && !other && !damaged); // checks first_command_hold_rule with first_command_client::a_lost_or_other_hold_is_noticed in agent_first_command::the_agent_names_the_hold_of_its_command
}

fn a_waiting_command_has_an_unused_hold(units: u64)
    requires units > 0,
{
    proof { reveal_strlit("key"); reveal_strlit("owner"); reveal_strlit("agent"); reveal_strlit("other"); }
    let used = FundUse { settled: false, stopped: false, observed: 0, usage_is_final: false, has_model_calls: false, has_turn: false, has_runtime: false };
    let own = FundedCommand { key: (Some("key"), "key"), owner: (Some("owner"), "owner"), agent: (Some("agent"), "agent"), policy_is_valid: true, reserved_units: units, used };
    let running = FundedCommand { used: FundUse { observed: 1, has_turn: true, has_runtime: true, ..used }, ..own };
    let fresh = funding_is_valid(own, true);
    let billed = funding_is_valid(running, false);
    let spent = funding_is_valid(running, true);
    let turn = funding_is_valid(FundedCommand { used: FundUse { has_turn: true, ..used }, ..own }, true);
    let foreign = funding_is_valid(FundedCommand { owner: (Some("other"), "owner"), ..own }, false);
    let empty = funding_is_valid(FundedCommand { reserved_units: 0, ..own }, false);
    let policy = funding_is_valid(FundedCommand { policy_is_valid: false, ..own }, false);
    assert(fresh && billed && !spent && !turn && !foreign && !empty && !policy); // checks first_command_funding_rule with first_command_client::a_waiting_command_has_an_unused_hold in agent_first_command::a_waiting_hold_is_unused
}

fn a_command_leaves_only_its_own_startup(fence: i64)
    requires fence < i64::MAX,
{
    proof { reveal_strlit("queued"); reveal_strlit("interrupted"); reveal_strlit("pending_startup"); reveal_strlit("running"); reveal_strlit("in_progress"); reveal_strlit("waiting_action"); reveal_strlit("completed"); reveal_strlit("failed"); reveal_strlit("cancelled"); }
    let own = Release { names_operation: true, fence: Some(fence), status: Some("queued"), same_receipt: true };
    let queued = command_is_released(own, fence);
    let interrupted = command_is_released(Release { status: Some("interrupted"), ..own }, fence);
    let waiting = command_is_released(Release { status: Some("pending_startup"), ..own }, fence);
    let later = command_is_released(own, fence + 1);
    let unfenced = command_is_released(Release { fence: None, ..own }, fence);
    let receipt = command_is_released(Release { same_receipt: false, ..own }, fence);
    let operation = command_is_released(Release { names_operation: false, ..own }, fence);
    assert(queued && interrupted && !waiting && !later && !unfenced && !receipt && !operation); // checks first_command_release_rule with first_command_client::a_command_leaves_only_its_own_startup in agent_first_command::a_release_counts_only_for_its_own_startup
}

fn only_its_own_reservation_gives_a_command() {
    let new = newly_reserved(Reserved::New(7u64));
    let earlier = newly_reserved(Reserved::<u64>::Earlier);
    assert(new == Ok::<u64, EarlierCommand>(7u64) && earlier is Err); // checks first_command_new_rule with first_command_client::only_its_own_reservation_gives_a_command in agent_first_command::an_earlier_command_is_a_conflict
}

fn a_reused_command_is_never_missing() {
    let silent = stands_without_command(false);
    let reused = stands_without_command(true);
    assert(silent && !reused); // checks first_command_absent_rule with first_command_client::a_reused_command_is_never_missing in agent_first_command::a_startup_without_a_command_has_no_other_evidence
}

fn each_sender_brings_its_evidence() {
    let api = sender_evidence(AgentSourceKind::Api);
    let trigger = sender_evidence(AgentSourceKind::Trigger);
    let onboarding = sender_evidence(AgentSourceKind::Onboarding);
    let person = sender_evidence(AgentSourceKind::UserInterface);
    let channel = sender_evidence(AgentSourceKind::Channel);
    assert(api is Owner && trigger is Binding && onboarding is Binding && person is Nothing && channel is Nothing); // checks first_command_sender_rule with first_command_client::each_sender_brings_its_evidence in agent_first_command::every_sender_proves_its_first_command
}

} // verus!
