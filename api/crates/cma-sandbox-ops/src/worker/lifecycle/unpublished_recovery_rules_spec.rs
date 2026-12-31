use vstd::std_specs::iter::IteratorSpec;

verus! {
pub open spec fn unsettled_recovery_rule<T>(receipt: Option<&T>, result: bool) -> bool {
    result <==> receipt is None
}

pub open spec fn recovery_receipt_route_rule(
    boot: Option<&str>, result: RecoveryReceiptRoute<'_>,
) -> bool {
    &&& (result is Nonexecuting <==> boot is None)
    &&& (result matches RecoveryReceiptRoute::BootBound(id) ==> boot == Some(id))
}

pub open spec fn recovery_control_scalar(character: char) -> bool {
    (character as u32) < 32 || 127 <= (character as u32) < 160
}

pub open spec fn recovery_visible_chars(text: Seq<char>) -> Seq<char>
    decreases text.len(),
{
    if text.len() == 0 {
        Seq::empty()
    } else {
        let tail = recovery_visible_chars(text.drop_first());
        if recovery_control_scalar(text.first()) { tail } else { seq![text.first()] + tail }
    }
}

pub open spec fn recovery_diagnostic_chars_rule(detail: &str, result: Seq<char>) -> bool {
    let visible = recovery_visible_chars(detail@);
    &&& result.len() <= 300
    &&& result == visible.take(if visible.len() < 300 { visible.len() as int } else { 300 })
}
}
