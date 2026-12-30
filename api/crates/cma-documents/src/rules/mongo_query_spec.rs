verus! {

pub open spec fn expired_source_result(after: Option<&str>, now: i64, limit: i64, result: ExpiredSource) -> bool {
    &&& result.kind@ == "source_commit"@
    &&& result.authority_version == 1
    &&& result.state@ == "delete_pending"@
    &&& result.through_millis == now
    &&& result.expiry_operator@ == "$lte"@
    &&& result.after@ == if after is Some { after->Some_0@ } else { "source_commit:"@ }
    &&& result.before@ == "source_commit;"@
    &&& result.after_operator@ == "$gt"@
    &&& result.before_operator@ == "$lt"@
    &&& result.ascending == 1
    &&& result.limit == limit
}

pub open spec fn accounting_scan_result(after: Option<&str>, result: AccountingScan) -> bool {
    &&& result.kind@ == "object"@
    &&& result.after@ == if after is Some { after->Some_0@ } else { "object:"@ }
    &&& result.before@ == "object;"@
    &&& result.after_operator@ == "$gt"@
    &&& result.before_operator@ == "$lt"@
    &&& result.ascending == 1
    &&& result.limit == 96
}

pub open spec fn namespace_install_result(binding: NamespaceBinding, result: NamespaceInstall) -> bool {
    &&& result.id@ == "activation"@
    &&& result.phase@ == "ready"@
    &&& result.activation@ == binding.activation@
    &&& result.inventory@ == binding.inventory@
    &&& result.namespace@ == binding.namespace@
    &&& !result.namespace_exists
    &&& result.enable_generations
}

pub open spec fn ready_binding_result(binding: SettlementBinding, write: BindingWrite, result: ReadyBinding) -> bool {
    &&& result.id@ == "activation"@
    &&& result.phase@ == "ready"@
    &&& result.activation@ == binding.activation@
    &&& result.inventory@ == binding.inventory@
    &&& result.namespace@ == binding.namespace@
    &&& result.bound_at_millis == binding.bound_at_millis
    &&& result.expected_generations == if write is Scan { Some(true) } else { None }
}

pub open spec fn serial_guard_result(expected: Option<i64>, result: SerialGuard) -> bool {
    &&& (result == SerialGuard::MissingOrInitial(0)) == (expected is None)
    &&& expected is Some ==> result == SerialGuard::Exact(expected->Some_0)
}

}
