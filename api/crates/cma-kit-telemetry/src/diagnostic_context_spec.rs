verus! {

pub open spec fn scoped_context_rule<T, E>(observed: Result<T, E>, result: Option<T>) -> bool {
    &&& (result is Some) <==> (observed is Ok)
    &&& (result is Some ==> result->Some_0 == observed->Ok_0)
}

pub open spec fn background_labels_rule(worker: &'static str, labels: BackgroundLabels) -> bool {
    &&& labels.worker@ == worker@
    &&& labels.route@ == "none"@
    &&& labels.request_hash@ == "none"@
    &&& labels.phase@ == "unspecified"@
}


pub open spec fn scope_inputs_rule<Label, Work>(
    labels: (Label, Label, &'static str, &'static str),
    work: Work,
    pair: ((Label, Label, &'static str, &'static str), Work),
) -> bool {
    pair.0.0 == labels.0 && pair.0.1 == labels.1
        && pair.0.2 == labels.2 && pair.0.3 == labels.3 && pair.1 == work
}

}
