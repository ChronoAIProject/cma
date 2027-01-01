use cma_core_store::retained_provider_readback::revive_dispatch_rules::{
    dispatch_is_retained, dispatched_pair, lower_hex_32, revive_dispatch_authorized, revive_dispatch_request,
    stored_dispatch, ReviveDispatchFacts,
};
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use vstd::prelude::*;

verus! {
    pub fn a_boot_has_exactly_32_lowercase_digits() {
        let exact = lower_hex_32(&[b'f'; 32]);
        let upper_bytes = [b'F'; 32];
        let ghost upper_first = upper_bytes@[0];
        let upper = lower_hex_32(&upper_bytes);
        let short = lower_hex_32(&[b'f'; 31]);
        let long = lower_hex_32(&[b'f'; 64]);
        assert(upper_first == 70);
        assert(exact && !upper && !short && !long); // checks lower_hex_32_rule with retained_revive_dispatch_client::a_boot_has_exactly_32_lowercase_digits in retained_revive_dispatch::a_boot_has_exactly_32_lowercase_digits
    }

    pub fn a_batch_goes_only_to_a_new_boot_of_the_retained_runtime() {
        proof {
            reveal_strlit("b1");
            reveal_strlit("b2");
            assert("b1"@[1] != "b2"@[1]);
        }
        let facts = ReviveDispatchFacts {
            kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::Executing,
            status: SandboxStatus::Reviving, same_sandbox: true, owner_epoch: 3, generation: 7,
            newest_generation: 7, boot_is_exact: true, payload_is_exact: true, runtime: "b1",
            retained_runtime: Some("b1"), boot: "b2", stopped_boot: Some("b1"), home: "b1",
            retained_home: Some("b1"),
        };
        let sent = revive_dispatch_authorized(&facts);
        let same_boot = revive_dispatch_authorized(&ReviveDispatchFacts { boot: "b1", ..facts });
        let old_runtime = revive_dispatch_authorized(&ReviveDispatchFacts { runtime: "b2", ..facts });
        let other_home = revive_dispatch_authorized(&ReviveDispatchFacts { home: "b2", ..facts });
        let no_home = revive_dispatch_authorized(&ReviveDispatchFacts { retained_home: None, ..facts });
        let old = revive_dispatch_authorized(&ReviveDispatchFacts { newest_generation: 8, ..facts });
        let unclaimed = revive_dispatch_authorized(&ReviveDispatchFacts { owner_epoch: 0, ..facts });
        let fenced = revive_dispatch_authorized(&ReviveDispatchFacts { phase: OpExecPhase::FencingRollback, ..facts });
        let ghost refused = !same_boot && !old_runtime && !other_home && !no_home && !old && !unclaimed && !fenced;
        assert(sent && refused); // checks revive_dispatch_authorized_rule with retained_revive_dispatch_client::a_batch_goes_only_to_a_new_boot_of_the_retained_runtime in retained_revive_dispatch::a_batch_goes_only_to_a_new_boot_of_the_retained_runtime
    }

    pub fn a_dispatch_names_one_sandbox_and_generation() {
        let same = revive_dispatch_request(true, true, true, 7, 7);
        let child = revive_dispatch_request(false, true, true, 7, 7);
        let other = revive_dispatch_request(true, false, true, 7, 7);
        let foreign = revive_dispatch_request(true, true, false, 7, 7);
        let older = revive_dispatch_request(true, true, true, 7, 6);
        assert(same && !child && !other && !foreign && !older); // checks revive_dispatch_request_rule with retained_revive_dispatch_client::a_dispatch_names_one_sandbox_and_generation in retained_revive_dispatch::a_dispatch_names_one_sandbox_and_generation
    }

    pub fn one_operation_records_one_dispatch() {
        let first = stored_dispatch(None);
        let repeated = stored_dispatch(Some(true));
        let other = stored_dispatch(Some(false));
        assert(first is Record && repeated is Recorded && other is Conflict); // checks stored_dispatch_rule with retained_revive_dispatch_client::one_operation_records_one_dispatch in retained_revive_dispatch::one_operation_records_one_dispatch
    }

    pub fn a_receiver_needs_a_dispatch_and_a_permit(dispatch: u64, permit: u8) {
        let both = dispatched_pair(Some(dispatch), Some(permit));
        let unsent = dispatched_pair(None::<u64>, Some(permit));
        let unpermitted = dispatched_pair(Some(dispatch), None::<u8>);
        let ghost exact = both == Some((dispatch, permit)) && unsent is None && unpermitted is None;
        assert(exact); // checks dispatched_pair_rule with retained_revive_dispatch_client::a_receiver_needs_a_dispatch_and_a_permit in retained_revive_dispatch::a_row_needs_both_its_dispatch_and_its_permit
    }

    pub fn a_dispatch_needs_the_image_of_its_runtime() {
        proof {
            reveal_strlit("b1");
            reveal_strlit("b2");
            assert("b1"@[1] != "b2"@[1]);
        }
        let facts = ReviveDispatchFacts {
            kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::Executing,
            status: SandboxStatus::Reviving, same_sandbox: true, owner_epoch: 3, generation: 7,
            newest_generation: 7, boot_is_exact: true, payload_is_exact: true, runtime: "b1",
            retained_runtime: Some("b1"), boot: "b2", stopped_boot: Some("b1"), home: "b1",
            retained_home: Some("b1"),
        };
        let kept = dispatch_is_retained(&facts, Some("b1"), "b1");
        let other = dispatch_is_retained(&facts, Some("b2"), "b1");
        let unnamed = dispatch_is_retained(&facts, None, "b1");
        let fenced = dispatch_is_retained(&ReviveDispatchFacts { phase: OpExecPhase::FencingRollback, ..facts }, Some("b1"), "b1");
        assert(kept && !other && !unnamed && !fenced); // checks retained_dispatch_rule with retained_revive_dispatch_client::a_dispatch_needs_the_image_of_its_runtime in retained_revive_dispatch::a_dispatch_needs_the_image_of_its_runtime
    }

}
