verus! {

pub open spec fn redirect_rule(result: bool) -> bool {
    !result
}

pub open spec fn retry_seconds_rule(seconds: u64, nanos: u32, result: u64) -> bool {
    let rounded = seconds as int + if nanos > 0 { 1int } else { 0int };
    result as int == if rounded < 1 { 1int }
        else if rounded > u64::MAX as int { u64::MAX as int }
        else { rounded }
}

pub open spec fn declared_length_rule(length: Option<u64>, max: u64, result: bool) -> bool {
    result == !(length is Some && length->Some_0 > max)
}

pub open spec fn chunk_rule(used: usize, chunk: usize, max: usize, result: bool) -> bool {
    result == (used as int + chunk as int <= max as int)
}

pub open spec fn retry_budget_rule(attempt: u8, attempts: u8, delay: u128, floor: u128, remaining: u128, result: bool) -> bool {
    result == (attempt < attempts && remaining as int > delay as int + floor as int)
}

pub open spec fn pending_slots_rule(rate: u32, concurrency: u32, limit: u32, result: u32) -> bool {
    let burst = if rate <= limit { rate } else { limit };
    result == if burst <= concurrency { 0 } else { (burst - concurrency) as u32 }
}

pub open spec fn stage_rule(class: usize, classes: usize, demand: u32, result: bool) -> bool {
    result == (class < classes && demand == 1)
}

pub open spec fn registration_rule(caller_busy: bool, target_busy: bool, known: bool, callers: usize, max: usize, result: Registration) -> bool {
    &&& (result is Duplicate) <==> (caller_busy || target_busy)
    &&& (result is Accept) <==> (!caller_busy && !target_busy && (known || callers < max))
}

pub open spec fn lease_batch_rule(limit: u32, history: u32, in_flight: u32, result: u32) -> bool {
    let twentieth = limit as int / 20;
    let sixtieth = limit as int / 60;
    let ceiling = if twentieth >= 1 { twentieth } else { 1 };
    let floor = if limit < 60 { 1int }
        else if limit < 1_000 {
            if sixtieth < 2 { 2int } else if sixtieth > 3 { 3int } else { sixtieth }
        } else {
            if sixtieth < 3 { 3int } else if sixtieth > 16 { 16int } else { sixtieth }
        };
    let lower = if floor < ceiling { floor } else { ceiling };
    let demand = if history >= in_flight { history as int } else { in_flight as int };
    &&& lower <= result as int <= ceiling
    &&& ((result as int) < demand ==> result as int == ceiling)
    &&& ((result as int) > demand ==> result as int == lower)
}

pub open spec fn v4_rule(a: u8, b: u8, c: u8, result: bool) -> bool {
    let private = a == 10 || (a == 172 && 16 <= b <= 31) || (a == 192 && b == 168);
    let local = a == 127 || (a == 169 && b == 254);
    let assigned_for_other_uses =
        a == 0 || a >= 224 || (a == 100 && 64 <= b <= 127) || (a == 192 && b == 0)
        || (a == 198 && 18 <= b <= 19)
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113);
    result == !(private || local || assigned_for_other_uses)
}

pub open spec fn native_v6_rule(first: u16, second: u16, result: bool) -> bool {
    let global_unicast = 0x2000 <= first < 0x4000;
    let reserved = first == 0x2002 || first == 0x3fff
        || (first == 0x2001 && (second < 0x200 || second == 0xdb8));
    result == (global_unicast && !reserved)
}

pub open spec fn mapped_rule(address: u128, result: bool) -> bool {
    result == (0xffff00000000 <= address <= 0xffffffffffff)
}

pub open spec fn network_prefix_rule(address: u128, result: u128) -> bool {
    let addresses_per_network = 18_446_744_073_709_551_616int;
    result as int == (address as int / addresses_per_network) * addresses_per_network
}

pub open spec fn forwarded_index_rule(length: usize, skipped: usize, result: Option<usize>) -> bool {
    match result {
        Some(index) => index as int + skipped as int + 1 == length,
        None => length <= skipped,
    }
}

pub open spec fn pseudo_v4_rule(first: u8, result: bool) -> bool {
    result == ((first as int) / 16 == 15)
}


pub open spec fn effective_limit_rule(limit: Option<u16>, maximum: u32, result: u32) -> bool {
    &&& result <= maximum
    &&& match limit {
        None => result == maximum,
        Some(value) => {
            let requested = if value == 0 { 1 } else { value as u32 };
            (result == requested || result == maximum) && result <= requested
        }
    }
}

pub open spec fn count_inputs(maximum: u32, limit: u32) -> bool {
    1 <= limit <= maximum
}

pub open spec fn permit_count_rule(maximum: u32, limit: u32, result: u32) -> bool {
    result as int + limit as int == maximum as int + 1
}

pub open spec fn jitter_rule(sequence: u64, result: u64) -> bool {
    result < 11 && (sequence as int - result as int) % 11 == 0
}

pub open spec fn https_target_rule(https: bool, host: bool, user: bool, password: bool, fragment: bool, result: bool) -> bool {
    !result <==> (!https || !host || user || password || fragment)
}

pub open spec fn timeout_choice_rule(request: Option<u128>, caller: Option<u128>, result: bool) -> bool {
    !result <==> (request is None || caller is None || request->Some_0 >= caller->Some_0)
}

}
