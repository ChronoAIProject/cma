verus! {

pub open spec fn credit_episode_receipt_rule(
    payer: &str,
    stored_payer: &str,
    undispatched: bool,
    expected: Option<CreditEpisodeReceipt<'_>>,
    actual: CreditEpisodeReceipt<'_>,
    route: CreditEpisodeReceiptRoute,
) -> bool {
    let same_payer = payer@ == stored_payer@;
    let exact = expected matches Some(value)
        && (value.agent@, value.born_at@, value.turn, value.generation)
            == (actual.agent@, actual.born_at@, actual.turn, actual.generation);
    &&& ((route is WrongPayer) <==> !same_payer)
    &&& ((route is UndispatchedRefusal) <==> (same_payer && undispatched))
    &&& ((route is ReceiptChanged) <==> (same_payer && !undispatched && expected.is_some() && !exact))
    &&& ((route is ConsumeReceipt) <==> (same_payer && !undispatched && exact))
    &&& ((route is UnlistedControl) <==> (same_payer && !undispatched && expected.is_none()))
}

pub open spec fn credit_episode_evidence_rule<T>(
    cutoff: Option<T>, terminal: bool, route: CreditEpisodeEvidence<T>,
) -> bool {
    match route {
        CreditEpisodeEvidence::Cutoff(proof) => cutoff == Some(proof),
        CreditEpisodeEvidence::TerminalSource => cutoff.is_none() && terminal,
        CreditEpisodeEvidence::Pending => cutoff.is_none() && !terminal,
    }
}

pub open spec fn credit_episode_distinct_rule(
    submitted: usize, indexed: usize, distinct: bool,
) -> bool {
    distinct <==> submitted == indexed
}

pub open spec fn credit_episode_complete_rule(remaining: usize, complete: bool) -> bool {
    complete <==> remaining == 0
}

}
