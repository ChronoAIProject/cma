verus! {

pub open spec fn diagnostic_batch_allowed_rule(count: usize, result: bool) -> bool {
    result <==> count as nat <= 200
}

pub open spec fn diagnostic_assignment_clear_rule(
    active: Seq<String>, key: &String, result: bool,
) -> bool {
    result <==> forall |i: int| 0 <= i < active.len() ==> (#[trigger] active[i])@ != key@
}

pub open spec fn diagnostic_revision_rule(revision: u64, result: i64) -> bool {
    &&& (revision <= i64::MAX as u64 ==> result as int == revision as int)
    &&& (revision > i64::MAX as u64 ==> result as int + 18446744073709551616 == revision as int)
}

pub open spec fn diagnostic_expiry_rule(observed: u64, result: DiagnosticExpiry) -> bool {
    let seconds = (observed as int + 86400) % 18446744073709551616;
    let milliseconds = seconds * 1000 % 18446744073709551616;
    &&& (result.add_overflow <==> observed as int + 86400 > u64::MAX as int)
    &&& (result.multiply_overflow <==> seconds * 1000 > u64::MAX as int)
    &&& (milliseconds <= i64::MAX as int ==> result.millis as int == milliseconds)
    &&& (milliseconds > i64::MAX as int ==> result.millis as int + 18446744073709551616 == milliseconds)
}

}
