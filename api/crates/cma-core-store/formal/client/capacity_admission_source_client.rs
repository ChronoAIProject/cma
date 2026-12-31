use cma_core_store::{
    agent_capacity_recovery::admission_source::{recovery_admission_source_ready, recovery_settlement_source_ready},
    agent_log_segments::writer_plan::rollover::SourceFormat,
};
use vstd::prelude::*;

verus! {

fn legacy_requires_bootstrap() {
    let missing = recovery_admission_source_ready(SourceFormat::Legacy, false);
    let staged = recovery_admission_source_ready(SourceFormat::Legacy, true);
    let segmented = recovery_admission_source_ready(SourceFormat::Segmented, false);
    let segmented_with_stage = recovery_admission_source_ready(SourceFormat::Segmented, true);
    assert(!missing && staged && segmented && segmented_with_stage); // checks recovery_admission_source_rule with capacity_admission_source_client::legacy_requires_bootstrap in recovery_admission_source::bootstrap_is_required_only_for_legacy
}

fn settlement_requires_segmented_source() {
    let legacy = recovery_settlement_source_ready(SourceFormat::Legacy);
    let segmented = recovery_settlement_source_ready(SourceFormat::Segmented);
    assert(!legacy && segmented); // checks recovery_settlement_source_rule with capacity_admission_source_client::settlement_requires_segmented_source in recovery_admission_source::settlement_refuses_legacy_capture
}

}
