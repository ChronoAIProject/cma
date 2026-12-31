verus! {
    pub open spec fn admission_start_rule(start: AdmissionStart) -> bool {
        &&& start.attempt == 0
        &&& start.budget_millis == 5_000
    }

    pub open spec fn admission_step_rule(
        attempt: u32, seed: u64, remaining_nanos: u128, step: AdmissionStep,
    ) -> bool {
        match step {
            AdmissionStep::First { attempt: next } => attempt == 0 && next == 1,
            AdmissionStep::Stop => attempt != 0 && remaining_nanos == 0,
            AdmissionStep::Wait { nanos } => {
                &&& attempt != 0 && remaining_nanos != 0
                &&& exists |millis: u64| #[trigger] crate::rules::admission_delay_rule(attempt, seed, millis)
                    && nanos as int == if (remaining_nanos as int) < millis * 1_000_000 {
                        remaining_nanos as int
                    } else {
                        millis * 1_000_000
                    }
            },
        }
    }

    pub open spec fn admission_wake_rule(attempt: u32, remaining_nanos: u128, wake: AdmissionWake) -> bool {
        &&& wake.attempt as int == if attempt == u32::MAX { attempt as int } else { attempt as int + 1 }
        &&& wake.open == (remaining_nanos != 0)
    }
}
