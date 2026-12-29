use vstd::prelude::*;

verus! {

pub open spec fn midnight_distance_rule(start: u64, seconds: u64) -> bool {
    let boundary = start as int + seconds;
    0 < seconds <= 86_400 && boundary % 86_400 == 0
}

pub open spec fn provider_count_rule(count: usize, result: bool) -> bool {
    result <==> count <= 1_000
}

pub open spec fn interval_elapsed_rule(start: u64, end: u64, result: Option<u64>) -> bool {
    match result {
        Some(seconds) => start <= end && end as int == start as int + seconds,
        None => end < start,
    }
}

pub proof fn reaches_next_midnight(start: int)
    ensures (start + 86_400 - start % 86_400) % 86_400 == 0,
{
    vstd::arithmetic::div_mod::lemma_fundamental_div_mod(start, 86_400);
    assert(start + 86_400 - start % 86_400 == (start / 86_400 + 1) * 86_400);
    vstd::arithmetic::div_mod::lemma_mod_multiples_basic(start / 86_400 + 1, 86_400);
}

}
