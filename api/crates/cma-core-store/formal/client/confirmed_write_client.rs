use cma_core_store::confirmed_write::rules::*;
use vstd::prelude::*;

verus! {
    pub fn only_a_transient_failure_is_repeated(error: u8, refusal: u16) {
        let lost = unsent_write_step::<u16, u8>(UnsentWrite::Driver { transient: true, error });
        let failed = unsent_write_step::<u16, u8>(UnsentWrite::Driver { transient: false, error });
        let unstarted = unsent_write_step::<u16, u8>(UnsentWrite::NotStarted { transient: true, error });
        let refused = unsent_write_step::<u16, u8>(UnsentWrite::Refused(refusal));
        let ghost again = lost.end == UnsentEnd::<u16, u8>::Again(error) && unstarted.end == lost.end;
        let ghost kept = failed.end == UnsentEnd::<u16, u8>::Unavailable(error) && refused.end == UnsentEnd::<u16, u8>::Refused(refusal);
        let ghost aborted = lost.abort && failed.abort && refused.abort && !unstarted.abort;
        assert(again && kept && aborted); // checks unsent_write_step_rule with confirmed_write_client::only_a_transient_failure_is_repeated in confirmed_write::only_a_transient_failure_is_repeated
    }
}
