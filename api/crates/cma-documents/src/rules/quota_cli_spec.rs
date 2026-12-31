use crate::rules::{activation_id_result, is_prefix};

verus! {

pub open spec fn quota_cli_requested_result(first: Option<&str>, result: bool) -> bool {
    result == (first is Some
        && is_prefix(vstd::utf8::encode_utf8(first->Some_0@), b"--document-quota-"@))
}

pub open spec fn quota_cli_plan_result(
    arguments: Seq<&str>,
    result: Result<QuotaCliPlan<'_>, &str>,
) -> bool {
    let status = arguments.len() == 1 && arguments[0]@ == "--document-quota-status"@;
    let prepare = arguments.len() == 2 && arguments[0]@ == "--document-quota-prepare"@
        && activation_id_result(vstd::utf8::encode_utf8(arguments[1]@), true);
    let bind = arguments.len() == 5 && arguments[0]@ == "--document-quota-bind-storage"@
        && arguments[4]@ == "--writers-drained"@;
    let install = arguments.len() == 3 && arguments[0]@ == "--document-quota-install"@
        && (arguments[2]@ == "--apply"@ || arguments[2]@ == "--dry-run"@);
    match result {
        Ok(plan) => {
            &&& plan.dry_run == (install && arguments[2]@ == "--dry-run"@)
            &&& match plan.action {
                QuotaCliAction::Status => status,
                QuotaCliAction::Prepare(activation) => prepare && activation@ == arguments[1]@,
                QuotaCliAction::Bind { activation, inventory, namespace } =>
                    bind && activation@ == arguments[1]@ && inventory@ == arguments[2]@
                        && namespace@ == arguments[3]@,
                QuotaCliAction::Install { path, apply } =>
                    install && path@ == arguments[1]@ && apply == (arguments[2]@ == "--apply"@),
            }
        },
        Err(reason) => !(status || prepare || bind || install)
            && reason@ == "unsupported document quota command; installation requires explicit --dry-run or --apply"@,
    }
}

pub open spec fn quota_cli_prohibited(scalar: char) -> bool {
    scalar.is_whitespace() || scalar == '/' || scalar == '\\' || scalar == '.'
        || scalar == '"' || scalar == '$' || scalar == '\0'
}

pub open spec fn quota_cli_name_has_prohibited(name: Seq<char>, end: int) -> bool {
    exists|index: int| 0 <= index < end && quota_cli_prohibited(#[trigger] name[index])
}

pub open spec fn quota_cli_name_characters(name: Seq<char>, remaining: Seq<char>, prohibited: bool) -> bool {
    let consumed = name.len() - remaining.len();
    &&& 0 <= consumed <= name.len()
    &&& remaining =~= name.skip(consumed)
    &&& prohibited == quota_cli_name_has_prohibited(name, consumed)
}

pub open spec fn quota_cli_database_result(name: &str, result: Result<(), &str>) -> bool {
    let bytes = vstd::utf8::encode_utf8(name@);
    let valid = 0 < bytes.len() <= 63 && !quota_cli_name_has_prohibited(name@, name@.len() as int);
    result == if valid { Ok(()) } else { Err("invalid database name") }
}

pub open spec fn quota_cli_has_collection(collections: Seq<String>, required: &str, end: int) -> bool {
    exists|index: int| 0 <= index < end && (#[trigger] collections[index])@ == required@
}

pub open spec fn quota_cli_collection_result(
    collections: Seq<String>, required: &str, result: Result<(), &str>,
) -> bool {
    result == if quota_cli_has_collection(collections, required, collections.len() as int) {
        Ok(())
    } else {
        Err("deploy compatible readers and initialize the quota collection first")
    }
}

}
