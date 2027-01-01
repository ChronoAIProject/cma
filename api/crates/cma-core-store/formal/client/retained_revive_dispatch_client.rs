use cma_core_store::retained_provider_readback::revive_dispatch_rules::{
    dispatch_is_retained, dispatched_pair, lower_hex_32, receiver_is_named, revive_dispatch_authorized, revive_dispatch_request,
    stored_dispatch, ReviveDispatchFacts,
};
use cma_operation_runner::fenced_timeout::OperationResource;
use cma_sandbox_domain::{lease::MajorOpKind, status::SandboxStatus, OpExecPhase};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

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

    /// This many copies of the digit `a` or of the letter `G`.
    pub open spec fn digits(count: nat) -> Seq<u8> { Seq::new(count, |i: int| 97u8) }
    pub open spec fn letters(count: nat) -> Seq<u8> { Seq::new(count, |i: int| 71u8) }

    pub fn a_receiver_is_a_new_exact_boot(boot: &str, stopped: &str, malformed: &str, payload: &str, damaged: &str)
        requires
            boot.spec_bytes() == digits(32), malformed.spec_bytes() == letters(32), payload.spec_bytes() == digits(64), damaged.spec_bytes() == letters(64),
            stopped@ != boot@, stopped@ != malformed@,
    {
        proof {
            assert(malformed.spec_bytes()[0] == 71u8);
            assert(damaged.spec_bytes()[0] == 71u8);
        }
        let named = receiver_is_named(boot, Some(stopped), payload);
        let first = receiver_is_named(boot, None, payload);
        let reused = receiver_is_named(boot, Some(boot), payload);
        let shapeless = receiver_is_named(malformed, Some(stopped), payload);
        let undigested = receiver_is_named(boot, Some(stopped), damaged);
        assert(named && first && !reused && !shapeless && !undigested); // checks revive_receiver_rule with retained_revive_dispatch_client::a_receiver_is_a_new_exact_boot in retained_revive_dispatch::a_batch_goes_only_to_a_new_boot_of_the_retained_runtime
    }

    pub fn a_batch_goes_only_to_a_new_boot_of_the_retained_runtime(boot: &str, stopped: &str, malformed: &str, payload: &str, damaged: &str)
        requires
            boot.spec_bytes() == digits(32), malformed.spec_bytes() == letters(32), payload.spec_bytes() == digits(64), damaged.spec_bytes() == letters(64),
            stopped@ != boot@, stopped@ != malformed@,
    {
        proof {
            reveal_strlit("b1");
            reveal_strlit("b2");
            assert("b1"@[1] != "b2"@[1]);
            assert(malformed.spec_bytes()[0] == 71u8);
            assert(damaged.spec_bytes()[0] == 71u8);
        }
        let facts = ReviveDispatchFacts {
            kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::Executing,
            status: SandboxStatus::Reviving, operation_sandbox: "b1", sandbox: "b1", owner_epoch: 3, generation: 7,
            newest_generation: 7, runtime: "b1", retained_runtime: Some("b1"), boot, stopped_boot: Some(stopped), payload, home: "b1",
            retained_home: Some("b1"),
        };
        let sent = revive_dispatch_authorized(&facts);
        let foreign = revive_dispatch_authorized(&ReviveDispatchFacts { operation_sandbox: "b2", ..facts });
        let same_boot = revive_dispatch_authorized(&ReviveDispatchFacts { stopped_boot: Some(boot), ..facts });
        let shapeless = revive_dispatch_authorized(&ReviveDispatchFacts { boot: malformed, ..facts });
        let undigested = revive_dispatch_authorized(&ReviveDispatchFacts { payload: damaged, ..facts });
        let old_runtime = revive_dispatch_authorized(&ReviveDispatchFacts { runtime: "b2", ..facts });
        let other_home = revive_dispatch_authorized(&ReviveDispatchFacts { home: "b2", ..facts });
        let no_home = revive_dispatch_authorized(&ReviveDispatchFacts { retained_home: None, ..facts });
        let old = revive_dispatch_authorized(&ReviveDispatchFacts { newest_generation: 8, ..facts });
        let unclaimed = revive_dispatch_authorized(&ReviveDispatchFacts { owner_epoch: 0, ..facts });
        let fenced = revive_dispatch_authorized(&ReviveDispatchFacts { phase: OpExecPhase::FencingRollback, ..facts });
        let ghost refused = !same_boot && !shapeless && !undigested && !old_runtime && !other_home && !no_home && !old && !unclaimed && !fenced;
        assert(sent && !foreign && refused); // checks revive_dispatch_authorized_rule with retained_revive_dispatch_client::a_batch_goes_only_to_a_new_boot_of_the_retained_runtime in retained_revive_dispatch::a_batch_goes_only_to_a_new_boot_of_the_retained_runtime
    }

    pub fn a_dispatch_names_one_sandbox_and_generation() {
        proof {
            reveal_strlit("b1");
            reveal_strlit("b2");
            assert("b1"@[1] != "b2"@[1]);
        }
        let parent = OperationResource::Sandbox;
        let agent = OperationResource::Agent("agent-a".to_owned());
        let same = revive_dispatch_request(&parent, "b1", "b1", "b1", 7, 7);
        let child = revive_dispatch_request(&agent, "b1", "b1", "b1", 7, 7);
        let other = revive_dispatch_request(&parent, "b2", "b1", "b1", 7, 7);
        let foreign = revive_dispatch_request(&parent, "b1", "b1", "b2", 7, 7);
        let older = revive_dispatch_request(&parent, "b1", "b1", "b1", 7, 6);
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

    pub fn a_dispatch_needs_the_image_of_its_runtime(boot: &str, stopped: &str, payload: &str)
        requires boot.spec_bytes() == digits(32), payload.spec_bytes() == digits(64), stopped@ != boot@,
    {
        proof {
            reveal_strlit("b1");
            reveal_strlit("b2");
            assert("b1"@[1] != "b2"@[1]);
        }
        let facts = ReviveDispatchFacts {
            kind: MajorOpKind::ReviveSandbox, phase: OpExecPhase::Executing,
            status: SandboxStatus::Reviving, operation_sandbox: "b1", sandbox: "b1", owner_epoch: 3, generation: 7,
            newest_generation: 7, runtime: "b1", retained_runtime: Some("b1"), boot, stopped_boot: Some(stopped), payload, home: "b1",
            retained_home: Some("b1"),
        };
        let kept = dispatch_is_retained(&facts, Some("b1"), "b1");
        let other = dispatch_is_retained(&facts, Some("b2"), "b1");
        let unnamed = dispatch_is_retained(&facts, None, "b1");
        let fenced = dispatch_is_retained(&ReviveDispatchFacts { phase: OpExecPhase::FencingRollback, ..facts }, Some("b1"), "b1");
        assert(kept && !other && !unnamed && !fenced); // checks retained_dispatch_rule with retained_revive_dispatch_client::a_dispatch_needs_the_image_of_its_runtime in retained_revive_dispatch::a_dispatch_needs_the_image_of_its_runtime
    }

}
