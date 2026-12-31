use cma_agent_manager::{cohort_render_sample, cohort_update, CohortSample};
use vstd::prelude::*;

verus! {

pub fn check_render(sample: Option<&CohortSample<u64>>, zero: u64) {
    let fields = cohort_render_sample(sample, zero);
    let absent = cohort_render_sample::<u64>(None, zero);
    let good = cohort_update(None, 17u64, Ok("stable".to_owned()));
    let failed = cohort_update(good.last_good, 19u64, Err("timeout"));
    let retained = cohort_render_sample(Some(&failed), zero);
    let ghost expected = match (sample, &fields) {
        (None, None) => true,
        (Some(input), Some(row)) => row.attempted == input.attempted && row.success == input.success
            && row.error == input.error && match &input.last_good {
                Some((at, text)) => row.success_at == *at && row.payload is Some && row.payload->0@ == text@,
                None => row.success_at == zero && row.payload is None,
            },
        _ => false,
    };
    assert(expected); // checks cohort_render_rule as cohort_render_rule with cohort_update_client::check_render in observation_boundary::cohort_labels_use_only_the_exact_fixed_reason
    assert(absent.is_none());
    assert(retained is Some && retained->0.success_at == 17 && retained->0.attempted == 19);
    assert(retained->0.payload is Some && retained->0.payload->0@ == "stable"@);
}

pub fn check_cache_update(previous: Option<(u64, String)>, now: u64, result: Result<String, &'static str>) {
    let ghost prior = previous;
    let ghost supplied = result;
    let update = cohort_update(previous, now, result);
    let ghost last_good = update.last_good;
    let ghost claim = update.attempted == now && match supplied {
        Ok(text) => update.success && update.error@ == "none"@ && match last_good {
            Some((observed, saved)) => observed == now && saved@ == text@,
            None => false,
        },
        Err(error) => !update.success && update.error@ == error@ && last_good == prior,
    };
    assert(claim); // checks cohort_update_rule as cohort_update_rule with cohort_update_client::check_cache_update in observation_boundary::cohort_labels_use_only_the_exact_fixed_reason
    let accepted = cohort_update(None, 5u64, Ok("stable".to_owned()));
    let failed = cohort_update(accepted.last_good, 6u64, Err("timeout"));
    proof {
        reveal_strlit("stable");
        reveal_strlit("timeout");
    }
    assert(failed.attempted == 6 && !failed.success && failed.error@ == "timeout"@);
    let ghost retained = failed.last_good;
    assert(match retained {
        Some((observed, saved)) => observed == 5 && saved@ == "stable"@,
        None => false,
    });
}
}
