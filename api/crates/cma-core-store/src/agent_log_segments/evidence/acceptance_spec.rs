verus! {

pub open spec fn writer_evidence_acceptance_rule(check: RecordCheck, accepted: bool) -> bool {
    match check {
        RecordCheck::Output { valid } => accepted == valid,
        RecordCheck::UncheckedOutput => !accepted,
        RecordCheck::Retained { valid, stored, expected } =>
            accepted == (valid && stored.0@ == expected.0@ && stored.1@ == expected.1@),
    }
}

}
