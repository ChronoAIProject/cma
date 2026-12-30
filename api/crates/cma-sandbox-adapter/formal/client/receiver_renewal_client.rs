use cma_sandbox_adapter::receiver_renewal::{
    admits_late_revive_acquisition, matches_prepared_revive_streams, prepared_revive_poll_allowed,
};
use cma_sandbox_adapter::receiver_renewal::{
    advances_revive_receiver, authorizes_prepared_revive_send, matches_renewal_exchange,
    matches_renewal_pod, plan_late_revive_grant, RenewalPod, RenewalPodIp, RenewalReceiver,
    ReviveGrantAction, ReviveReceiverStage,
};
use vstd::prelude::*;

verus! {
    pub fn check_renewal_exchange(left: RenewalReceiver<'_>, right: RenewalReceiver<'_>, saved: &str, sent: &str) {
        let matches = matches_renewal_exchange(left, right, Some(saved), Some(sent));
        let ghost exact =
            left.handle@ == right.handle@
            && left.sandbox_id@ == right.sandbox_id@
            && left.boot_id@ == right.boot_id@
            && left.home_identity@ == right.home_identity@
            && left.member@ == right.member@
            && left.generation == right.generation
            && left.protocol == right.protocol
            && left.epoch == right.epoch
            && saved@ == sent@;
        assert(matches == exact); // checks renewal_exchange_result with receiver_renewal::check_renewal_exchange in receiver_renewal::requires_the_exact_receiver_and_issued_nonce
        let absent = matches_renewal_exchange(left, right, None, Some(sent));
        assert(!absent);
    }

    pub fn check_renewal_pod(old: RenewalPod<'_>, installed: RenewalPod<'_>) {
        let selected = matches_renewal_pod(old, installed);
        assert(selected ==> (
            old.handle@ == installed.handle@
            && old.pod_uid@ == installed.pod_uid@
            && old.transport_epoch == installed.transport_epoch
            && old.ip == installed.ip
            && old.restart_count == installed.restart_count
        ));
        let still_old = matches_renewal_pod(old, old);
        assert(still_old); // checks renewal_pod_result with receiver_renewal::check_renewal_pod in receiver_renewal::selects_only_the_exact_rejected_pod_incarnation
        let cross_family = matches_renewal_pod(
            RenewalPod { ip: RenewalPodIp::V4(0xA01_0203), ..old },
            RenewalPod { ip: RenewalPodIp::V6(0xA01_0203), ..old },
        );
        assert(!cross_family);
    }

    pub fn check_revive_receiver_order() {
        let challenge = advances_revive_receiver(ReviveReceiverStage::Prepared, ReviveReceiverStage::Challenged);
        assert(challenge);
        let confirm_proof = advances_revive_receiver(ReviveReceiverStage::Challenged, ReviveReceiverStage::ConfirmQualified);
        assert(confirm_proof);
        let confirm = advances_revive_receiver(ReviveReceiverStage::ConfirmQualified, ReviveReceiverStage::Acknowledged);
        assert(confirm);
        let confirm_too_early = advances_revive_receiver(ReviveReceiverStage::Challenged, ReviveReceiverStage::Acknowledged);
        assert(!confirm_too_early);
        let proofs = advances_revive_receiver(ReviveReceiverStage::Acknowledged, ReviveReceiverStage::Qualified);
        assert(proofs);
        let reopen = advances_revive_receiver(ReviveReceiverStage::Qualified, ReviveReceiverStage::Sending);
        assert(reopen);
        let early = advances_revive_receiver(ReviveReceiverStage::Acknowledged, ReviveReceiverStage::Sending);
        assert(!early); // checks revive_receiver_order with receiver_renewal::check_revive_receiver_order in receiver_renewal::revive_receiver_requires_completed_proofs_in_order
        let repeat = advances_revive_receiver(ReviveReceiverStage::Sending, ReviveReceiverStage::Sending);
        assert(!repeat);
    }

    pub fn check_revive_send_authority() {
        let equal = authorizes_prepared_revive_send(0, true);
        assert(!equal); // checks revive_send_authority with receiver_renewal::check_revive_send_authority in receiver_renewal::revive_send_requires_live_placement_before_the_deadline
        let future = authorizes_prepared_revive_send(1, true);
        let displaced = authorizes_prepared_revive_send(1, false);
        assert(future && !displaced);
    }

    pub fn check_revive_late_grant() {
        let missing_lease = plan_late_revive_grant(10_000, 0, 4_000, 1_000, 2_000, true);
        assert(missing_lease is Refuse); // checks revive_late_grant with receiver_renewal::check_revive_late_grant in receiver_renewal::late_revive_grant_refresh_respects_the_hard_stop_and_strict_coverage
        let short = plan_late_revive_grant(10_000, 1_500, 4_000, 1_000, 2_000, true);
        assert(short is Refresh);
        assert(match short {
            ReviveGrantAction::Refresh { operation, placement } => operation && !placement,
            _ => false,
        });
        let hard_stop = plan_late_revive_grant(1_000, 4_000, 4_000, 1_000, 2_000, true);
        let equality = plan_late_revive_grant(10_000, 1_000, 4_000, 1_000, 2_000, false);
        let sufficient = plan_late_revive_grant(10_000, 1_001, 4_000, 1_000, 2_000, false);
        assert(hard_stop is Refuse && equality is Refuse && sufficient is Admit);
    }

    pub fn check_revive_pending() {
        let queued = prepared_revive_poll_allowed(ReviveReceiverStage::Qualified, true);
        assert(!queued); // checks revive_poll_rule with receiver_renewal::check_revive_pending in receiver_renewal::revive_refuses_pending_before_send
        let sent = prepared_revive_poll_allowed(ReviveReceiverStage::Sending, true);
        let ready = prepared_revive_poll_allowed(ReviveReceiverStage::Qualified, false);
        assert(sent && ready);
    }

    pub fn check_revive_preparation() {
        let same = matches_prepared_revive_streams("sandbox", 2, Some("sandbox"), Some(2), Some((3, 3)));
        assert(!same); // checks revive_preparation_rule with receiver_renewal::check_revive_preparation in receiver_renewal::revive_requires_admitted_target_and_distinct_streams
        let wrong = matches_prepared_revive_streams("sandbox", 2, Some("sandbox"), Some(1), None);
        let exact = matches_prepared_revive_streams("sandbox", 2, Some("sandbox"), Some(2), Some((3, 4)));
        assert(!wrong && exact);
    }

    pub fn check_revive_acquisition() {
        let rolled_back = admits_late_revive_acquisition(true, false, "a", "a");
        assert(!rolled_back); // checks revive_acquisition_rule with receiver_renewal::check_revive_acquisition in receiver_renewal::late_acquisition_requires_executing_claimed_revive
        let wrong = admits_late_revive_acquisition(true, true, "a", "b");
        let exact = admits_late_revive_acquisition(true, true, "a", "a");
        assert(!wrong && exact);
    }
}
