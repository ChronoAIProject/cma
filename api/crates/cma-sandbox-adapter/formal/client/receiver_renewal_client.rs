use cma_sandbox_adapter::receiver_renewal::{
    advances_revive_receiver, matches_renewal_exchange, matches_renewal_pod, RenewalPod,
    RenewalPodIp, RenewalReceiver, ReviveReceiverStage,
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
}
