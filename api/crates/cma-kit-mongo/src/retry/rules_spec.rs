verus! {
    pub open spec fn retry_base_rule(attempt: usize, result: Option<u64>) -> bool {
        &&& (result == None <==> attempt == 0)
        &&& (result == Some(10u64) <==> attempt == 1)
        &&& (result == Some(20u64) <==> attempt == 2)
        &&& (result == Some(40u64) <==> attempt == 3)
        &&& (result == Some(80u64) <==> attempt >= 4)
        &&& match result {
            None => true,
            Some(base) => base <= 80,
        }
    }

    pub(crate) open spec fn retry_delay_rule(attempt: usize, jitter: Jitter, millis: u64) -> bool {
        let base = choose |base: Option<u64>| retry_base_rule(attempt, base);
        match base {
            None => millis == 0,
            Some(base) => {
                let (raw, period) = match jitter {
                    Jitter::RotatedRandom(raw) => (raw, 16int),
                    Jitter::Counter(raw) => (raw, 8int),
                };
                &&& millis as int == base + raw as int % period
                &&& base <= millis < base + period
            }
        }
    }

    pub(crate) proof fn retry_base_is_unique(attempt: usize, left: Option<u64>, right: Option<u64>)
        requires retry_base_rule(attempt, left), retry_base_rule(attempt, right)
        ensures left == right
    {
    }
}
