use cma_operation_runner::fenced_timeout::create_home_store_rules::{
    create_home_release, create_rollback_debts, CreateBoundHome, CreateHomeRelease,
    CreateRollbackDebts,
};
use cma_sandbox_domain::lease::MajorOpKind;
use vstd::prelude::*;

verus! {

pub fn check_create_rollback_debts(managed: bool, home: Result<Option<u64>, u8>) {
    let result = create_rollback_debts(managed, home);
    let separate = create_rollback_debts::<u64, u8>(true, Ok(None));
    let retained = create_rollback_debts::<u64, u8>(false, Ok(Some(41)));
    let refused = create_rollback_debts::<u64, u8>(true, Err(17));
    assert((result is Ok <==> home is Ok) && separate == Ok(CreateRollbackDebts { activate_credential_guard: true, home: None }) && retained == Ok(CreateRollbackDebts { activate_credential_guard: false, home: Some(41) }) && refused == Err(17)); // checks create_rollback_debts_result with create_home_store_client::check_create_rollback_debts in fenced_timeout::create_home_store::rollback_debt_retains_home_and_credential_custody_independently
}

pub fn check_create_home_release(
    kind: MajorOpKind, released: bool, receipt: Option<CreateBoundHome<'_, u64>>,
    reservation: Option<(u64, Option<u64>)>,
) {
    let ghost owed = kind is ProvisionSandbox && !released && receipt is None && reservation is None;
    let result = create_home_release(kind, released, receipt, reservation);
    let pending = create_home_release::<u64, u64, u64>(MajorOpKind::ProvisionSandbox, false, None, None);
    let refused = create_home_release::<u64, u64, u64>(MajorOpKind::ClaimPreparedSandbox, false, None, None);
    let native = create_home_release::<u64, u64, u64>(MajorOpKind::ClaimPreparedSandbox, false,
        Some(CreateBoundHome { receipt: 41, storage: ("ordinary", "storage-generation"), member: Some((Some("member"), "member-uid")) }),
        Some((54, Some(73))));
    let retained = create_home_release::<u64, u64, u64>(MajorOpKind::ClaimPreparedSandbox, false, None, Some((54, Some(73))));
    let ghost keep_native = native matches CreateHomeRelease::Storage { receipt, allocation, uid }
        && receipt == 41 && allocation@ == "member"@ && uid@ == "member-uid"@;
    assert((result is Dispatched <==> owed) && pending is Dispatched && refused is MissingAuthority && keep_native && (retained matches CreateHomeRelease::RetainedCleanup(cleanup) && cleanup == 73)); // checks create_home_release_result with create_home_store_client::check_create_home_release in fenced_timeout::create_home_store::rollback_retains_the_exact_home_debt_in_each_route
}

}
