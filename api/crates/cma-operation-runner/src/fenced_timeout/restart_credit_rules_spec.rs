verus! {

pub open spec fn restart_credit_rule<E>(
    repeated: bool, standing: bool, owner: &str, parent: Option<Option<&str>>,
    credit: Option<Result<(), E>>, result: DispatchCredit<E>,
) -> bool {
    let required = !repeated && standing;
    let owned = parent matches Some(Some(subject)) && subject@ == owner@;
    &&& (result is Proceed <==> !required || owned && (credit matches Some(Ok(_))))
    &&& (result is ReadParent <==> required && parent is None)
    &&& (result is MissingParent <==> required && parent == Some(None))
    &&& (result is OwnerConflict <==> required && (parent matches Some(Some(_))) && !owned)
    &&& (result is CheckStanding <==> required && owned && credit is None)
    &&& (result is Refused <==> required && owned && (credit matches Some(Err(_))))
    &&& (result matches DispatchCredit::Refused(error) ==> credit == Some(Err(error)))
}

}
