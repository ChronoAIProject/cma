use cma_conversation_domain::attachment_admission::{
    attachment_fits, attachment_runtime_is_ready, attachment_target_is_ready, valid_attachment_id,
    valid_attachment_key, valid_attachment_media_type,
};
use cma_conversation_domain::lifecycle_report::{
    active_publication, agent_status_source, lifecycle_report, turn_is_interruptible, ActivePublication,
    AgentStatusSource, LifecycleReport,
};
use cma_conversation_domain::queued_promotion::{input_is_promotable, valid_queued_promotion, QueuedPromotion};
use cma_conversation_domain::response_source::{
    output_memo_use, remembers_covered_read, response_ends, response_source_is_current, valid_response_row,
    valid_response_start, OutputMemoUse,
};
use cma_conversation_domain::task_progress::{
    agent_task_progress, gap_damages_turn, has_open_task_work, inside_recorded_log, logged_task_progress,
    task_in_sandbox, CompletedTurn, TaskLogEvent, TaskProgress,
};
use cma_conversation_domain::lifecycle_states::{AgentState, LifecycleOperation, OperationPhase, SandboxState};

verus! {

pub fn check_task_in_sandbox() {
    let own = task_in_sandbox(TaskProgress::Completed, SandboxState::Active);
    let paused = task_in_sandbox(TaskProgress::Working, SandboxState::Pausing);
    let failed = task_in_sandbox(TaskProgress::Failed, SandboxState::Paused);
    let retired = task_in_sandbox(TaskProgress::Completed, SandboxState::Retired);
    let starting = task_in_sandbox(TaskProgress::Unknown, SandboxState::Rotating);
    let lost = task_in_sandbox(TaskProgress::Working, SandboxState::Failed);
    assert(own is Completed && paused is Paused && failed is Failed && retired is Stopped && starting is Starting && lost is Failed); // checks task_in_sandbox_rule with check_task_in_sandbox in task_progress::a_task_follows_its_sandbox
}

pub fn check_agent_task() {
    let ready = agent_task_progress(AgentState::Ready);
    let restarting = agent_task_progress(AgentState::Restarting);
    let deleting = agent_task_progress(AgentState::Deleting);
    let waiting = agent_task_progress(AgentState::WaitingApproval);
    let failed = agent_task_progress(AgentState::Failed);
    assert(ready is None && restarting == Some(TaskProgress::Starting) && deleting == Some(TaskProgress::Stopped) && waiting == Some(TaskProgress::WaitingApproval) && failed == Some(TaskProgress::Failed)); // checks agent_task_rule with check_agent_task in task_progress::every_other_agent_status_names_the_progress
}

pub fn check_open_task_work() {
    let idle = has_open_task_work(false, None, false, false, false);
    let pending = has_open_task_work(true, None, false, false, false);
    let active = has_open_task_work(false, Some(4), false, false, false);
    let queued = has_open_task_work(false, None, true, false, false);
    let unconfirmed = has_open_task_work(false, None, false, true, false);
    let first = has_open_task_work(false, None, false, false, true);
    assert(!idle && pending && active && queued && unconfirmed && first); // checks open_task_work_rule with check_open_task_work in task_progress::open_work_keeps_a_ready_agent_working
}

pub fn check_read_head() {
    let last = inside_recorded_log(true, 4, 4);
    let ahead = inside_recorded_log(true, 5, 4);
    let foreign = inside_recorded_log(false, 4, 4);
    assert(last && !ahead && !foreign); // checks read_head_rule with check_read_head in task_progress::rows_count_up_to_the_recorded_head
}

pub fn check_turn_gap() {
    let inside = gap_damages_turn(true, 2, 3, 4);
    let start = gap_damages_turn(true, 3, 3, 4);
    let end = gap_damages_turn(true, 2, 4, 4);
    let foreign = gap_damages_turn(false, 2, 3, 4);
    assert(inside && !start && !end && !foreign); // checks turn_gap_rule with check_turn_gap in task_progress::a_gap_inside_the_turn_fails_the_task
}

pub fn check_task_outcome() {
    let done = logged_task_progress(TaskLogEvent::TurnCompleted, false, CompletedTurn::Later);
    let setup = logged_task_progress(TaskLogEvent::TurnCompleted, false, CompletedTurn::Setup);
    let unnamed = logged_task_progress(TaskLogEvent::TurnCompleted, false, CompletedTurn::Unnamed);
    let damaged = logged_task_progress(TaskLogEvent::TurnCompleted, true, CompletedTurn::Task);
    let stopped = logged_task_progress(TaskLogEvent::TurnInterrupted, false, CompletedTurn::Later);
    let other = logged_task_progress(TaskLogEvent::Other, false, CompletedTurn::Later);
    assert(done is Completed && setup is NotStarted && unnamed is Unknown && damaged is Failed && stopped is Stopped && other is Unknown); // checks task_outcome_rule with check_task_outcome in task_progress::the_latest_row_names_the_outcome
}

pub fn check_response_source() {
    let exact = response_source_is_current(Some(4), Some(4), 8, 8);
    let unbound = response_source_is_current(None, None, 8, 8);
    let old = response_source_is_current(Some(4), Some(4), 7, 8);
    let other = response_source_is_current(Some(4), Some(5), 8, 8);
    assert(exact && unbound && !old && !other); // checks response_source_rule with check_response_source in response_source::a_source_matches_its_head_and_turn
}

pub fn check_response_start() {
    let valid = valid_response_start(4, Some((4, true)), 200);
    let long = valid_response_start(4, Some((4, true)), 201);
    let later = valid_response_start(4, Some((5, true)), 2);
    let unnamed = valid_response_start(4, Some((4, false)), 2);
    let empty = valid_response_start(4, None, 0);
    assert(valid && !long && !later && !unnamed && !empty); // checks response_start_rule with check_response_start in response_source::a_response_starts_with_its_turn
}

pub fn check_response_row() {
    let next = valid_response_row(4, 2, 6, 6, true);
    let gap = valid_response_row(4, 2, 7, 8, true);
    let ahead = valid_response_row(4, 2, 6, 5, true);
    let foreign = valid_response_row(4, 2, 6, 6, false);
    let wrapped = valid_response_row(u64::MAX, 1, 0, 6, true);
    assert(next && !gap && !ahead && !foreign && !wrapped); // checks response_row_rule with check_response_row in response_source::response_rows_follow_each_other
}

pub fn check_response_end() {
    let head = response_ends(4, 8, 8, false);
    let next = response_ends(4, 7, 8, true);
    let own = response_ends(4, 4, 8, true);
    let open = response_ends(4, 7, 8, false);
    assert(head && next && !own && !open); // checks response_end_rule with check_response_end in response_source::a_response_ends_at_the_head_or_the_next_turn
}

pub fn check_output_memo() {
    let other = output_memo_use(false, false, Some(true));
    let covered = output_memo_use(true, true, Some(true));
    let bound = output_memo_use(true, true, Some(false));
    let unnamed = output_memo_use(true, true, None);
    let compare = output_memo_use(true, false, Some(false));
    let whole = output_memo_use(true, false, None);
    assert(other is Miss && covered is Serve && bound is Miss && unnamed is Miss && compare is Compare && whole is Serve); // checks output_memo_rule with check_output_memo in response_source::a_kept_output_serves_only_its_own_reads
}

pub fn check_covered_read() {
    let last = remembers_covered_read(true, 63);
    let full = remembers_covered_read(true, 64);
    let partial = remembers_covered_read(false, 0);
    assert(last && !full && !partial); // checks covered_read_rule with check_covered_read in response_source::a_complete_copy_remembers_sixty_four_reads
}

pub fn check_lifecycle_report() {
    let quiesced = lifecycle_report(true, true, true, true);
    let credential = lifecycle_report(false, true, true, true);
    let failed = lifecycle_report(false, false, true, true);
    let status = lifecycle_report(false, false, false, true);
    let nothing = lifecycle_report(false, false, false, false);
    assert(quiesced is RecoveryQuiesced && credential is CredentialChanged && failed is Failed && status is StatusChanged && nothing is Nothing); // checks lifecycle_report_rule with check_lifecycle_report in lifecycle_report::a_change_reports_one_thing
}

pub fn check_publication_event() {
    let revived = active_publication(SandboxState::Reviving, LifecycleOperation::ReviveSandbox, OperationPhase::Executing);
    let rolled_back = active_publication(SandboxState::Pausing, LifecycleOperation::PauseSandbox, OperationPhase::FencingRollback);
    let rotated = active_publication(SandboxState::Rotating, LifecycleOperation::UpdateSandboxImage, OperationPhase::Executing);
    let paused = active_publication(SandboxState::Pausing, LifecycleOperation::PauseSandbox, OperationPhase::Executing);
    let other = active_publication(SandboxState::Reviving, LifecycleOperation::UpdateSandboxImage, OperationPhase::Executing);
    assert(revived == Some(ActivePublication::Revived) && rolled_back == Some(ActivePublication::PauseRolledBack) && rotated == Some(ActivePublication::Rotated) && paused is None && other is None); // checks publication_event_rule with check_publication_event in lifecycle_report::only_a_recovery_makes_a_sandbox_active
}

pub fn check_agent_origin() {
    let pause = agent_status_source(Some(LifecycleOperation::PauseSandbox));
    let revive = agent_status_source(Some(LifecycleOperation::ReviveSandbox));
    let update = agent_status_source(Some(LifecycleOperation::UpdateSandboxImage));
    let retire = agent_status_source(Some(LifecycleOperation::Other));
    let none = agent_status_source(None);
    assert(pause is Logged && revive is Paused && update is Paused && retire is Unreported && none is Unreported); // checks agent_origin_rule with check_agent_origin in lifecycle_report::three_operations_report_their_agents
}

pub fn check_interruptible_turn() {
    let working = turn_is_interruptible(SandboxState::Active, AgentState::Working, false);
    let waiting = turn_is_interruptible(SandboxState::Active, AgentState::WaitingApproval, false);
    let ready = turn_is_interruptible(SandboxState::Active, AgentState::Ready, false);
    let stopping = turn_is_interruptible(SandboxState::Active, AgentState::Working, true);
    let paused = turn_is_interruptible(SandboxState::Pausing, AgentState::Working, false);
    assert(working && waiting && !ready && !stopping && !paused); // checks interruptible_turn_rule with check_interruptible_turn in lifecycle_report::an_interrupt_needs_a_running_turn
}

pub fn check_promotable_input() {
    let ordinary = input_is_promotable(true, true, false, false);
    let foreign = input_is_promotable(false, true, false, false);
    let placed = input_is_promotable(true, false, false, false);
    let startup = input_is_promotable(true, true, true, false);
    let task = input_is_promotable(true, true, false, true);
    assert(ordinary && !foreign && !placed && !startup && !task); // checks promotable_input_rule with check_promotable_input in queued_promotion::only_an_ordinary_editable_message_is_promoted
}

pub fn check_queued_promotion() {
    let promotion = QueuedPromotion {
        version: 1, named: true, distinct: true, same_actor: true, cancelled_unstarted: true, expected: 4, revision: 5,
        edited: Some(4),
    };
    let valid = valid_queued_promotion(promotion);
    let version = valid_queued_promotion(QueuedPromotion { version: 2, ..promotion });
    let other = valid_queued_promotion(QueuedPromotion { named: false, ..promotion });
    let shared = valid_queued_promotion(QueuedPromotion { distinct: false, ..promotion });
    let foreign = valid_queued_promotion(QueuedPromotion { same_actor: false, ..promotion });
    let started = valid_queued_promotion(QueuedPromotion { cancelled_unstarted: false, ..promotion });
    let late = valid_queued_promotion(QueuedPromotion { revision: 6, ..promotion });
    let edited = valid_queued_promotion(QueuedPromotion { edited: Some(5), ..promotion });
    assert(valid && !version && !other && !shared && !foreign && !started && !late && !edited); // checks queued_promotion_rule with check_queued_promotion in queued_promotion::a_promotion_cancels_the_next_revision
}

pub fn check_attachment_size() {
    let last = attachment_fits(20_971_520);
    let over = attachment_fits(20_971_521);
    assert(last && !over); // checks attachment_size_rule with check_attachment_size in attachment_admission::a_file_has_twenty_mebibytes_at_most
}

pub fn check_attachment_key() {
    let plain = valid_attachment_key("k~!");
    let spaced = valid_attachment_key("a b");
    let empty = valid_attachment_key("");
    proof {
        reveal_strlit("k~!");
        reveal_strlit("a b");
        reveal_strlit("");
        assert(is_ascii("k~!") && is_ascii("a b") && is_ascii(""));
        is_ascii_spec_bytes("k~!");
        is_ascii_spec_bytes("a b");
        is_ascii_spec_bytes("");
        assert("a b".spec_bytes()[1] == 0x20);
    }
    assert(plain && !spaced && !empty); // checks attachment_key_rule with check_attachment_key in attachment_admission::an_upload_key_is_visible_ascii
}

pub fn check_attachment_id() {
    let exact = valid_attachment_id("att_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");
    let upper = valid_attachment_id("att_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeF");
    let short = valid_attachment_id("att_0");
    let other = valid_attachment_id("tta_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");
    proof {
        reveal_strlit("att_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");
        reveal_strlit("att_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeF");
        reveal_strlit("att_0");
        reveal_strlit("tta_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");
        assert(is_ascii("att_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"));
        assert(is_ascii("att_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeF"));
        assert(is_ascii("att_0"));
        assert(is_ascii("tta_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"));
        is_ascii_spec_bytes("att_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");
        is_ascii_spec_bytes("att_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeF");
        is_ascii_spec_bytes("att_0");
        is_ascii_spec_bytes("tta_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef");
        assert("att_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeF".spec_bytes()[67] == 0x46);
        assert("tta_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".spec_bytes()[0] == 0x74);
    }
    assert(exact && !upper && !short && !other); // checks attachment_id_rule with check_attachment_id in attachment_admission::a_retained_id_is_a_lowercase_digest
}

pub fn check_media_type() {
    let plain = valid_attachment_media_type("a/b");
    let bare = valid_attachment_media_type("ab");
    let open = valid_attachment_media_type("a/");
    let twice = valid_attachment_media_type("a/b/c");
    let spaced = valid_attachment_media_type("a/ b");
    proof {
        reveal_strlit("a/b");
        reveal_strlit("ab");
        reveal_strlit("a/");
        reveal_strlit("a/b/c");
        reveal_strlit("a/ b");
        assert(is_ascii("a/b") && is_ascii("ab") && is_ascii("a/") && is_ascii("a/b/c") && is_ascii("a/ b"));
        is_ascii_spec_bytes("a/b");
        is_ascii_spec_bytes("ab");
        is_ascii_spec_bytes("a/");
        is_ascii_spec_bytes("a/b/c");
        is_ascii_spec_bytes("a/ b");
        assert("a/b/c".spec_bytes()[1] == 0x2f && "a/b/c".spec_bytes()[3] == 0x2f);
        assert("a/ b".spec_bytes()[1] == 0x2f && "a/ b".spec_bytes()[2] == 0x20);
        assert("ab".spec_bytes()[0] == 0x61 && "ab".spec_bytes()[1] == 0x62);
        assert("a/".spec_bytes().len() == 2 && "a/".spec_bytes()[1] == 0x2f && "a/".spec_bytes()[0] == 0x61);
        assert(cma_conversation_domain::attachment_admission::media_type_split("a/b".spec_bytes(), 1));
    }
    assert(plain && !bare && !open && !twice && !spaced); // checks media_type_rule with check_media_type in attachment_admission::a_media_type_has_two_names
}

pub fn check_attachment_target() {
    let ready = attachment_target_is_ready(true, true, true, AgentState::Working, false);
    let paused = attachment_target_is_ready(true, true, true, AgentState::Paused, false);
    let ending = attachment_target_is_ready(true, true, true, AgentState::Working, true);
    let sandbox = attachment_target_is_ready(false, true, true, AgentState::Working, false);
    let workspace = attachment_target_is_ready(true, false, true, AgentState::Working, false);
    let worktree = attachment_target_is_ready(true, true, false, AgentState::Working, false);
    assert(ready && !paused && !ending && !sandbox && !workspace && !worktree); // checks attachment_target_rule with check_attachment_target in attachment_admission::an_upload_needs_a_ready_place
}

pub fn check_attachment_runtime() {
    let ready = attachment_runtime_is_ready(true, true, true, false);
    let rebooted = attachment_runtime_is_ready(false, true, true, false);
    let bare = attachment_runtime_is_ready(true, false, true, false);
    let locked = attachment_runtime_is_ready(true, true, false, false);
    let restoring = attachment_runtime_is_ready(true, true, true, true);
    assert(ready && !rebooted && !bare && !locked && !restoring); // checks attachment_runtime_rule with check_attachment_runtime in attachment_admission::an_upload_needs_the_recorded_runtime
}

}
