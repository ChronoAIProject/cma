use cma_core_store::create_rollback::home_dispatch_rules::{
    home_answer_accepted, home_answer_write, home_expiry_window, home_is_unbound, home_replay_step,
    home_send_window, original_send_retained, HomeAnswerWrite, HomeAttachments, HomeMarker,
    HomeReplayStep,
};
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {
    pub fn a_rollback_never_sends() {
        let executing = home_send_window(OpExecPhase::Executing);
        let rollback = home_send_window(OpExecPhase::FencingRollback);
        assert(executing is Some && executing->0@ == "$lt"@ && rollback is None); // checks home_send_window_rule with home_dispatch_client::a_rollback_never_sends in home_dispatch::a_home_request_is_sent_only_before_the_deadline
    }

    pub fn only_a_cold_create_has_an_unanswered_request() {
        let cold = home_expiry_window(MajorOpKind::ProvisionSandbox, false);
        let native = home_expiry_window(MajorOpKind::ProvisionSandbox, true);
        let prepared = home_expiry_window(MajorOpKind::ClaimPreparedSandbox, false);
        assert(cold is Some && cold->0@ == "$gte"@ && native is None && prepared is None); // checks home_expiry_window_rule with home_dispatch_client::only_a_cold_create_has_an_unanswered_request in home_dispatch::a_home_request_is_sent_only_before_the_deadline
    }

    pub fn a_bound_home_waits_for_no_answer() {
        let empty = HomeAttachments { released: false, has_receipt: false, has_native_pool: false, native_volume: false };
        let waiting = home_is_unbound(empty);
        let released = home_is_unbound(HomeAttachments { released: true, ..empty });
        let bound = home_is_unbound(HomeAttachments { has_receipt: true, ..empty });
        let pooled = home_is_unbound(HomeAttachments { has_native_pool: true, ..empty });
        let native = home_is_unbound(HomeAttachments { native_volume: true, ..empty });
        assert(waiting && !released && !bound && !pooled && !native); // checks home_unbound_rule with home_dispatch_client::a_bound_home_waits_for_no_answer in home_dispatch::an_unbound_home_keeps_its_original_sender
    }

    pub fn both_markers_name_the_original_sender() {
        let both = original_send_retained(true, true);
        let sent = original_send_retained(true, false);
        let origin = original_send_retained(false, true);
        assert(both && !sent && !origin); // checks original_send_rule with home_dispatch_client::both_markers_name_the_original_sender in home_dispatch::an_unbound_home_keeps_its_original_sender
    }

    pub fn a_later_caller_reads_or_observes() {
        let foreign = home_replay_step(HomeMarker::Foreign, true);
        let waiting = home_replay_step(HomeMarker::Single, false);
        let historical = home_replay_step(HomeMarker::Plain, false);
        let answered = home_replay_step(HomeMarker::Single, true);
        assert(foreign is Refuse && waiting is Observe && historical is Observe && answered is ReadAnswer); // checks home_replay_rule with home_dispatch_client::a_later_caller_reads_or_observes in home_dispatch::a_later_worker_never_sends_again
    }

    pub fn an_answer_has_its_custody_and_request() {
        let exact = home_answer_accepted(true, true);
        let foreign = home_answer_accepted(false, true);
        let changed = home_answer_accepted(true, false);
        assert(exact && !foreign && !changed); // checks home_answer_rule with home_dispatch_client::an_answer_has_its_custody_and_request in home_dispatch::an_answer_needs_its_original_request
    }

    pub fn a_second_answer_conflicts_under_the_same_custody() {
        let written = home_answer_write(true, false);
        let held = home_answer_write(false, true);
        let lost = home_answer_write(false, false);
        assert(written is Applied && held is Conflict && lost is Superseded); // checks home_answer_write_rule with home_dispatch_client::a_second_answer_conflicts_under_the_same_custody in home_dispatch::a_refused_answer_conflicts_only_under_its_custody
    }
}
