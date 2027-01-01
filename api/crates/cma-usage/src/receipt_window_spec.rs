verus! {

pub open spec fn source_initial_window(window: &IndexedWindow<'_>, point: &ReceiptPoint<'_>) -> bool {
    &&& window.schema == Some(point.schema)
    &&& window.revision == 1
    &&& window.sandbox@ == point.sandbox@
    &&& window.start <= point.at < window.end
}

pub open spec fn window_decision_rule(
    window: &IndexedWindow<'_>, point: &ReceiptPoint<'_>,
    already_selected: bool, result: WindowDecision,
) -> bool {
    let source = source_initial_window(window, point);
    let owns_window = window.owner@ == point.owner@;
    &&& ((result is Select) ==> (source && owns_window && !already_selected))
    &&& ((result is OtherOwner) ==> (source && !owns_window))
    &&& ((result is Corrupt) <==> (!source || (owns_window && already_selected)))
}

}
