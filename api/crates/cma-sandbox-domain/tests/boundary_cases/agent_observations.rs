use cma_sandbox_domain::agent_observations::agent_observations_empty;

#[test]
fn every_persisted_observation_slot_prevents_default() {
    let absent = None::<&u8>;
    let present = Some(&0u8);
    assert!(agent_observations_empty(
        absent, absent, absent, false, absent, absent
    ));
    assert!(!agent_observations_empty(
        present, absent, absent, false, absent, absent
    ));
    assert!(!agent_observations_empty(
        absent, present, absent, false, absent, absent
    ));
    assert!(!agent_observations_empty(
        absent, absent, present, false, absent, absent
    ));
    assert!(!agent_observations_empty(
        absent, absent, absent, true, absent, absent
    ));
    assert!(!agent_observations_empty(
        absent, absent, absent, false, present, absent
    ));
    assert!(!agent_observations_empty(
        absent, absent, absent, false, absent, present
    ));
}
