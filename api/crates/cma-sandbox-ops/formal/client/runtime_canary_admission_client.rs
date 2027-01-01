use cma_sandbox_ops::runtime_canary_admission_rules::{
    runtime_canary_write_refusal, RuntimeCanaryRefusal as Refusal, RuntimeCanaryWriteFailure as Failure,
};
use vstd::prelude::*;

verus! {

pub fn check_runtime_canary_write_refusal_rule() {
    let closed = runtime_canary_write_refusal(Failure::Closed);
    let conflict = runtime_canary_write_refusal(Failure::Refused);
    let forbidden = runtime_canary_write_refusal(Failure::OwnerUnavailable);
    let store = runtime_canary_write_refusal(Failure::Store);
    let driver = runtime_canary_write_refusal(Failure::Driver);
    let unresolved = runtime_canary_write_refusal(Failure::Unresolved);
    assert(closed == Refusal::Closed && conflict == Refusal::Conflict && forbidden == Refusal::Forbidden && store == Refusal::Unavailable && driver == Refusal::Unavailable && unresolved == Refusal::Unavailable); // checks runtime_canary_write_refusal_rule with runtime_canary_admission_client::check_runtime_canary_write_refusal_rule in lifecycle_validation::canary_write_refusals_keep_the_original_public_dispositions
}


pub fn check_runtime_canary_dispatch_rule() {
    use cma_sandbox_ops::runtime_canary_admission_rules::{
        runtime_canary_dispatch, RuntimeCanaryDispatch, RuntimeCanaryRedemption,
    };
    let created = runtime_canary_dispatch(RuntimeCanaryRedemption::Created("new operation"));
    let replay = runtime_canary_dispatch(RuntimeCanaryRedemption::Retained("retained operation"));
    assert(created == RuntimeCanaryDispatch::Schedule("new operation") && replay == RuntimeCanaryDispatch::ResumeThenSchedule("retained operation")); // checks runtime_canary_dispatch_rule with runtime_canary_admission_client::check_runtime_canary_dispatch_rule in lifecycle_validation::canary_replay_resumes_exact_operation_before_scheduling
}


pub fn check_runtime_canary_owner_rule(owner: &str, other: &str)
    requires owner@ != other@,
{
    use cma_sandbox_ops::runtime_canary_admission_rules::runtime_canary_owner;
    let listed = [other, owner];
    let absent = [other];
    proof {
        assert(listed@.len() == 2 && listed@[1] == owner);
        assert(absent@.len() == 1 && absent@[0] == other);
        assert(exists|i: int| 0 <= i < listed@.len() && (#[trigger] listed@[i])@ == owner@) by {
            assert(listed@[1]@ == owner@);
        }
        assert(forall|i: int| 0 <= i < absent@.len() ==> (#[trigger] absent@[i])@ != owner@);
    }
    let admitted = runtime_canary_owner(true, &listed, owner);
    let disabled = runtime_canary_owner(false, &listed, owner);
    let unlisted = runtime_canary_owner(true, &absent, owner);
    assert(admitted && !disabled && !unlisted); // checks runtime_canary_owner_rule with runtime_canary_admission_client::check_runtime_canary_owner_rule in lifecycle_validation::canary_scope_admits_only_the_exact_configured_owner
}

pub fn check_runtime_canary_release_index_rule(key: &str, other: &str)
    requires key@ != other@,
{
    use cma_sandbox_ops::runtime_canary_admission_rules::runtime_canary_release_index;
    let duplicates = [other, key, key];
    let absent = [other];
    proof {
        assert(duplicates@.len() == 3 && duplicates@[0] == other && duplicates@[1] == key && duplicates@[2] == key);
        assert(absent@.len() == 1 && absent@[0] == other);
        assert(forall|i: int| 0 <= i < absent@.len() ==> (#[trigger] absent@[i])@ != key@);
    }
    let found = runtime_canary_release_index(&duplicates, key);
    let missing = runtime_canary_release_index(&absent, key);
    assert(found == Some(1) && missing.is_none()); // checks runtime_canary_release_index_rule with runtime_canary_admission_client::check_runtime_canary_release_index_rule in lifecycle_validation::canary_catalog_selects_the_first_exact_release_key
}

pub fn check_runtime_canary_release_rule(owner: &str, outsider: &str, key: &str, previous: &str)
    requires owner@ != outsider@, key@ != previous@,
{
    use cma_sandbox_ops::runtime_canary_admission_rules::runtime_canary_release;
    let owners = [owner];
    let keys = [previous, key];
    proof {
        assert(owners@.len() == 1 && owners@[0] == owner);
        assert(keys@.len() == 2 && keys@[0] == previous && keys@[1] == key);
        assert(exists|i: int| 0 <= i < owners@.len() && (#[trigger] owners@[i])@ == owner@) by {
            assert(owners@[0]@ == owner@);
        }
        assert(forall|i: int| 0 <= i < owners@.len() ==> (#[trigger] owners@[i])@ != outsider@);
    }
    let ready = runtime_canary_release(true, &owners, owner, &keys, key);
    let unlisted = runtime_canary_release(true, &owners, outsider, &keys, key);
    let disabled = runtime_canary_release(false, &owners, owner, &keys, key);
    assert(ready == Some(1) && unlisted.is_none() && disabled.is_none()); // checks runtime_canary_release_rule with runtime_canary_admission_client::check_runtime_canary_release_rule in lifecycle_validation::canary_catalog_refuses_release_without_original_scope
}


pub fn check_runtime_canary_fresh_rule() {
    use cma_sandbox_ops::runtime_canary_admission_rules::{
        runtime_canary_fresh, RuntimeCanaryDesktop as Desktop, RuntimeCanaryFresh as Fresh,
        RuntimeCanaryLane as Lane,
    };
    let agent = runtime_canary_fresh(Lane::Agent, Desktop::Unobserved);
    let probe = runtime_canary_fresh(Lane::DebianDesktop, Desktop::Unobserved);
    let ready = runtime_canary_fresh(Lane::DebianDesktop, Desktop::Available);
    let unavailable = runtime_canary_fresh(Lane::DebianDesktop, Desktop::TemporarilyUnavailable);
    let unsupported = runtime_canary_fresh(Lane::DebianDesktop, Desktop::Unsupported);
    let missing = runtime_canary_fresh(Lane::DebianDesktop, Desktop::NoProvider);
    assert(agent == Fresh::Admitted && probe == Fresh::ProbeDesktop && ready == Fresh::Admitted && unavailable == Fresh::Refused && unsupported == Fresh::Refused && missing == Fresh::Refused); // checks runtime_canary_fresh_rule with runtime_canary_admission_client::check_runtime_canary_fresh_rule in lifecycle_validation::canary_redemption_probes_only_the_original_desktop_release
}


pub fn check_runtime_canary_redemption_open_rule() {
    use cma_sandbox_ops::runtime_canary_admission_rules::runtime_canary_redemption_open;
    let admitted = runtime_canary_redemption_open(false);
    let refused = runtime_canary_redemption_open(true);
    assert(admitted && !refused); // checks runtime_canary_redemption_open_rule with runtime_canary_admission_client::check_runtime_canary_redemption_open_rule in lifecycle_validation::canary_redemption_reads_then_validates_then_writes
}

}
