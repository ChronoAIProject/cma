verus! {

pub open spec fn captured_values_rule<V, L>(capture: &Captured<V, L>, result: Option<&V>) -> bool {
    match result {
        Some(values) => capture matches Captured::Values(saved) && *values == *saved,
        None => capture is Loaded,
    }
}

pub open spec fn captured_version_rule<V, L>(capture: &Captured<V, L>, result: Option<&L>) -> bool {
    match result {
        None => capture is Values,
        Some(loaded) => capture matches Captured::Loaded(saved) && *loaded == *saved,
    }
}

pub open spec fn live_lookup_rule(key: RuntimeSwitchKey, result: Option<RuntimeSwitchKey>) -> bool {
    match result {
        Some(found) => found == key && !(key is RetiredContextRetry),
        None => key is RetiredContextRetry,
    }
}

pub open spec fn scoped_installation_rule(cell: Scope, offered: Scope, result: bool) -> bool {
    result <==> cell == offered
}

pub open spec fn installation_target_rule<V, L>(
    state: &PolicyState<V, L>, result: InstallationTarget<'_, L>,
) -> bool {
    match result {
        InstallationTarget::Environment => state is Environment,
        InstallationTarget::First(decision) => state matches PolicyState::Platform(None) &&
            decision is Installed,
        InstallationTarget::Compare(current) => state matches PolicyState::Platform(Some(loaded)) &&
            *current == *loaded,
    }
}

pub open spec fn failure_target_rule<V, L>(
    state: &PolicyState<V, L>, result: Option<&L>,
) -> bool {
    match result {
        None => state is Environment || state matches PolicyState::Platform(None),
        Some(retained) => state matches PolicyState::Platform(Some(loaded)) && *retained == *loaded,
    }
}

pub open spec fn projection_capture_rule<V, L>(
    state: &PolicyState<V, L>, scope: Scope, result: Option<&L>,
) -> bool {
    match result {
        Some(value) => scope is AgentManager &&
            (state matches PolicyState::Platform(Some(loaded)) && *value == *loaded),
        None => !(scope is AgentManager && state matches PolicyState::Platform(Some(_))),
    }
}

pub open spec fn operation_capture_rule<V, L>(
    state: &PolicyState<V, L>, result: OperationCapture<'_, V, L>,
) -> bool {
    match result {
        OperationCapture::Environment(values) =>
            state matches PolicyState::Environment(saved) && *values == *saved,
        OperationCapture::Cold => state matches PolicyState::Platform(None),
        OperationCapture::Loaded(loaded) =>
            state matches PolicyState::Platform(Some(saved)) && *loaded == *saved,
    }
}

pub open spec fn live_version_rule(epoch: u128, schema: u16, registry: u16, result: bool) -> bool {
    result <==> epoch != 0 && (schema, registry) == (1, 1)
}

pub open spec fn version_defaults_rule(offered: &str, current: &str, result: bool) -> bool {
    result <==> offered@ == current@ || retired_defaults_rule(offered, true)
}


pub open spec fn retired_defaults_rule(offered: &str, result: bool) -> bool {
    result <==> offered@ == "e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0"@
}

pub open spec fn outbound_key_rule(index: usize, result: Option<RuntimeSwitchKey>) -> bool {
    result == (if index == 11 { Some(RuntimeSwitchKey::OutboundMessages) } else { None })
}

pub open spec fn environment_source_rule(source: SourceMode, result: bool) -> bool {
    result <==> source is Environment
}

pub open spec fn source_wire_rule(source: SourceMode, wire: (u32, &'static str)) -> bool {
    if source is Environment {
        wire.0 == 0 && wire.1@ == "environment"@
    } else {
        wire.0 == 1 && wire.1@ == "platform"@
    }
}

pub open spec fn installed_freshness_rule(stale: bool, age: u128, result: Freshness) -> bool {
    result == if stale || age > 30_000_000_000 { Freshness::Stale } else { Freshness::Fresh }
}

pub open spec fn has_retired_key(keys: Seq<RuntimeSwitchKey>) -> bool
    decreases keys.len(),
{
    if keys.len() == 0 {
        false
    } else {
        keys.last() is RetiredContextRetry || has_retired_key(keys.drop_last())
    }
}

pub open spec fn live_policy_keys(keys: Seq<RuntimeSwitchKey>) -> Seq<RuntimeSwitchKey>
    decreases keys.len(),
{
    if keys.len() == 0 {
        Seq::empty()
    } else if keys.last() is RetiredContextRetry {
        live_policy_keys(keys.drop_last())
    } else {
        live_policy_keys(keys.drop_last()).push(keys.last())
    }
}

pub open spec fn scoped_catalog(scope: Scope, keys: Seq<RuntimeSwitchKey>) -> Seq<RuntimeSwitchKey>
    decreases keys.len(),
{
    if keys.len() == 0 {
        Seq::empty()
    } else if scope is AgentManager || crate::registry::key_owner(keys.last()) is EventGateway {
        scoped_catalog(scope, keys.drop_last()).push(keys.last())
    } else {
        scoped_catalog(scope, keys.drop_last())
    }
}

pub open spec fn installed_key_set_rule(
    retained: bool, offered: Seq<RuntimeSwitchKey>, scope: Scope, result: bool,
) -> bool {
    result <==> (retained == has_retired_key(offered)) &&
        live_policy_keys(offered) == scoped_catalog(scope, crate::registry::active_catalog())
}

pub open spec fn catalog_for_scope_rule(scope: Scope, keys: Seq<RuntimeSwitchKey>) -> bool {
    keys == scoped_catalog(scope, crate::registry::active_catalog())
}

pub open spec fn catalog_defaults_rule(scope: Scope, values: Seq<(RuntimeSwitchKey, bool)>) -> bool {
    let keys = scoped_catalog(scope, crate::registry::active_catalog());
    values.len() == keys.len() && forall |i: int| 0 <= i < keys.len() ==>
        #[trigger] values[i] == (keys[i], crate::registry::key_default(keys[i]))
}

pub open spec fn initial_platform_rule<V, L>(
    scope: Scope, frame: &(Scope, Vec<(RuntimeSwitchKey, bool)>, PolicyState<V, L>),
) -> bool {
    frame.0 == scope && catalog_defaults_rule(scope, frame.1@)
        && frame.2 == PolicyState::Platform(None)
}

pub open spec fn equal_policy_keys_rule(left: Seq<RuntimeSwitchKey>, right: Seq<RuntimeSwitchKey>, result: bool) -> bool {
    result <==> left == right
}

pub open spec fn installed_slot(entries: Seq<(RuntimeSwitchKey, bool)>, end: int, slot: int) -> Option<bool>
    decreases end,
{
    if end <= 0 {
        None
    } else if crate::registry::key_position(entries[end - 1].0) == slot {
        Some(entries[end - 1].1)
    } else {
        installed_slot(entries, end - 1, slot)
    }
}

pub open spec fn installation_view_rule(
    header: &InstallationHeader, entries: Seq<(RuntimeSwitchKey, bool)>, view: &InstallationSnapshot,
) -> bool {
    &&& view.epoch == header.epoch
    &&& view.revision == header.revision
    &&& view.document_schema_version == header.document_schema_version
    &&& view.registry_version == header.registry_version
    &&& view.defaults_hash == header.defaults_hash
    &&& view.scope == header.scope
    &&& view.digest == header.digest
    &&& forall |slot: int| 0 <= slot < INSTALLATION_SWITCH_COUNT ==>
        #[trigger] view.values@[slot] == installed_slot(entries, entries.len() as int, slot)
}

}
