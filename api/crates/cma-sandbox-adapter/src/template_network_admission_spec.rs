verus! {

pub open spec fn network_bytes_rule(used: usize, incoming: usize, result: Option<usize>) -> bool {
    let bytes = used as int + incoming as int;
    match result {
        Some(accepted) => bytes <= 65536 && accepted == bytes,
        None => bytes > 65536,
    }
}

pub open spec fn network_count_rule(count: usize, result: bool) -> bool {
    result == (count < 65)
}

pub open spec fn network_optional_list_result<T>(values: Option<&[T]>, result: &[T]) -> bool {
    match values {
        Some(original) => result == original,
        None => result@.is_empty(),
    }
}

pub open spec fn network_parse_result<T, E>(parsed: Result<T, E>, result: Option<T>) -> bool {
    &&& (result is None <==> parsed is Err)
    &&& (parsed matches Ok(address) ==> result == Some(address))
}

#[verifier::prophetic]
pub open spec fn network_entry_matches<'a, T, F: Fn(&'a T) -> bool>(entries: &'a [T], check: F, index: int) -> bool {
    check.ensures((&entries@[index],), true)
}

#[verifier::prophetic]
pub open spec fn network_entry_has_one_answer<'a, T, F: Fn(&'a T) -> bool>(entries: &'a [T], check: F, index: int) -> bool {
    let args = (&entries@[index],);
    &&& check.requires(args)
    &&& (network_entry_matches(entries, check, index) <==> !check.ensures(args, false))
}

#[verifier::prophetic]
pub open spec fn network_entry_answers<'a, T, F: Fn(&'a T) -> bool>(entries: &'a [T], check: F) -> bool {
    forall |i: int| 0 <= i < entries@.len()
        && (forall |previous: int| 0 <= previous < i ==> #[trigger] network_entry_matches(entries, check, previous))
        ==> #[trigger] network_entry_has_one_answer(entries, check, i)
}

#[verifier::prophetic]
pub open spec fn network_entries_result<'a, T, F: Fn(&'a T) -> bool>(entries: &'a [T], check: F, result: bool) -> bool {
    result <==> (forall |i: int| 0 <= i < entries@.len() ==> #[trigger] network_entry_matches(entries, check, i))
}

pub open spec fn network_writer_bytes_result(used: usize, incoming: usize, limit: usize, result: (usize, bool)) -> bool {
    let sum = used as int + incoming as int;
    &&& result.0 == if sum <= usize::MAX { sum } else { usize::MAX as int }
    &&& (result.1 <==> result.0 <= limit)
}

pub open spec fn network_peer_selectors_result(namespace: bool, pod: bool, result: bool) -> bool {
    result <==> !(namespace || pod)
}

pub open spec fn network_port_rule(
    protocol: Option<&str>, port: NetworkPort, end: Option<i32>, result: bool,
) -> bool {
    let supported = protocol matches Some(value) ==> value@ == "TCP"@ || value@ == "UDP"@ || value@ == "SCTP"@;
    let ports = ((port is Any) && end is None)
        || (port matches NetworkPort::Number(start) && 0 < start && start < 65536
            && (end matches Some(last) ==> start <= last && last < 65536));
    result == (supported && ports)
}

pub open spec fn network_block_rule(raw: &str, canonical: &str, range: NetworkRange, result: bool) -> bool {
    result == (raw@ == canonical@ && range.first == range.address)
}

pub open spec fn network_exclusion_rule(
    block: NetworkRange, excluded: NetworkRange, result: bool,
) -> bool {
    let inside = block.first <= excluded.first && excluded.last <= block.last;
    let entire = block.first == excluded.first && block.last == excluded.last;
    result == (block.ipv6 == excluded.ipv6 && inside && !entire)
}

}
