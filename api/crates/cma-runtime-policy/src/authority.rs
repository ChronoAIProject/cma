//! Decisions over the policy authority observed by the guarded state adapters.

use crate::registry::key_slot;
use crate::rules::{InstallationSnapshot, INSTALLATION_SWITCH_COUNT};
use crate::{Freshness, InstallResult, RuntimeSwitchKey, Scope, SourceMode};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum Captured<V, L> {
    Values(V),
    Loaded(L),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures captured_values_rule(captured, result)))]
pub fn captured_values<V, L>(captured: &Captured<V, L>) -> Option<&V> {
    match captured {
        Captured::Values(values) => Some(values),
        Captured::Loaded(_) => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures captured_version_rule(captured, result)))]
pub fn captured_version<V, L>(captured: &Captured<V, L>) -> Option<&L> {
    match captured {
        Captured::Values(_) => None,
        Captured::Loaded(loaded) => Some(loaded),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_lookup_rule(key, result)))]
pub fn live_lookup(key: RuntimeSwitchKey) -> Option<RuntimeSwitchKey> {
    if key.active() {
        Some(key)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_installation_rule(cell, offered, result)))]
pub fn scoped_installation(cell: Scope, offered: Scope) -> bool {
    matches!(cell, Scope::AgentManager) == matches!(offered, Scope::AgentManager)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PolicyState<V, L> {
    Environment(V),
    Platform(Option<L>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InstallationTarget<'a, L> {
    Environment,
    First(InstallResult),
    Compare(&'a L),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures installation_target_rule(state, result)))]
pub fn installation_target<V, L>(state: &PolicyState<V, L>) -> InstallationTarget<'_, L> {
    match state {
        PolicyState::Environment(_) => InstallationTarget::Environment,
        PolicyState::Platform(None) => InstallationTarget::First(InstallResult::Installed),
        PolicyState::Platform(Some(loaded)) => InstallationTarget::Compare(loaded),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failure_target_rule(state, result)))]
pub fn failure_target<V, L>(state: &PolicyState<V, L>) -> Option<&L> {
    match state {
        PolicyState::Platform(Some(loaded)) => Some(loaded),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures projection_capture_rule(state, scope, result)))]
pub fn projection_capture<V, L>(state: &PolicyState<V, L>, scope: Scope) -> Option<&L> {
    if !crate::rules::projection_source(scope as isize) {
        return None;
    }
    match state {
        PolicyState::Platform(Some(loaded)) => Some(loaded),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum OperationCapture<'a, V, L> {
    Environment(&'a V),
    Cold,
    Loaded(&'a L),
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures operation_capture_rule(state, result)))]
pub fn operation_capture<V, L>(state: &PolicyState<V, L>) -> OperationCapture<'_, V, L> {
    match state {
        PolicyState::Environment(values) => OperationCapture::Environment(values),
        PolicyState::Platform(None) => OperationCapture::Cold,
        PolicyState::Platform(Some(loaded)) => OperationCapture::Loaded(loaded),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures live_version_rule(epoch, schema, registry, result)))]
pub fn live_version(epoch: u128, schema: u16, registry: u16) -> bool {
    crate::rules::compatible_version(epoch == 0, schema, registry, true, false)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures version_defaults_rule(offered, current, result)))]
pub fn version_defaults(offered: &str, current: &str) -> bool {
    offered == current || offered == RETIRED_CONTEXT_DEFAULTS
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const RETIRED_CONTEXT_DEFAULTS: &str =
    "e3e79156e34322e63373d6640440660acaf3983ee4d2af673582d6052c35b5b0";

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retired_defaults_rule(offered, result)))]
pub fn retired_defaults(offered: &str) -> bool {
    offered == RETIRED_CONTEXT_DEFAULTS
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures outbound_key_rule(index, result)))]
pub fn outbound_key(index: usize) -> Option<RuntimeSwitchKey> {
    if index == crate::rules::OUTBOUND_SWITCH {
        Some(RuntimeSwitchKey::OutboundMessages)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures environment_source_rule(source, result)))]
pub fn environment_source(source: SourceMode) -> bool {
    matches!(source, SourceMode::Environment)
}

#[cfg_attr(verus_keep_ghost, verus_spec(wire => ensures source_wire_rule(source, wire)))]
pub fn source_wire(source: SourceMode) -> (u32, &'static str) {
    match source {
        SourceMode::Environment => (0, "environment"),
        SourceMode::Platform => (1, "platform"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures installed_freshness_rule(stale, age, result)))]
pub fn installed_freshness(stale: bool, age: u128) -> Freshness {
    if crate::rules::is_stale(stale, age) {
        Freshness::Stale
    } else {
        Freshness::Fresh
    }
}

/// Return the active catalog in its original order for the requested scope.
#[cfg_attr(verus_keep_ghost, verus_spec(keys => ensures catalog_for_scope_rule(scope, keys@)))]
pub fn catalog_for_scope(scope: Scope) -> Vec<RuntimeSwitchKey> {
    let all = crate::registry::ACTIVE_CATALOG;
    let mut catalog = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= all.len(),
            all@ == crate::registry::active_catalog(),
            catalog@ == scoped_catalog(scope, all@.take(index as int)),
        decreases all.len() - index,
    ))]
    while index < all.len() {
        let key = all[index];
        if scope.includes(key) {
            catalog.push(key);
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = all@.take(index as int + 1);
            assert(prefix.drop_last() =~= all@.take(index as int));
            assert(prefix.last() == key);
            reveal_with_fuel(scoped_catalog, 2);
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(all@.take(index as int) =~= all@); }
    catalog
}

/// Return the original default of each key in the requested catalog.
#[cfg_attr(verus_keep_ghost, verus_spec(values => ensures catalog_defaults_rule(scope, values@)))]
pub fn catalog_defaults(scope: Scope) -> Vec<(RuntimeSwitchKey, bool)> {
    let keys = catalog_for_scope(scope);
    let mut values = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= keys.len(),
            catalog_for_scope_rule(scope, keys@),
            values@.len() == index,
            forall |i: int| 0 <= i < index ==>
                #[trigger] values@[i] == (keys@[i], crate::registry::key_default(keys@[i])),
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        let key = keys[index];
        values.push((key, key.spec().default));
        index += 1;
    }
    values
}

/// Construct the initial platform frame before installing its storage.
#[cfg_attr(verus_keep_ghost, verus_spec(frame => ensures initial_platform_rule(scope, &frame)))]
pub fn initial_platform<V, L>(
    scope: Scope,
) -> (Scope, Vec<(RuntimeSwitchKey, bool)>, PolicyState<V, L>) {
    (scope, catalog_defaults(scope), PolicyState::Platform(None))
}

/// Compare the original ordered map keys with the scope's catalog in declaration order.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures installed_key_set_rule(retained, offered@, scope, result),
))]
pub fn installed_key_set(retained: bool, offered: &[RuntimeSwitchKey], scope: Scope) -> bool {
    let catalog = catalog_for_scope(scope);
    let mut has_retry = false;
    let mut active = Vec::new();
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= offered.len(),
            has_retry == has_retired_key(offered@.take(i as int)),
            active@ == live_policy_keys(offered@.take(i as int)),
        decreases offered.len() - i,
    ))]
    while i < offered.len() {
        let key = offered[i];
        if key.active() {
            active.push(key);
        } else {
            has_retry = true;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = offered@.take(i as int + 1);
            assert(prefix.drop_last() =~= offered@.take(i as int));
            assert(prefix.last() == key);
            reveal_with_fuel(has_retired_key, 2);
            reveal_with_fuel(live_policy_keys, 2);
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(offered@.take(i as int) =~= offered@); }
    crate::rules::valid_key_set(retained, has_retry, equal_policy_keys(&active, &catalog))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures equal_policy_keys_rule(left@, right@, result)))]
pub fn equal_policy_keys(left: &[RuntimeSwitchKey], right: &[RuntimeSwitchKey]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= left.len(), left.len() == right.len(),
            forall |n: int| 0 <= n < i ==> #[trigger] left@[n] == right@[n],
        decreases left.len() - i,
    ))]
    while i < left.len() {
        if left[i] as isize != right[i] as isize {
            return false;
        }
        i += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(left@ =~= right@); }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct InstallationHeader<'a> {
    pub epoch: u128,
    pub revision: i64,
    pub document_schema_version: u16,
    pub registry_version: u16,
    pub defaults_hash: &'a str,
    pub scope: Scope,
    pub digest: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(view => ensures installation_view_rule(&header, entries@, &view)))]
pub fn installation_view<'a>(
    header: InstallationHeader<'a>,
    entries: &[(RuntimeSwitchKey, bool)],
) -> InstallationSnapshot<'a> {
    let mut values = [None; INSTALLATION_SWITCH_COUNT];
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= entries.len(),
            forall |slot: int| 0 <= slot < INSTALLATION_SWITCH_COUNT ==>
                #[trigger] values@[slot] == installed_slot(entries@, index as int, slot),
        decreases entries.len() - index,
    ))]
    while index < entries.len() {
        let (key, value) = entries[index];
        let slot = key_slot(key);
        values[slot] = Some(value);
        index += 1;
    }
    InstallationSnapshot {
        epoch: header.epoch,
        revision: header.revision,
        document_schema_version: header.document_schema_version,
        registry_version: header.registry_version,
        defaults_hash: header.defaults_hash,
        scope: header.scope,
        values,
        digest: header.digest,
    }
}
