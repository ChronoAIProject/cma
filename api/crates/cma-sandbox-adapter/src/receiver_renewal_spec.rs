verus! {
    pub open spec fn renewal_optional_text(value: Option<&str>) -> Option<Seq<char>> {
        match value {
            Some(text) => Some(text@),
            None => None,
        }
    }

    pub open spec fn renewal_exchange_rule(
        a: RenewalReceiver<'_>, b: RenewalReceiver<'_>,
        issued: Option<&str>, supplied: Option<&str>,
    ) -> bool {
        &&& (a.handle@, a.protocol, a.sandbox_id@, a.generation) ==
            (b.handle@, b.protocol, b.sandbox_id@, b.generation)
        &&& (a.boot_id@, a.home_identity@, a.member@, a.epoch) ==
            (b.boot_id@, b.home_identity@, b.member@, b.epoch)
        &&& renewal_optional_text(issued) == renewal_optional_text(supplied)
    }

    pub open spec fn renewal_pod_rule(a: RenewalPod<'_>, b: RenewalPod<'_>) -> bool {
        &&& (a.handle@, a.transport_epoch) == (b.handle@, b.transport_epoch)
        &&& renewal_optional_text(a.transport_sandbox_id) == renewal_optional_text(b.transport_sandbox_id)
        &&& renewal_optional_text(a.request_digest) == renewal_optional_text(b.request_digest)
        &&& (a.sandbox_name@, a.sandbox_uid@, a.pod_name@, a.pod_uid@) ==
            (b.sandbox_name@, b.sandbox_uid@, b.pod_name@, b.pod_uid@)
        &&& a.ip == b.ip
        &&& a.generation == b.generation
        &&& renewal_optional_text(a.container_id) == renewal_optional_text(b.container_id)
        &&& a.restart_count == b.restart_count
    }

    pub open spec fn renewal_exchange_result(
        a: RenewalReceiver<'_>, b: RenewalReceiver<'_>,
        issued: Option<&str>, supplied: Option<&str>, result: bool,
    ) -> bool {
        result == renewal_exchange_rule(a, b, issued, supplied)
    }

    pub open spec fn renewal_pod_result(a: RenewalPod<'_>, b: RenewalPod<'_>, result: bool) -> bool {
        result == renewal_pod_rule(a, b)
    }

    pub open spec fn revive_receiver_stage_index(stage: ReviveReceiverStage) -> int {
        match stage {
            ReviveReceiverStage::Prepared => 0,
            ReviveReceiverStage::Challenged => 1,
            ReviveReceiverStage::ConfirmQualified => 2,
            ReviveReceiverStage::Acknowledged => 3,
            ReviveReceiverStage::Qualified => 4,
            ReviveReceiverStage::Sending => 5,
        }
    }

    pub open spec fn revive_receiver_order(
        current: ReviveReceiverStage, next: ReviveReceiverStage,
    ) -> bool {
        revive_receiver_stage_index(next) == revive_receiver_stage_index(current) + 1
    }

    pub open spec fn revive_send_authority(remaining_ns: u128, placed: bool) -> bool {
        remaining_ns != 0 && placed
    }

    pub open spec fn revive_late_grant(
        hard: i64, operation: i64, placement: i64, lease: i64, target: i64,
        refresh: bool, action: ReviveGrantAction,
    ) -> bool {
        let live = hard > lease && operation > 0 && placement > 0;
        let sufficient = operation > lease && placement > lease;
        let renew = refresh && (operation < target || placement < target);
        match action {
            ReviveGrantAction::Refuse => !live || !renew && !sufficient,
            ReviveGrantAction::Refresh { operation: op, placement: place } =>
                live && renew && op == (operation < target) && place == (placement < target),
            ReviveGrantAction::Admit => live && !renew && sufficient,
        }
    }

    pub open spec fn revive_poll_rule(stage: ReviveReceiverStage, pending: bool) -> bool {
        pending ==> stage is Sending
    }

    pub open spec fn revive_preparation_rule(
        sandbox: &str, generation: u64, bound_sandbox: Option<&str>, bound_generation: Option<u64>,
        slots: Option<(u64, u64)>,
    ) -> bool {
        &&& renewal_optional_text(bound_sandbox) == Some(sandbox@)
        &&& bound_generation == Some(generation)
        &&& match slots {
            Some(pair) => pair.0 != pair.1,
            None => true,
        }
    }

    pub open spec fn revive_acquisition_rule(
        is_revive: bool, is_executing: bool, claimed: &str, candidate: &str,
    ) -> bool {
        (is_revive, is_executing, claimed@) == (true, true, candidate@)
    }
}
