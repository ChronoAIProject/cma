use cma_usage::sandbox_usage::{
    rebaseline, Observation, SandboxUsage, UsageEventKind,
};
use vstd::prelude::*;

verus! {

pub fn rebaseline_emission_has_the_baseline_kind_and_incomplete_lifecycle(
    previous: &SandboxUsage, sandbox: &Observation<'_>, seq: u64, observed_at: &str,
) {
    let outcome = rebaseline(previous, sandbox, seq, observed_at);
    assert(outcome matches Ok(Some((state, event))) ==> // checks usage_rebaseline_contract as sandbox_ledger_rebaseline_contract with usage_rebaseline_contract_client::rebaseline_emission_has_the_baseline_kind_and_incomplete_lifecycle in lifecycle_sequence_preserves_revision_quantity_and_event_projection
        !state.complete_lifecycle && event.kind == UsageEventKind::Baseline);
}

}
