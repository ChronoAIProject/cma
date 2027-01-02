verus! {

#[verifier::prophetic]
pub open spec fn revive_material_questions<M, A, R, Issue, Retain>(
    read: &ReviveMaterialRead<M, A>,
    issue: Issue,
    retain: Retain,
) -> bool
where
    Issue: FnOnce((u64, &M)) -> Option<R>,
    Retain: FnOnce((A, &M)) -> bool,
{
    match read {
        ReviveMaterialRead::Issued { generation, material: Ok(material) } =>
            super::revive_home_requests::one_revive_answer(issue, (*generation, material)),
        ReviveMaterialRead::Retained { authority, material: Ok(Some(material)) } =>
            super::revive_home_requests::one_revive_answer(retain, (*authority, material)),
        _ => read matches ReviveMaterialRead::Issued { material: Err(_), .. }
            || read matches ReviveMaterialRead::Retained { material: Err(_) | Ok(None), .. }
            || read is Refused,
    }
}

#[verifier::prophetic]
pub open spec fn qualify_revive_execution_credentials_rule<M, A, R, Issue, Retain>(
    read: &ReviveMaterialRead<M, A>,
    issue: Issue,
    retain: Retain,
    result: &Result<ReviveExecutionCredential<M, R>, RevivePreparationFailure>,
) -> bool
where
    Issue: FnOnce((u64, &M)) -> Option<R>,
    Retain: FnOnce((A, &M)) -> bool,
{
    match read {
        ReviveMaterialRead::Issued { generation, material } => match material {
            Err(error) => *result == Err(*error),
            Ok(material) => exists|renewal: Option<R>|
                #[trigger] issue.ensures(((*generation, material),), renewal) && match renewal {
                    None => *result == Err(RevivePreparationFailure::Fatal),
                    Some(renewed) => result matches Ok(credential)
                        && credential.material == *material && credential.renewed == Some(renewed),
                },
        },
        ReviveMaterialRead::Retained { authority, material } => match material {
            Err(error) => *result == Err(*error),
            Ok(None) => *result == Err(RevivePreparationFailure::Fatal),
            Ok(Some(material)) => exists|valid: bool|
                #[trigger] retain.ensures(((*authority, material),), valid)
                    && if valid {
                        result matches Ok(credential)
                            && credential.material == *material && credential.renewed.is_none()
                    } else {
                        *result == Err(RevivePreparationFailure::Fatal)
                    },
        },
        ReviveMaterialRead::Refused => *result == Err(RevivePreparationFailure::Fatal),
    }
}

#[verifier::prophetic]
pub open spec fn revive_funded_home_rule<Funding, Home, F: FnOnce(()) -> Option<Home>>(
    funding: &Result<Funding, ()>,
    read_home: F,
    result: &Result<(Funding, Home), RevivePreparationFailure>,
) -> bool {
    match funding {
        Err(()) => *result == Err(RevivePreparationFailure::Retry),
        Ok(funding) => exists|home: Option<Home>| #[trigger] read_home.ensures(((),), home)
            && match home {
                None => *result == Err(RevivePreparationFailure::Fatal),
                Some(home) => *result == Ok((*funding, home)),
            },
    }
}

#[verifier::prophetic]
pub open spec fn revive_exact_record_answer<'a, Record, Compare: FnOnce((&'a Record, &'a Record)) -> bool>(
    compare: Compare,
    actual: &'a Record,
    expected: &'a Record,
) -> bool {
    &&& super::revive_home_requests::one_revive_answer(compare, (actual, expected))
    &&& compare.ensures(((actual, expected),), *actual == *expected)
}

#[verifier::prophetic]
pub open spec fn affirmative_revive_observation<F: FnOnce(()) -> bool>(observe: F) -> bool {
    exists|valid: bool| #[trigger] observe.ensures(((),), valid) && valid
}

pub open spec fn revive_material_identifies_parent<S, A>(
    actual: &ReviveMaterialCustody<'_, S, A>,
    expected: &ReviveMaterialCustody<'_, S, A>,
) -> bool {
    actual.sandbox@ == expected.sandbox@ && actual.owner@ == expected.owner@
}

#[verifier::prophetic]
pub open spec fn revive_custody_questions<'a, S, A, Compare, Source, Connection, Authority>(
    actual: &ReviveMaterialCustody<'a, S, A>,
    expected: &ReviveMaterialCustody<'a, S, A>,
    source_eq: Compare,
    source_valid: Source,
    connection_valid: Connection,
    authority_eq: Authority,
) -> bool
where
    Compare: FnOnce((&'a S, &'a S)) -> bool,
    Source: FnOnce(()) -> bool,
    Connection: FnOnce(()) -> bool,
    Authority: FnOnce((&'a A, &'a A)) -> bool,
{
    revive_material_identifies_parent(actual, expected) ==> {
        &&& revive_exact_record_answer(source_eq, actual.source, expected.source)
        &&& (*actual.source == *expected.source ==> {
            &&& super::revive_home_requests::one_revive_answer(source_valid, ())
            &&& (affirmative_revive_observation(source_valid) ==> {
                &&& super::revive_home_requests::one_revive_answer(connection_valid, ())
                &&& (affirmative_revive_observation(connection_valid) ==>
                    revive_exact_record_answer(authority_eq, actual.authority, expected.authority))
            })
        })
    }
}

#[verifier::prophetic]
pub open spec fn revive_material_custody_rule<S, A, Source, Connection>(
    actual: &ReviveMaterialCustody<'_, S, A>,
    expected: &ReviveMaterialCustody<'_, S, A>,
    source_valid: Source,
    connection_valid: Connection,
    result: bool,
) -> bool
where
    Source: FnOnce(()) -> bool,
    Connection: FnOnce(()) -> bool,
{
    let bound = revive_material_identifies_parent(actual, expected)
        && *actual.source == *expected.source
        && affirmative_revive_observation(source_valid)
        && *actual.authority == *expected.authority;
    &&& (result ==> bound && affirmative_revive_observation(connection_valid))
    &&& (bound && affirmative_revive_observation(connection_valid) ==> result)
}

}
