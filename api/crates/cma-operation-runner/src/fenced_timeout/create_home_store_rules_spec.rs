verus! {

pub open spec fn create_rollback_debts_result<H, E>(
    managed: bool, home: Result<Option<H>, E>, plan: Result<CreateRollbackDebts<H>, E>,
) -> bool {
    &&& (plan is Ok <==> home is Ok)
    &&& (plan matches Err(error) ==> home == Err(error))
    &&& (plan matches Ok(debts) ==> debts.activate_credential_guard == managed && home == Ok(debts.home))
}

pub open spec fn create_home_release_result<'a, H, P, C>(
    kind: MajorOpKind, released: bool, receipt: Option<CreateBoundHome<'a, H>>,
    reservation: Option<(P, Option<C>)>, result: CreateHomeRelease<'a, H, P, C>,
) -> bool {
    let missing_member = receipt matches Some(bound) && bound.member matches Some((None, _));
    let active_reservation = !released && receipt is None;
    &&& (result is None <==> released)
    &&& (result is Storage <==> (!released && receipt is Some && !missing_member))
    &&& (result matches CreateHomeRelease::Storage { receipt: saved, allocation, uid }
        ==> receipt matches Some(bound)
            && saved == bound.receipt
            && match bound.member {
                Some((Some(name), member_uid)) => allocation@ == name@ && uid@ == member_uid@,
                _ => allocation@ == bound.storage.0@ && uid@ == bound.storage.1@,
            })
    &&& (result is MissingMember <==> (!released && missing_member))
    &&& (result is Dispatched <==> (active_reservation && reservation is None && kind is ProvisionSandbox))
    &&& (result is Reservation <==> (active_reservation && reservation matches Some((_, None))))
    &&& (result matches CreateHomeRelease::Reservation(pool) ==> reservation == Some((pool, None)))
    &&& (result is RetainedCleanup <==> (active_reservation && reservation matches Some((_, Some(_)))))
    &&& (result matches CreateHomeRelease::RetainedCleanup(kept) ==> reservation matches Some((_, Some(original))) && kept == original)
}

}
