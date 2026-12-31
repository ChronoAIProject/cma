use cma_sandbox_domain::recovery_generation::provider_source_generation;

#[test]
fn generation_prefers_observation_then_reservation() {
    assert_eq!(provider_source_generation(Some(0), Some(8), 2), 0);
    assert_eq!(provider_source_generation(Some(4), Some(8), 2), 4);
    assert_eq!(provider_source_generation(None, Some(8), 2), 8);
    assert_eq!(provider_source_generation(None, None, 2), 2);
}
