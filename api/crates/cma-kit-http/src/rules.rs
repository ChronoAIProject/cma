#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures redirect_rule(result)))]
pub fn follow_redirect(_previous: usize) -> bool {
    false
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_seconds_rule(seconds, nanos, result)))]
pub fn retry_seconds(seconds: u64, nanos: u32) -> u64 {
    if seconds == 0 {
        1
    } else if nanos == 0 || seconds == u64::MAX {
        seconds
    } else {
        seconds + 1
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures declared_length_rule(length, max, result)))]
pub fn declared_length_fits(length: Option<u64>, max: u64) -> bool {
    match length {
        Some(length) => length <= max,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures chunk_rule(used, chunk, max, result)))]
pub fn chunk_fits(used: usize, chunk: usize, max: usize) -> bool {
    used <= max && chunk <= max - used
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_budget_rule(attempt, attempts, delay, floor, remaining, result)))]
pub fn retry_fits(attempt: u8, attempts: u8, delay: u128, floor: u128, remaining: u128) -> bool {
    attempt < attempts && floor < remaining && delay < remaining - floor
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_slots_rule(rate, concurrency, limit, result)))]
pub fn pending_slots(rate: u32, concurrency: u32, limit: u32) -> u32 {
    rate.min(limit).saturating_sub(concurrency)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_rule(class, classes, demand, result)))]
pub fn valid_stage(class: usize, classes: usize, demand: u32) -> bool {
    demand == 1 && class < classes
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StageIdentity {
    pub caller: [u8; 32],
    pub target: [u8; 32],
    pub class: usize,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_target_key_rule(identity, result)))]
pub fn stage_target_key(identity: StageIdentity) -> ([u8; 32], usize) {
    (identity.target, identity.class)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Registration {
    Accept(StageIdentity),
    Duplicate,
    Capacity,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires identity.class < N,
    ensures registration_rule(identity, caller_classes, target_busy, callers, max, result),
))]
pub fn registration<const N: usize>(
    identity: StageIdentity,
    caller_classes: Option<&[bool; N]>,
    target_busy: bool,
    callers: usize,
    max: usize,
) -> Registration {
    let caller_busy = match caller_classes {
        Some(classes) => classes[identity.class],
        None => false,
    };
    if caller_busy || target_busy {
        Registration::Duplicate
    } else if caller_classes.is_none() && callers >= max {
        Registration::Capacity
    } else {
        Registration::Accept(identity)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_batch_rule(limit, history, in_flight, result)))]
pub fn lease_batch(limit: u32, history: u32, in_flight: u32) -> u32 {
    let ceiling = (limit / 20).max(1);
    let floor = if limit >= 1_000 {
        (limit / 60).clamp(3, 16).min(ceiling)
    } else if limit >= 60 {
        (limit / 60).clamp(2, 3).min(ceiling)
    } else {
        1
    };
    history.max(in_flight).max(floor).min(ceiling)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures v4_rule(a, b, c, result)))]
pub fn public_v4(a: u8, b: u8, c: u8) -> bool {
    !(a == 0
        || a == 10
        || a == 127
        || a >= 224
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && (b == 0 || b == 168))
        || (a == 100 && (64..=127).contains(&b))
        || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
        || (a == 203 && b == 0 && c == 113))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures native_v6_rule(first, second, result)))]
pub fn public_native_v6(first: u16, second: u16) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert((first & 0xe000 == 0x2000) == (0x2000 <= first && first < 0x4000)) by (bit_vector);
    }
    first & 0xe000 == 0x2000
        && first != 0x2002
        && !(first == 0x2001 && (second < 0x200 || second == 0xdb8))
        && first != 0x3fff
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mapped_rule(prefix, result)))]
pub fn is_mapped(prefix: u128) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert((prefix >> 32 == 0xffff) == (0xffff00000000 <= prefix && prefix <= 0xffffffffffff)) by (bit_vector);
    }
    prefix >> 32 == 0xffff
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures network_prefix_rule(address, result)))]
pub fn network_prefix(address: u128) -> u128 {
    let network = address & 0xffffffffffffffff0000000000000000u128;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(network == (address / 0x10000000000000000u128) * 0x10000000000000000u128) by (bit_vector)
            requires network == address & 0xffffffffffffffff0000000000000000u128;
    }
    network
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures forwarded_index_rule(length, skipped, result)))]
pub fn forwarded_index(length: usize, skipped: usize) -> Option<usize> {
    if skipped >= length {
        None
    } else {
        Some(length - 1 - skipped)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures forwarded_token_rule(old(tokens)@, token, final(tokens)@, result)))]
pub fn append_forwarded_token<'a>(tokens: &mut Vec<&'a str>, token: &'a str) -> bool {
    if token.is_empty() {
        return false;
    }
    tokens.push(token);
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pseudo_v4_rule(first, result)))]
pub fn pseudo_v4(first: u8) -> bool {
    first >= 240
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effective_limit_rule(limit, maximum, result)))]
pub fn effective_limit(limit: Option<u16>, maximum: u32) -> u32 {
    match limit {
        Some(limit) => u32::from(limit).max(1).min(maximum),
        None => maximum,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires count_inputs(maximum, limit),
    ensures permit_count_rule(maximum, limit, result)
))]
pub fn permits_required(maximum: u32, limit: u32) -> u32 {
    maximum - (limit - 1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures jitter_rule(sequence, result)))]
pub fn jitter_percent(sequence: u64) -> u64 {
    sequence % 11
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures accept_ordinal_rule(previous, result)))]
pub fn accept_ordinal(previous: u64) -> (u64, u64) {
    let ordinal = previous.wrapping_add(1);
    (ordinal, jitter_percent(ordinal))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures https_target_rule(https, host, user, password, fragment, result)))]
pub fn https_target(https: bool, host: bool, user: bool, password: bool, fragment: bool) -> bool {
    https && host && !user && !password && !fragment
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures timeout_choice_rule(request, caller, result)))]
pub fn earlier_request_timeout(request: Option<u128>, caller: Option<u128>) -> bool {
    match (request, caller) {
        (Some(request), Some(caller)) => request < caller,
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Address {
    V4(u32),
    V6(u128),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures mapped_address_rule(address, result)))]
pub fn mapped_address(address: u128) -> Option<u32> {
    if !is_mapped(address) {
        return None;
    }
    let low = address as u32;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(low as u128 == address % 0x100000000u128) by (bit_vector)
            requires low == address as u32;
    }
    Some(low)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canonical_address_rule(address, result)))]
pub fn canonical_address(address: Address) -> Address {
    match address {
        Address::V6(bits) => match mapped_address(bits) {
            Some(mapped) => Address::V4(mapped),
            None => address,
        },
        Address::V4(_) => address,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures normalize_address_rule(address, result)))]
pub fn normalize_address(address: Address) -> Address {
    match canonical_address(address) {
        v4 @ Address::V4(_) => v4,
        Address::V6(bits) => Address::V6(network_prefix(bits)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures public_v4_address_rule(address, result)))]
pub fn public_v4_address(address: u32) -> bool {
    let a = (address >> 24) as u8;
    let b = (address >> 16) as u8;
    let c = (address >> 8) as u8;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(a as u32 == address / 0x1000000u32) by (bit_vector)
            requires a == (address >> 24) as u8;
        assert(b as u32 == (address / 0x10000u32) % 256u32) by (bit_vector)
            requires b == (address >> 16) as u8;
        assert(c as u32 == (address / 0x100u32) % 256u32) by (bit_vector)
            requires c == (address >> 8) as u8;
    }
    public_v4(a, b, c)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures public_address_rule(address, result)))]
pub fn public_address(address: Address) -> bool {
    match address {
        Address::V4(address) => public_v4_address(address),
        Address::V6(address) => match mapped_address(address) {
            Some(address) => public_v4_address(address),
            None => {
                let first = (address >> 112) as u16;
                let second = (address >> 96) as u16;
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    assert(first as u128 == address / 0x10000000000000000000000000000u128) by (bit_vector)
                        requires first == (address >> 112) as u16;
                    assert(second as u128 == (address / 0x1000000000000000000000000u128) % 65536u128) by (bit_vector)
                        requires second == (address >> 96) as u16;
                }
                public_native_v6(first, second)
            }
        },
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum TargetHost {
    Domain,
    Literal(Address),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures keep_target_rule(https, host, user, password, fragment, result)))]
pub fn keep_target(
    https: bool,
    host: Option<TargetHost>,
    user: bool,
    password: bool,
    fragment: bool,
) -> bool {
    if !https_target(https, host.is_some(), user, password, fragment) {
        return false;
    }
    match host {
        Some(TargetHost::Domain) => true,
        Some(TargetHost::Literal(address)) => public_address(address),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LeaseRefusal {
    Limited(u64),
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures charge_rule(response, result)))]
pub fn charge_outcome(response: Option<Option<u64>>) -> Result<(), LeaseRefusal> {
    match response {
        Some(None) => Ok(()),
        Some(Some(wait)) => Err(LeaseRefusal::Limited(wait)),
        None => Err(LeaseRefusal::Unavailable),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures fallback_rule(tokens, outcome, result)))]
pub fn retry_limited_batch(tokens: u32, outcome: &Result<(), LeaseRefusal>) -> bool {
    tokens > 1 && matches!(outcome, Err(LeaseRefusal::Limited(_)))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures spend_rule(remaining, result)))]
pub fn spend_credit(remaining: u32) -> Option<u32> {
    remaining.checked_sub(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires positive_charge(tokens),
    ensures refill_rule(tokens, result)
))]
pub fn confirmed_balance(tokens: u32) -> u32 {
    tokens - 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discard_rule(old_balance, result)))]
pub fn discard_plan(old_balance: u32) -> (u64, u32) {
    (u64::from(old_balance), 0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LeaseWindow {
    pub arrivals: u32,
    pub previous_arrivals: u32,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures measured_lease_batch_rule(limit, window, in_flight, result)))]
pub fn measured_lease_batch(limit: u32, window: &LeaseWindow, in_flight: u32) -> u32 {
    lease_batch(limit, window.previous_arrivals, in_flight)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LeaseCharge<'a, T> {
    pub key: &'a str,
    pub limit: u32,
    pub tokens: u32,
    pub started: T,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_charge_plan_rule(key, limit, window, in_flight, started, &result)))]
pub fn prepare_lease_charge<'a, T>(
    key: &'a str,
    limit: u32,
    window: &LeaseWindow,
    in_flight: u32,
    started: T,
) -> LeaseCharge<'a, T> {
    LeaseCharge {
        key,
        limit,
        tokens: measured_lease_batch(limit, window, in_flight),
        started,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures single_lease_charge_rule(&charge, &result)))]
pub fn single_lease_charge<T>(charge: LeaseCharge<'_, T>) -> LeaseCharge<'_, T> {
    LeaseCharge {
        tokens: 1,
        ..charge
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires charge.tokens > 0,
    ensures lease_refill_plan_rule(&charge, &result),
))]
pub fn lease_refill_plan<T>(charge: LeaseCharge<'_, T>) -> (u32, T) {
    (confirmed_balance(charge.tokens), charge.started)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_eviction_rule(owners, expired, result)))]
pub fn lease_evictable(owners: usize, expired: Option<bool>) -> bool {
    owners == 1 && matches!(expired, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LeaseEntry<'a, T> {
    Existing(&'a T),
    Cleanup,
    Vacant,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_entry_rule(existing, cleanup_due, result)))]
pub fn lease_entry<T>(existing: Option<&T>, cleanup_due: bool) -> LeaseEntry<'_, T> {
    match existing {
        Some(entry) => LeaseEntry::Existing(entry),
        None if cleanup_due => LeaseEntry::Cleanup,
        None => LeaseEntry::Vacant,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_entry_at_rule(existing, since_cleanup, result)))]
pub fn lease_entry_at<T>(existing: Option<&T>, since_cleanup: Option<u128>) -> LeaseEntry<'_, T> {
    lease_entry(existing, since_cleanup.is_some())
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_idle_for_lock_rule(owners, result)))]
pub fn lease_idle_for_lock(owners: usize) -> bool {
    owners == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_evictable_at_rule(owners, since_expiry, result)))]
pub fn lease_evictable_at(owners: usize, since_expiry: Option<u128>) -> bool {
    lease_evictable(owners, Some(since_expiry.is_some()))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LeaseAuthorize<'a, T> {
    Cached(T),
    Direct { key: &'a str, limit: u32, tokens: u32 },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_authorize_route_rule(entry, key, limit, result)))]
pub fn lease_authorize_route<T>(entry: Option<T>, key: &str, limit: u32) -> LeaseAuthorize<'_, T> {
    match entry {
        Some(entry) => LeaseAuthorize::Cached(entry),
        None => LeaseAuthorize::Direct { key, limit, tokens: 1 },
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_in_flight_rule(owners, result)))]
pub fn lease_in_flight(owners: usize) -> u32 {
    let count = owners.saturating_sub(1);
    if count > u32::MAX as usize {
        u32::MAX
    } else {
        count as u32
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures jittered_age_parts_rule(seconds, nanos, percent, result)))]
pub fn jittered_age_parts(seconds: u64, nanos: u32, percent: u64) -> (u64, u32) {
    let age = seconds as u128 * 1_000_000_000 + nanos as u128;
    let percent = if percent > 10 { 10 } else { percent };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let bound: int = u64::MAX as int * 1_000_000_000 + u32::MAX as int;
        assert(age as int <= bound);
        assert(age as int * percent as int <= bound * 10) by(nonlinear_arith)
            requires 0 <= age as int <= bound, 0 <= percent as int <= 10;
        assert(bound * 10 <= u128::MAX as int);
    }
    let scaled = age * percent as u128;
    let floor = scaled / 100;
    let remainder = scaled % 100;
    let round_up = if remainder > 50 || (remainder == 50 && floor % 2 == 1) { 1 } else { 0 };
    let revised = age + floor + round_up;
    let maximum = u64::MAX as u128 * 1_000_000_000 + 999_999_999;
    let representable = if revised > maximum { maximum } else { revised };
    ((representable / 1_000_000_000) as u64, (representable % 1_000_000_000) as u32)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_capacity_rule(entry_count, capacity, result)))]
pub fn lease_capacity_available(entry_count: usize, capacity: usize) -> bool {
    entry_count < capacity
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_rule(*old(retiring), *final(retiring), result)))]
pub fn begin_retirement(retiring: &mut bool) -> bool {
    let first = !*retiring;
    *retiring = true;
    first
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LeaseObservation {
    pub rotate: bool,
    pub window: LeaseWindow,
    pub discard: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_observation_rule(age_nanos, expires, window, result)))]
pub fn lease_observation(
    age_nanos: u128,
    expires: Option<u128>,
    window: &LeaseWindow,
) -> LeaseObservation {
    let rotate = age_nanos >= 90_000_000_000;
    let previous_arrivals = if !rotate {
        window.previous_arrivals
    } else if age_nanos < 180_000_000_000 {
        window.arrivals
    } else {
        0
    };
    LeaseObservation {
        rotate,
        window: LeaseWindow {
            arrivals: if rotate {
                1
            } else {
                window.arrivals.saturating_add(1)
            },
            previous_arrivals,
        },
        discard: expires.is_some(),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures corroboration_rule(edge, worker, ipv6_override, result)))]
pub fn check_adjacent_visitor(edge: bool, worker: bool, ipv6_override: bool) -> bool {
    edge && !worker && !ipv6_override
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures single_ip_header_rule(single, length, trimmed, result)))]
pub fn single_ip_header(single: bool, length: usize, trimmed: usize) -> bool {
    single && length > 0 && length == trimmed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures proxy_selection_rule(upstream, adjacent, reported, result)))]
pub fn cloudflare_client(
    upstream: Address,
    adjacent: Option<Address>,
    reported: Option<Address>,
) -> Address {
    match (adjacent, reported) {
        (Some(Address::V4(visitor)), Some(Address::V4(header))) => {
            let first = (visitor >> 24) as u8;
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(first as u32 == visitor / 0x1000000u32) by (bit_vector)
                    requires first == (visitor >> 24) as u8;
            }
            if visitor == header && !pseudo_v4(first) {
                Address::V4(visitor)
            } else {
                upstream
            }
        }
        (Some(Address::V6(visitor)), Some(Address::V6(header))) if visitor == header => {
            Address::V6(visitor)
        }
        _ => upstream,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures keep_caller_rule(classes@, released, result)))]
pub fn keep_caller(classes: &[bool], released: usize) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= classes.len(),
            forall |prior: int| 0 <= prior < index ==> prior == released || !#[trigger] classes@[prior],
        decreases classes.len() - index,
    ))]
    while index < classes.len() {
        if index != released && classes[index] {
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StageRelease {
    pub remove_caller: Option<[u8; 32]>,
    pub remove_target: ([u8; 32], usize),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires identity.class < N,
    ensures release_stage_rule(old(classes)@, identity, final(classes)@, result)
))]
pub fn release_stage<const N: usize>(
    classes: &mut [bool; N],
    identity: StageIdentity,
) -> StageRelease {
    let keep = keep_caller(classes, identity.class);
    classes[identity.class] = false;
    StageRelease {
        remove_caller: if keep { None } else { Some(identity.caller) },
        remove_target: stage_target_key(identity),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures permit_is_current_rule(sampled, current, result)))]
pub fn permit_is_current(sampled: u32, current: u32) -> bool {
    sampled == current
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetentionMode {
    Stream,
    Release,
    LastByteOwner,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retention_rule(enabled, empty, result)))]
pub fn retention_mode(enabled: bool, empty: bool) -> RetentionMode {
    if !enabled {
        RetentionMode::Stream
    } else if empty {
        RetentionMode::Release
    } else {
        RetentionMode::LastByteOwner
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AcceptFailure {
    Refused,
    Aborted,
    Reset,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures accept_retry_rule(error, result)))]
pub fn retry_accept_now(error: AcceptFailure) -> bool {
    match error {
        AcceptFailure::Refused | AcceptFailure::Aborted | AcceptFailure::Reset => true,
        AcceptFailure::Other => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures body_append_rule(old(body)@, chunk@, max, final(body)@, result)))]
pub fn append_chunk(body: &mut Vec<u8>, chunk: &[u8], max: usize) -> bool {
    if !chunk_fits(body.len(), chunk.len(), max) {
        return false;
    }
    body.extend_from_slice(chunk);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(body@.len() == old(body)@.len() + chunk@.len());
        assert(body@ =~= old(body)@ + chunk@);
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures body_start_rule(length, max, reserve, result)))]
pub fn body_start(length: Option<u64>, max: usize, reserve: bool) -> Option<usize> {
    if !declared_length_fits(length, max as u64) {
        return None;
    }
    match length {
        Some(length) if reserve => Some(length as usize),
        _ => Some(0),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adjacent_client_rule(upstream, result)))]
pub fn adjacent_client_index(upstream: usize) -> Option<usize> {
    upstream.checked_sub(1)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures client_selection_rule(peer, peer_trusted, forwarded, result)))]
pub fn select_client_address(
    peer: Address,
    peer_trusted: bool,
    forwarded: Option<Address>,
) -> Address {
    match forwarded {
        Some(address) if peer_trusted => address,
        _ => peer,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LeaseEvent {
    Charged,
    Leased,
    Refused,
    Unavailable,
    Discarded(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_event_rule(outcome, result)))]
pub fn lease_event(outcome: &Result<bool, LeaseRefusal>) -> LeaseEvent {
    match outcome {
        Ok(true) => LeaseEvent::Charged,
        Ok(false) => LeaseEvent::Leased,
        Err(LeaseRefusal::Limited(_)) => LeaseEvent::Refused,
        Err(LeaseRefusal::Unavailable) => LeaseEvent::Unavailable,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum QueuePoll {
    Withdrawal,
    Deadline,
    Permit,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_poll_order_rule(result@)))]
pub fn queue_poll_order() -> [QueuePoll; 3] {
    [
        QueuePoll::Withdrawal,
        QueuePoll::Deadline,
        QueuePoll::Permit,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum QueueRefusal {
    Withdrawn,
    TimedOut,
    Capacity,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum Refusal {
    Limited(u64),
    Draining,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queue_result_rule(attempt, result)))]
pub fn queue_result<T>(attempt: Result<T, QueueRefusal>) -> Result<T, Refusal> {
    match attempt {
        Ok(permit) => Ok(permit),
        Err(QueueRefusal::Withdrawn) => Err(Refusal::Draining),
        Err(QueueRefusal::Capacity | QueueRefusal::TimedOut) => Err(Refusal::Limited(1)),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures anonymous_charge_rule(permit, wait, result)))]
pub fn anonymous_charge<T>(permit: T, wait: Option<u64>) -> Result<T, Refusal> {
    match wait {
        Some(wait) => Err(Refusal::Limited(wait)),
        None => Ok(permit),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures semaphore_capacity_rule(capacity, result)))]
pub fn semaphore_capacity(capacity: usize) -> Option<u32> {
    if capacity <= u32::MAX as usize {
        Some(capacity as u32)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HeaderRewrite<T> {
    Remove,
    Replace(T),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures header_rewrite_rule(value, result)))]
pub fn header_rewrite<T>(value: Option<T>) -> HeaderRewrite<T> {
    match value {
        Some(value) => HeaderRewrite::Replace(value),
        None => HeaderRewrite::Remove,
    }
}

/// Accept an exact size only within the cap, or clip an advisory upper bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_limit_rule(exact, upper, cap, result)))]
pub fn response_limit(exact: Option<usize>, upper: Option<u64>, cap: usize) -> Option<usize> {
    match exact {
        Some(bytes) if bytes > cap => None,
        Some(bytes) => Some(bytes),
        None => Some(upper.unwrap_or(u64::MAX).min(cap as u64) as usize),
    }
}

/// Count the additional permits required at the specified byte granularity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_permits_rule(size, unit, held, result)))]
pub fn response_permits(size: usize, unit: usize, held: usize) -> Option<usize> {
    if unit == 0 {
        return None;
    }
    if size == 0 {
        return Some(0);
    }
    let base = size - 1;
    let full = base / unit;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let base = base as int;
        let unit = unit as int;
        let full = full as int;
        vstd::arithmetic::div_mod::lemma_fundamental_div_mod(base, unit);
        assert(full * unit <= base < (full + 1) * unit) by (nonlinear_arith)
            requires base == unit * full + base % unit, 0 <= base % unit < unit,
        {}
        assert(full <= base) by (nonlinear_arith)
            requires unit > 0, full >= 0, full * unit <= base,
        {}
    }
    let additional = (full + 1).saturating_sub(held);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        let credits = held as int + additional as int;
        let divisor = unit as int;
        let rounded = full as int + 1;
        assert(size as int <= credits * divisor) by (nonlinear_arith)
            requires divisor > 0, credits >= rounded, size as int <= rounded * divisor,
        {}
    }
    Some(additional)
}

/// A missing observation means the overall deadline elapsed.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures read_wait_advances_rule(previous, current, result)))]
pub fn read_wait_advances(previous: usize, current: Option<usize>) -> bool {
    match current {
        Some(current) => current != previous,
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures keyed_budget_slot_rule(budgets@, slot, result)))]
pub fn keyed_budget_at<T>(budgets: &[T], slot: usize) -> Option<&T> {
    if slot < budgets.len() {
        Some(&budgets[slot])
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures keyed_cleanup_rule(budgets@, ordinal, every, result)))]
pub fn keyed_cleanup_plan<T>(budgets: &[T], ordinal: u64, every: u64) -> Option<&[T]> {
    if ordinal.checked_rem(every) == Some(0) {
        Some(budgets)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LocalCharge {
    Continue,
    Refuse(u64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures local_charge_rule(local, result)))]
pub fn local_charge(local: Result<(), u64>) -> LocalCharge {
    match local {
        Ok(()) => LocalCharge::Continue,
        Err(wait) => LocalCharge::Refuse(wait),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct WindowReservationPlan {
    pub reset: Option<u64>,
    pub count: Option<u32>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures window_reservation_rule(active, requested, current, limit, result)))]
pub fn window_reservation(
    active: u64,
    requested: u64,
    current: u32,
    limit: u32,
) -> WindowReservationPlan {
    let reset = if active == requested {
        None
    } else {
        Some(requested)
    };
    let used = if reset.is_some() { 0 } else { current };
    let count = if used < limit { Some(used + 1) } else { None };
    WindowReservationPlan { reset, count }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum WindowRelease {
    Keep,
    Remove,
    Replace(u32),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures window_release_rule(reserved, active, count, result)))]
pub fn window_release(reserved: u64, active: u64, count: Option<u32>) -> WindowRelease {
    if reserved != active {
        return WindowRelease::Keep;
    }
    match count {
        None => WindowRelease::Keep,
        Some(0 | 1) => WindowRelease::Remove,
        Some(used) => WindowRelease::Replace(used - 1),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures window_drop_target_rule(held, key, reserved, result)))]
pub fn window_drop_target<K>(
    held: bool,
    key: &K,
    reserved: u64,
) -> Option<(&K, u64)> {
    if held {
        Some((key, reserved))
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CooldownPlan {
    Hold,
    Limited(u64),
    Capacity,
}

/// Keep the whole-second delay of a live deadline, including a subsecond delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cooldown_remaining_rule(sample, result)))]
pub fn cooldown_remaining(sample: Option<(u64, u32)>) -> Option<u64> {
    match sample {
        Some((seconds, nanos)) if seconds != 0 || nanos != 0 => Some(seconds),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cooldown_plan_rule(seconds, known, occupied, maximum, result)))]
pub fn cooldown_plan(
    seconds: Option<u64>,
    known: bool,
    occupied: usize,
    maximum: usize,
) -> CooldownPlan {
    match seconds {
        Some(seconds) => CooldownPlan::Limited(seconds.saturating_add(1)),
        None if !known && occupied >= maximum => CooldownPlan::Capacity,
        None => CooldownPlan::Hold,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletionRefusal<E> {
    Deadline,
    Rejected(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deadline_completion_rule(completion, remaining, result)))]
pub fn deadline_completion<T, E>(
    completion: Option<Result<T, E>>,
    remaining: Option<u128>,
) -> Result<T, CompletionRefusal<E>> {
    match completion {
        Some(Err(error)) => Err(CompletionRefusal::Rejected(error)),
        Some(Ok(value)) if matches!(remaining, Some(nanos) if nanos > 0) => Ok(value),
        _ => Err(CompletionRefusal::Deadline),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_deadline_plan_rule(started, result)))]
pub fn lease_deadline_plan<T>(started: T) -> (T, u64) {
    (started, 90)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cooldown_update_target_rule(row, slot, result)))]
pub fn cooldown_update_target<T>(row: Option<T>, slot: usize) -> Option<(T, usize)> {
    match row {
        Some(row) => Some((row, slot)),
        None => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lease_table_inputs_rule(capacity, observe, now, result)))]
pub fn lease_table_inputs<Observer, Clock>(
    capacity: Option<usize>,
    observe: Observer,
    now: Clock,
) -> (usize, Observer, Clock) {
    let capacity = match capacity {
        Some(capacity) => capacity,
        None => 16_384,
    };
    (capacity, observe, now)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_byte_slice_rule(bytes, result)))]
pub fn retained_byte_slice(bytes: &[u8]) -> &[u8] {
    bytes
}

/// The success variant carries the IPv4 word. The other variant carries the IPv6 word.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures address_from_bits_rule(bits, result)))]
pub fn address_from_bits(bits: Result<u32, u128>) -> Address {
    match bits {
        Ok(bits) => Address::V4(bits),
        Err(bits) => Address::V6(bits),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures address_bits_rule(address, result)))]
pub fn address_bits(address: Address) -> Result<u32, u128> {
    match address {
        Address::V4(bits) => Ok(bits),
        Address::V6(bits) => Err(bits),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cooldown_size_rule(observed, result)))]
pub fn cooldown_size(observed: usize) -> usize {
    observed
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures keyed_budget_inputs_rule(quotas, interval, ordinal, result)))]
pub fn keyed_budget_inputs<Quota, Interval, const N: usize>(
    quotas: [Quota; N],
    interval: Interval,
    ordinal: u64,
) -> ([Quota; N], Interval, u64) {
    (quotas, interval, ordinal)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stage_budget_inputs_rule(credits, max_callers, result)))]
pub fn stage_budget_inputs<const N: usize>(
    credits: [usize; N],
    max_callers: usize,
) -> ([usize; N], usize) {
    (credits, max_callers)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures initial_quota_window_rule(result)))]
pub fn initial_quota_window() -> u64 {
    0
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures window_lock_rule(observation, result)))]
pub fn window_lock<Guard, Poisoned>(observation: &Result<Guard, Poisoned>) -> bool {
    observation.is_err()
}
