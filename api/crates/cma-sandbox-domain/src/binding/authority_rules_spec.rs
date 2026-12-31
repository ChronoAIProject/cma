verus! {

pub open spec fn binding_generation_submission_rule(
    current: u64, expected: Option<u64>, guarded: bool, accepted: bool,
) -> bool {
    accepted == (expected == Some(current) || (!guarded && expected is None))
}

pub open spec fn binding_credential_bytes_rule(bytes: Seq<u8>, accepted: bool) -> bool {
    accepted == (1 <= bytes.len() <= 4096
        && forall|i: int| 0 <= i < bytes.len() ==> {
            let byte = #[trigger] bytes[i];
            byte > 32 && byte != 127
        })
}

pub open spec fn binding_preparation_window_rule(start: i64, end: i64, accepted: bool) -> bool {
    let duration = end as int - start as int;
    accepted == (start > 0 && 1 <= duration <= 604800)
}

pub open spec fn binding_preparation_current_rule(start: i64, end: i64, now: i64, accepted: bool) -> bool {
    accepted == (start <= now < end)
}

}
