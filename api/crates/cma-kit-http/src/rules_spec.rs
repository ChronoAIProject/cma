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

pub open spec fn stage_target_key_rule(identity: StageIdentity, key: ([u8; 32], usize)) -> bool {
    key.0 == identity.target && key.1 == identity.class
}

pub open spec fn registration_rule<const N: usize>(identity: StageIdentity, caller_classes: Option<&[bool; N]>, target_busy: bool, callers: usize, max: usize, result: Registration) -> bool {
    let occupied = caller_classes is Some && caller_classes->Some_0@[identity.class as int];
    match result {
        Registration::Duplicate => target_busy || occupied,
        Registration::Capacity => !target_busy && !occupied && caller_classes is None && callers >= max,
        Registration::Accept(registered) => !target_busy && !occupied && (caller_classes is Some || callers < max) && registered == identity,
    }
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

pub open spec fn forwarded_token_rule(before: Seq<&str>, token: &str, after: Seq<&str>, result: bool) -> bool {
    &&& result <==> (token@.len() != 0)
    &&& after =~= if result { before.push(token) } else { before }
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

pub open spec fn accept_ordinal_rule(previous: u64, result: (u64, u64)) -> bool {
    let next = (previous as int + 1) % 18_446_744_073_709_551_616int;
    result.0 as int == next && result.1 as int == next % 11
}

pub open spec fn https_target_rule(https: bool, host: bool, user: bool, password: bool, fragment: bool, result: bool) -> bool {
    !result <==> (!https || !host || user || password || fragment)
}

pub open spec fn timeout_choice_rule(request: Option<u128>, caller: Option<u128>, result: bool) -> bool {
    !result <==> (request is None || caller is None || request->Some_0 >= caller->Some_0)
}


pub open spec fn mapped_address_rule(address: u128, result: Option<u32>) -> bool {
    match result {
        Some(ip) => mapped_rule(address, true) && ip as int == address as int % 4_294_967_296,
        None => mapped_rule(address, false),
    }
}

pub open spec fn canonical_address_rule(address: Address, result: Address) -> bool {
    match (address, result) {
        (Address::V4(input), Address::V4(output)) => input == output,
        (Address::V6(input), Address::V4(output)) => mapped_address_rule(input, Some(output)),
        (Address::V6(input), Address::V6(output)) => input == output && mapped_address_rule(input, None),
        _ => false,
    }
}

pub open spec fn normalize_address_rule(address: Address, result: Address) -> bool {
    match result {
        Address::V4(_) => canonical_address_rule(address, result),
        Address::V6(prefix) => match address {
            Address::V6(bits) => mapped_address_rule(bits, None) && network_prefix_rule(bits, prefix),
            Address::V4(_) => false,
        },
    }
}

pub open spec fn public_v4_address_rule(address: u32, result: bool) -> bool {
    v4_rule(
        (address as int / 16_777_216) as u8,
        ((address as int / 65_536) % 256) as u8,
        ((address as int / 256) % 256) as u8,
        result,
    )
}

pub open spec fn public_address_rule(address: Address, result: bool) -> bool {
    match address {
        Address::V4(address) => public_v4_address_rule(address, result),
        Address::V6(address) =>
            if mapped_rule(address, true) {
                public_v4_address_rule((address as int % 4_294_967_296) as u32, result)
            } else {
                native_v6_rule(
                    (address as int / 0x10000000000000000000000000000int) as u16,
                    ((address as int / 0x1000000000000000000000000int) % 65_536) as u16,
                    result,
                )
            },
    }
}

pub open spec fn keep_target_rule(https: bool, host: Option<TargetHost>, user: bool, password: bool, fragment: bool, result: bool) -> bool {
    result <==> (https && !user && !password && !fragment && match host {
        Some(TargetHost::Domain) => true,
        Some(TargetHost::Literal(address)) => public_address_rule(address, true),
        None => false,
    })
}


pub open spec fn charge_rule(response: Option<Option<u64>>, result: Result<(), LeaseRefusal>) -> bool {
    &&& (result is Ok) <==> (response == Some(None))
    &&& match result {
        Ok(()) => true,
        Err(LeaseRefusal::Limited(delay)) => response == Some(Some(delay)),
        Err(LeaseRefusal::Unavailable) => response is None,
    }
}

pub open spec fn fallback_rule(tokens: u32, outcome: &Result<(), LeaseRefusal>, result: bool) -> bool {
    result <==> (tokens > 1 && *outcome is Err && outcome->Err_0 is Limited)
}

pub open spec fn spend_rule(remaining: u32, result: Option<u32>) -> bool {
    match result {
        Some(balance) => balance as int + 1 == remaining,
        None => remaining == 0,
    }
}

pub open spec fn positive_charge(tokens: u32) -> bool {
    tokens > 0
}

pub open spec fn refill_rule(tokens: u32, result: u32) -> bool {
    result as int + 1 == tokens
}

pub open spec fn discard_rule(old_balance: u32, result: (u64, u32)) -> bool {
    result.0 == old_balance && result.1 == 0
}

pub open spec fn measured_lease_batch_rule(limit: u32, window: &LeaseWindow, in_flight: u32, result: u32) -> bool {
    lease_batch_rule(limit, window.previous_arrivals, in_flight, result)
}

pub open spec fn lease_charge_plan_rule<T>(
    key: &str, limit: u32, window: &LeaseWindow, in_flight: u32, started: T, plan: &LeaseCharge<'_, T>,
) -> bool {
    &&& plan.key@ == key@
    &&& plan.limit == limit
    &&& measured_lease_batch_rule(limit, window, in_flight, plan.tokens)
    &&& plan.started == started
}

pub open spec fn single_lease_charge_rule<T>(charge: &LeaseCharge<'_, T>, plan: &LeaseCharge<'_, T>) -> bool {
    &&& plan.key@ == charge.key@
    &&& plan.limit == charge.limit
    &&& plan.tokens == 1
    &&& plan.started == charge.started
}

pub open spec fn lease_refill_plan_rule<T>(charge: &LeaseCharge<'_, T>, refill: &(u32, T)) -> bool {
    refill.0 as int + 1 == charge.tokens as int && refill.1 == charge.started
}

pub open spec fn lease_eviction_rule(owners: usize, expired: Option<bool>, result: bool) -> bool {
    !result <==> (owners != 1 || expired is None || expired == Some(false))
}

pub open spec fn lease_entry_rule<T>(existing: Option<&T>, cleanup_due: bool, result: LeaseEntry<'_, T>) -> bool {
    &&& (result is Existing) <==> (existing is Some)
    &&& match result {
        LeaseEntry::Existing(entry) => *entry == *existing->Some_0,
        _ => true,
    }
    &&& (result is Cleanup) <==> (existing is None && cleanup_due)
}

pub open spec fn lease_entry_at_rule<T>(existing: Option<&T>, since_cleanup: Option<u128>, result: LeaseEntry<T>) -> bool {
    lease_entry_rule(existing, since_cleanup is Some, result)
}

pub open spec fn lease_idle_for_lock_rule(owners: usize, permitted: bool) -> bool {
    permitted <==> (owners == 1)
}

pub open spec fn lease_evictable_at_rule(owners: usize, since_expiry: Option<u128>, evict: bool) -> bool {
    evict <==> (owners == 1 && since_expiry is Some)
}

pub open spec fn lease_authorize_route_rule<T>(
    entry: Option<T>, key: &str, limit: u32, result: LeaseAuthorize<T>,
) -> bool {
    &&& (result is Cached) <==> (entry is Some)
    &&& result is Cached ==> result == LeaseAuthorize::Cached(entry->Some_0)
    &&& match result {
        LeaseAuthorize::Direct { key: selected_key, limit: selected_limit, tokens } =>
            selected_key == key && selected_limit == limit && tokens == 1,
        _ => true,
    }
}

pub open spec fn lease_in_flight_rule(owners: usize, result: u32) -> bool {
    let waiting = if owners == 0 { 0int } else { owners as int - 1 };
    result as int == if waiting <= u32::MAX as int { waiting } else { u32::MAX as int }
}

pub open spec fn jittered_age_parts_rule(seconds: u64, nanos: u32, percent: u64, age: (u64, u32)) -> bool {
    let original = seconds as int * 1_000_000_000 + nanos as int;
    let bounded_percent = if percent <= 10 { percent as int } else { 10int };
    let scaled = original * bounded_percent;
    let rounded = scaled / 100 + (if scaled % 100 > 50 || (scaled % 100 == 50 && (scaled / 100) % 2 != 0) { 1int } else { 0int });
    let upper = u64::MAX as int * 1_000_000_000 + 999_999_999;
    let total = if original + rounded <= upper { original + rounded } else { upper };
    &&& age.1 < 1_000_000_000
    &&& age.0 as int * 1_000_000_000 + age.1 as int == total
}

pub open spec fn lease_capacity_rule(entry_count: usize, capacity: usize, result: bool) -> bool {
    !result <==> entry_count >= capacity
}

pub open spec fn retirement_rule(before: bool, after: bool, start: bool) -> bool {
    after && (start <==> !before)
}

pub open spec fn lease_observation_rule(
    age_nanos: u128,
    expires: Option<u128>,
    window: &LeaseWindow,
    result: LeaseObservation,
) -> bool {
    let first = 90 * 1_000_000_000int;
    let second = 2 * first;
    let incremented = if window.arrivals == u32::MAX { window.arrivals } else { (window.arrivals + 1) as u32 };
    &&& result.rotate == (age_nanos as int >= first)
    &&& result.discard == (expires is Some)
    &&& ((age_nanos as int) < first ==> result.window.previous_arrivals == window.previous_arrivals && result.window.arrivals == incremented)
    &&& (first <= (age_nanos as int) < second ==> result.window.previous_arrivals == window.arrivals && result.window.arrivals == 1)
    &&& (second <= age_nanos as int ==> result.window.previous_arrivals == 0 && result.window.arrivals == 1)
}


pub open spec fn corroboration_rule(edge: bool, worker: bool, ipv6_override: bool, result: bool) -> bool {
    !result <==> (!edge || worker || ipv6_override)
}

pub open spec fn single_ip_header_rule(single: bool, length: usize, trimmed: usize, result: bool) -> bool {
    !result <==> (!single || length == 0 || length != trimmed)
}

pub open spec fn proxy_selection_rule(upstream: Address, adjacent: Option<Address>, reported: Option<Address>, result: Address) -> bool {
    result == if adjacent != reported {
        upstream
    } else {
        match adjacent {
            Some(Address::V4(bits)) if bits >= 0xf0000000 => upstream,
            Some(confirmed) => confirmed,
            None => upstream,
        }
    }
}

pub open spec fn keep_caller_rule(classes: Seq<bool>, released: usize, result: bool) -> bool {
    result <==> exists |index: int| 0 <= index < classes.len() && index != released && #[trigger] classes[index]
}

pub open spec fn release_stage_rule(before: Seq<bool>, identity: StageIdentity, after: Seq<bool>, result: StageRelease) -> bool {
    &&& after =~= before.update(identity.class as int, false)
    &&& keep_caller_rule(before, identity.class, result.remove_caller is None)
    &&& (result.remove_caller is Some ==> result.remove_caller->Some_0 == identity.caller)
    &&& stage_target_key_rule(identity, result.remove_target)
}

pub open spec fn permit_is_current_rule(sampled: u32, current: u32, result: bool) -> bool {
    !result <==> (sampled < current || sampled > current)
}

pub open spec fn retention_rule(enabled: bool, empty: bool, result: RetentionMode) -> bool {
    &&& (result is Stream) <==> !enabled
    &&& (result is Release) <==> (enabled && empty)
}

pub open spec fn accept_retry_rule(error: AcceptFailure, result: bool) -> bool {
    !result <==> (error is Other)
}


pub open spec fn body_append_rule(before: Seq<u8>, chunk: Seq<u8>, max: usize, after: Seq<u8>, result: bool) -> bool {
    &&& result <==> (before.len() + chunk.len() <= max)
    &&& after == if result { before + chunk } else { before }
}

pub open spec fn body_start_rule(length: Option<u64>, max: usize, reserve: bool, result: Option<usize>) -> bool {
    match result {
        None => length is Some && length->Some_0 as int > max as int,
        Some(bytes) => declared_length_rule(length, max as u64, true)
            && bytes as int == if reserve && length is Some { length->Some_0 as int } else { 0 },
    }
}

pub open spec fn adjacent_client_rule(upstream: usize, result: Option<usize>) -> bool {
    match result {
        None => upstream == 0,
        Some(index) => index as int + 1 == upstream as int,
    }
}

pub open spec fn client_selection_rule(peer: Address, peer_trusted: bool, forwarded: Option<Address>, result: Address) -> bool {
    result == if peer_trusted && forwarded is Some { forwarded->Some_0 } else { peer }
}

pub open spec fn lease_event_rule(outcome: &Result<bool, LeaseRefusal>, result: LeaseEvent) -> bool {
    &&& (result is Charged) <==> *outcome == Ok(true)
    &&& (result is Leased) <==> *outcome == Ok(false)
    &&& (result is Unavailable) <==> *outcome == Err(LeaseRefusal::Unavailable)
    &&& !(result is Discarded)
}

pub open spec fn queue_poll_order_rule(order: Seq<QueuePoll>) -> bool {
    order =~= seq![QueuePoll::Withdrawal, QueuePoll::Deadline, QueuePoll::Permit]
}

pub open spec fn queue_result_rule<T>(attempt: Result<T, QueueRefusal>, result: Result<T, Refusal>) -> bool {
    &&& (result is Ok) <==> (attempt is Ok)
    &&& (result is Ok ==> result->Ok_0 == attempt->Ok_0)
    &&& (result == Err(Refusal::Draining)) <==> (attempt == Err(QueueRefusal::Withdrawn))
    &&& (result == Err(Refusal::Limited(1))) <==> (
        attempt == Err(QueueRefusal::Capacity) || attempt == Err(QueueRefusal::TimedOut)
    )
}

pub open spec fn anonymous_charge_rule<T>(permit: T, wait: Option<u64>, result: Result<T, Refusal>) -> bool {
    &&& (result == Ok(permit)) <==> (wait is None)
    &&& (wait is Some ==> result == Err(Refusal::Limited(wait->Some_0)))
}

pub open spec fn semaphore_capacity_rule(capacity: usize, result: Option<u32>) -> bool {
    &&& (result is None) <==> (capacity as int >= 4_294_967_296int)
    &&& (result is Some ==> result->Some_0 as int == capacity as int)
}

pub open spec fn header_rewrite_rule<T>(value: Option<T>, result: HeaderRewrite<T>) -> bool {
    &&& (result is Remove) <==> (value is None)
    &&& (value is Some) ==> result == HeaderRewrite::Replace(value->Some_0)
}

pub open spec fn response_limit_rule(exact: Option<usize>, upper: Option<u64>, cap: usize, result: Option<usize>) -> bool {
    &&& (result is None) <==> (exact is Some && exact->Some_0 > cap)
    &&& (result is Some) ==> {
        let bytes = result->Some_0;
        &&& bytes <= cap
        &&& (exact is Some) ==> bytes == exact->Some_0
        &&& (exact is None && upper is Some) ==> {
            &&& bytes as int <= upper->Some_0 as int
            &&& bytes == cap || bytes as int == upper->Some_0 as int
        }
        &&& (exact is None && upper is None) ==> bytes == cap
    }
}

pub open spec fn response_permits_rule(size: usize, unit: usize, held: usize, result: Option<usize>) -> bool {
    &&& (result is None) <==> (unit == 0)
    &&& (result is Some) ==> {
        let additional = result->Some_0 as int;
        let total = held as int + additional;
        &&& size == 0 ==> additional == 0
        &&& size > 0 ==> size as int <= total * unit as int
        &&& additional > 0 ==> (total - 1) * (unit as int) < size as int
    }
}

pub open spec fn read_wait_advances_rule(previous: usize, current: Option<usize>, result: bool) -> bool {
    !result <==> (current == None || current == Some(previous))
}

pub open spec fn keyed_budget_slot_rule<T>(budgets: Seq<T>, slot: usize, result: Option<&T>) -> bool {
    &&& (result is Some) <==> slot < budgets.len()
    &&& (result is Some) ==> *result->Some_0 == budgets[slot as int]
}

pub open spec fn keyed_cleanup_rule<T>(budgets: Seq<T>, ordinal: u64, every: u64, result: Option<&[T]>) -> bool {
    let due = every > 0 && (ordinal as int) % (every as int) == 0;
    &&& (result is Some) <==> due
    &&& (result is Some) ==> result->Some_0@ == budgets
}

pub open spec fn local_charge_rule(local: Result<(), u64>, result: LocalCharge) -> bool {
    match result {
        LocalCharge::Continue => local is Ok,
        LocalCharge::Refuse(wait) => local == Err(wait),
    }
}

pub open spec fn window_reservation_rule(active: u64, requested: u64, current: u32, limit: u32, result: WindowReservationPlan) -> bool {
    let used = if active == requested { current as int } else { 0 };
    &&& (result.reset is None) <==> (active == requested)
    &&& (result.reset is Some) ==> result.reset->Some_0 == requested
    &&& (result.count is None) <==> (used >= limit as int)
    &&& (result.count is Some) ==> result.count->Some_0 as int == used + 1
}

pub open spec fn window_release_rule(reserved: u64, active: u64, count: Option<u32>, result: WindowRelease) -> bool {
    &&& (result is Keep) <==> (reserved != active || count is None)
    &&& (result is Remove) <==> (reserved == active && (count == Some(0) || count == Some(1)))
    &&& match result {
        WindowRelease::Replace(remaining) => count is Some && remaining as int + 1 == count->Some_0 as int,
        _ => true,
    }
}

pub open spec fn window_drop_target_rule<K>(
    held: bool,
    key: &K,
    reserved: u64,
    result: Option<(&K, u64)>,
) -> bool {
    &&& (result is Some) <==> held
    &&& (result is Some) ==> result->Some_0 == (key, reserved)
}

pub open spec fn cooldown_remaining_rule(sample: Option<(u64, u32)>, result: Option<u64>) -> bool {
    &&& (result is Some) <==> (sample is Some && sample->Some_0 != (0, 0))
    &&& (result is Some) ==> result->Some_0 == sample->Some_0.0
}

pub open spec fn cooldown_plan_rule(seconds: Option<u64>, known: bool, occupied: usize, maximum: usize, result: CooldownPlan) -> bool {
    &&& (result is Hold) <==> (seconds is None && (known || occupied < maximum))
    &&& (result is Capacity) <==> (seconds is None && !known && occupied >= maximum)
    &&& (result is Limited) <==> (seconds is Some)
    &&& match result {
        CooldownPlan::Limited(wait) => wait as int == if seconds->Some_0 == u64::MAX {
            u64::MAX as int
        } else {
            seconds->Some_0 as int + 1
        },
        _ => true,
    }
}

pub open spec fn deadline_completion_rule<T, E>(completion: Option<Result<T, E>>, remaining: Option<u128>, result: Result<T, CompletionRefusal<E>>) -> bool {
    match result {
        Ok(value) => (remaining is Some && remaining->Some_0 > 0) && completion == Some(Ok(value)),
        Err(CompletionRefusal::Rejected(error)) => completion == Some(Err(error)),
        Err(CompletionRefusal::Deadline) => completion is None
            || ((remaining is None || remaining == Some(0)) && completion is Some && completion->Some_0 is Ok),
    }
}

pub open spec fn lease_deadline_plan_rule<T>(started: T, result: (T, u64)) -> bool {
    result.0 == started && result.1 == 90
}

pub open spec fn cooldown_update_target_rule<T>(row: Option<T>, slot: usize, result: Option<(T, usize)>) -> bool {
    &&& (result is Some) <==> (row is Some)
    &&& (result is Some) ==> result->Some_0 == (row->Some_0, slot)
}

pub open spec fn lease_table_inputs_rule<Observer, Clock>(
    capacity: Option<usize>,
    observe: Observer,
    now: Clock,
    result: (usize, Observer, Clock),
) -> bool {
    &&& (capacity is Some ==> result.0 == capacity->Some_0)
    &&& (capacity is None ==> result.0 == 16_384)
    &&& result.1 == observe
    &&& result.2 == now
}

pub open spec fn retained_byte_slice_rule(bytes: &[u8], result: &[u8]) -> bool {
    result == bytes
}

pub open spec fn address_from_bits_rule(bits: Result<u32, u128>, result: Address) -> bool {
    match result {
        Address::V4(word) => bits == Ok(word),
        Address::V6(word) => bits == Err(word),
    }
}

pub open spec fn address_bits_rule(address: Address, result: Result<u32, u128>) -> bool {
    match result {
        Ok(word) => address == Address::V4(word),
        Err(word) => address == Address::V6(word),
    }
}

pub open spec fn cooldown_size_rule(observed: usize, result: usize) -> bool {
    result == observed
}

pub open spec fn keyed_budget_inputs_rule<Quota, Interval, const N: usize>(
    quotas: [Quota; N], interval: Interval, ordinal: u64,
    result: ([Quota; N], Interval, u64),
) -> bool {
    &&& result.0 == quotas
    &&& result.1 == interval
    &&& result.2 == ordinal
}

pub open spec fn stage_budget_inputs_rule<const N: usize>(
    credits: [usize; N], max_callers: usize, result: ([usize; N], usize),
) -> bool {
    result.0 == credits && result.1 == max_callers
}

pub open spec fn initial_quota_window_rule(result: u64) -> bool {
    result == 0
}

pub open spec fn window_lock_rule<Guard, Poisoned>(
    observation: &Result<Guard, Poisoned>, recover: bool,
) -> bool {
    recover <==> (*observation is Err)
}

}
