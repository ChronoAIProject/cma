use cma_core_store::operation_rules::retry_observations::control_retry_observed_hash;

#[test]
fn binds_both_decoded_digests_and_the_sequence() {
    let digest = [3u8];
    let raw = [7u8];
    let other = [8u8];
    assert!(control_retry_observed_hash::<()>(
        Ok(&digest),
        &digest,
        Ok(&raw),
        &raw,
        9,
        9
    ));
    assert!(!control_retry_observed_hash::<()>(
        Ok(&digest),
        &digest,
        Ok(&other),
        &raw,
        9,
        9
    ));
    assert!(!control_retry_observed_hash::<()>(
        Ok(&other),
        &digest,
        Ok(&raw),
        &raw,
        9,
        9
    ));
    assert!(!control_retry_observed_hash(
        Err(()),
        &digest,
        Ok(&raw),
        &raw,
        9,
        9
    ));
    assert!(!control_retry_observed_hash(
        Ok(&digest),
        &digest,
        Err(()),
        &raw,
        9,
        9
    ));
    assert!(!control_retry_observed_hash::<()>(
        Ok(&digest),
        &digest,
        Ok(&raw),
        &raw,
        8,
        9
    ));
}
