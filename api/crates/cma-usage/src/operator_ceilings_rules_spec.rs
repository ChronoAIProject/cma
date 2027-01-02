verus! {

pub open spec fn operator_ceilings_field_rule<T>(field: Option<Result<T, ()>>, plan: CeilingsField<T>) -> bool {
    match field {
        None => plan is Default,
        Some(Ok(document)) => plan == CeilingsField::Decode(document),
        Some(Err(())) => plan is Malformed,
    }
}

pub open spec fn operator_ceilings_write_rule<T>(
    next: Option<T>, document_present: bool, revision: u64, write: CeilingsWrite<T>,
) -> bool {
    match write {
        CeilingsWrite::Unchanged => next is None,
        CeilingsWrite::Update { next: retained, fence } => {
            &&& next == Some(retained)
            &&& match fence {
                CeilingsFence::Insert => !document_present,
                CeilingsFence::SetInitial => document_present && revision == 0,
                CeilingsFence::SetRevision(expected) => document_present && revision != 0 && expected == revision,
            }
        },
    }
}

pub open spec fn operator_ceilings_evidence_rule<T>(evidence: Option<T>, result: Result<T, ()>) -> bool {
    match evidence {
        Some(evidence) => result == Ok(evidence),
        None => result == Err(()),
    }
}

pub open spec fn operator_ceilings_failure_rule<Driver, Domain>(
    failure: CeilingsFailure<Driver, Domain>, action: CeilingsFailureAction<Driver, Domain>,
) -> bool {
    match failure {
        CeilingsFailure::Driver { error, retry } => {
            if retry { action is Retry } else { action == CeilingsFailureAction::Driver(error) }
        },
        CeilingsFailure::Domain(error) => action == CeilingsFailureAction::Domain(error),
    }
}

}
