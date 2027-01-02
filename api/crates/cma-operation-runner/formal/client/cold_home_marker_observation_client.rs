use cma_operation_runner::fenced_timeout::cold_home_marker_observation::*;
use vstd::prelude::*;

verus! {

pub fn check_cold_home_marker_fields() {
    let exact = cold_home_marker_fields::<u8>(Ok("op"), Ok(17), Ok("allocation"), Ok(3), Ok("digest"));
    let missing = cold_home_marker_fields::<u8>(Ok("op"), Ok(17), Err(1), Ok(3), Ok("digest"));
    assert((exact matches Some(identity) && identity.runtime_generation == 3) && missing is None); // checks cold_home_marker_fields_result with cold_home_marker_observation_client::check_cold_home_marker_fields in fenced_timeout::cold_home_marker_observation::cold_marker_decoding_preserves_fields_and_refuses_malformed
}

pub fn check_cold_home_marker_observation() {
    let expected = cold_home_marker_fields::<u8>(Ok("op"), Ok(17), Ok("allocation"), Ok(3), Ok("digest"));
    let retained = cold_home_marker_fields::<u8>(Ok("op"), Ok(17), Ok("allocation"), Ok(3), Ok("digest"));
    let wrong = cold_home_marker_observation(expected, retained, 6, Some(Err(())));
    assert(wrong is Other); // checks cold_home_marker_observation_result with cold_home_marker_observation_client::check_cold_home_marker_observation in fenced_timeout::cold_home_marker_observation::cold_marker_decoding_preserves_fields_and_refuses_malformed
    let expected = cold_home_marker_fields::<u8>(Ok("op"), Ok(17), Ok("allocation"), Ok(3), Ok("digest"));
    let retained = cold_home_marker_fields::<u8>(Ok("op"), Ok(17), Ok("allocation"), Ok(3), Ok("digest"));
    let live = cold_home_marker_observation(expected, retained, 6, Some(Ok(true)));
    assert(live is SingleSend);
}

}
