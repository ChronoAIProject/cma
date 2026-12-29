verus! {
    pub open spec fn retry_base_rule(attempt: usize, result: Option<u64>) -> bool {
        let doubles = if attempt >= 4 { 3nat } else { (attempt - 1) as nat };
        let delay = 10 * pow(2, doubles);
        if attempt == 0 { result == None }
        else { result == Some(delay as u64) && 10 <= delay <= 80 }
    }

    pub open spec fn retry_plan_rule(attempt: usize, plan: Option<usize>) -> bool {
        &&& (plan == None <==> attempt == 0)
        &&& (plan == Some(attempt) <==> attempt > 0)
    }

    pub open spec fn bit_at(word: u64, bit: u64) -> u64 {
        (word >> bit) & 1
    }

    pub open spec fn source_bit(attempt: usize, bit: u64) -> u64 {
        ((64 + bit - attempt as int % 64) % 64) as u64
    }

    pub open spec fn rotated_nibble_rule(seed: u64, attempt: usize, result: u64) -> bool {
        &&& result < 16
        &&& forall |bit: u64| bit < 4 ==> #[trigger] bit_at(result, bit)
            == bit_at(seed, source_bit(attempt, bit))
    }

    pub(crate) open spec fn retry_delay_rule(attempt: usize, jitter: Jitter, millis: u64) -> bool {
        let base = choose |base: Option<u64>| retry_base_rule(attempt, base);
        match base {
            None => millis == 0,
            Some(base) => match jitter {
                Jitter::RandomSeed(seed) => base <= millis < base + 16
                    && rotated_nibble_rule(seed, attempt, (millis - base) as u64),
                Jitter::Counter(counter) => base <= millis < base + 8
                    && millis as int == base + counter as int % 8,
            },
        }
    }

    pub(crate) proof fn retry_base_is_unique(attempt: usize, left: Option<u64>, right: Option<u64>)
        requires retry_base_rule(attempt, left), retry_base_rule(attempt, right)
        ensures left == right
    {
    }
}
