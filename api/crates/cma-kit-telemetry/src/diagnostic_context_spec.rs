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

}
