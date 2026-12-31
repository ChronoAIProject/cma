verus! {

pub open spec fn ended_message_rule(assembled: usize, same_message: bool, ends: bool) -> bool {
    !ends <==> assembled == 0 || same_message
}

pub open spec fn message_evidence_rule(assembled: usize, held: bool, chunk: bool, evidence: bool) -> bool {
    !evidence <==> !chunk || (assembled > 0 && !held)
}

pub open spec fn published_text_rule(before: usize, after: usize, published: bool, incremental: bool, publishes: bool) -> bool {
    let started = published || (before == 0 && incremental);
    publishes <==> started && before < after
}

}
