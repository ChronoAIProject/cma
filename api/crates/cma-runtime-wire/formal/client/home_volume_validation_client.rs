use cma_runtime_wire::home_volume::{volume_identifier_rule, HomeVolumeMode};
use cma_runtime_wire::home_volume_validation::*;
use vstd::prelude::*;

verus! {

pub fn check_home_volume_policy_valid(storage: &str)
    requires volume_identifier_rule(storage)
{
    proof { reveal_strlit(""); }
    let valid = home_volume_policy_valid(1_024, storage, HomeVolumeMode::NativeVctEmptyV1, "", "");
    let invalid = home_volume_policy_valid(1_025, storage, HomeVolumeMode::NativeVctEmptyV1, "", "");
    assert(valid && !invalid); // checks home_volume_policy_valid_result with home_volume_validation_client::check_home_volume_policy_valid in home_volume_validation::home_volume_validation_preserves_raw_order_and_policy
}

pub fn check_home_volume_request() {
    let failed = home_volume_request(HomeRequestObservation::Policy(Err(17u64), None));
    let ready = home_volume_request::<u8>(HomeRequestObservation::Policy(Ok(()), None));
    assert(failed == HomeRequestAction::Refuse(17u64) && ready is ValidateIdentity); // checks home_volume_request_result with home_volume_validation_client::check_home_volume_request in home_volume_validation::home_volume_validation_preserves_raw_order_and_policy
}

}
