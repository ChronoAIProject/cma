use cma_sandbox_domain::ownership::OwnershipError as AcquisitionError;
use cma_sandbox_ops::agent_worker::acquisition_rules::*;

verus! {
pub fn check_acquisition_backoff_update_rule(result: &Result<Option<u32>, AcquisitionError>, before: Option<u64>) {
    let update = acquisition_backoff_update(result, before);
    let original = acquisition_backoff_update(&Err::<Option<u32>, _>(AcquisitionError::Stale), Some(42u64));
    let empty = acquisition_backoff_update(&Err::<Option<u32>, _>(AcquisitionError::Stale), None::<u64>);
    let ghost exact = match result {
        Ok(Some(_)) => update is Clear,
        Err(AcquisitionError::Stale) => match before {
            Some(sample) => update matches AcquisitionBackoffUpdate::RecordObserved(saved) && saved == sample,
            None => update is ReadAfterStale,
        },
        _ => update is Keep,
    };
    assert(exact && original == AcquisitionBackoffUpdate::RecordObserved(42u64) && empty is ReadAfterStale); // checks acquisition_backoff_update_rule with check_acquisition_backoff_update_rule in ownership_acquisition::acquisition_update_keeps_the_original_sample_and_result_class
}
}
