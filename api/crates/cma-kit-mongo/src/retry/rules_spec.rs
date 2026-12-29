use vstd::{arithmetic::power::pow, prelude::proof};

verus! {
    pub open spec fn retry_base_value(attempt: usize) -> Option<u64> {
        let doubles = if attempt >= 4 { 3nat } else { (attempt - 1) as nat };
        if attempt == 0 { None }
        else { Some((10 * pow(2, doubles)) as u64) }
    }

    pub open spec fn retry_base_rule(attempt: usize, result: Option<u64>) -> bool {
        &&& result == retry_base_value(attempt)
        &&& match result {
            Some(base) => 10 <= base <= 80,
            None => true,
        }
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
        match retry_base_value(attempt) {
            None => millis == 0,
            Some(base) => match jitter {
                Jitter::RandomSeed(seed) => base <= millis < base + 16
                    && rotated_nibble_rule(seed, attempt, (millis - base) as u64),
                Jitter::Counter(counter) => base <= millis < base + 8
                    && millis as int == base + counter as int % 8,
            },
        }
    }

}
