//! Intake rules for a persisted native warm-pool definition.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("discovery_policy_spec.rs");

/// A parse or verification failure omits only the pool that produced it.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_inventory_optional_rule(observed, result)))]
pub fn discovery_inventory_optional<T, E>(observed: Result<T, E>) -> Option<T> {
    match observed {
        Ok(value) => Some(value),
        Err(_) => None,
    }
}

/// A retained Home may use its surviving template. Admission needs both definitions.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BoundDefinitionRoute<T, P> {
    Pair(T, P),
    TemplateOnly(T),
    Absent { pool: bool, template: bool },
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures bound_definition_route_rule(template, pool, require_pool, route)))]
pub fn bound_definition_route<T, P>(
    template: Option<T>,
    pool: Option<P>,
    require_pool: bool,
) -> BoundDefinitionRoute<T, P> {
    match (template, pool) {
        (Some(template), Some(pool)) => BoundDefinitionRoute::Pair(template, pool),
        (Some(template), None) if !require_pool => BoundDefinitionRoute::TemplateOnly(template),
        (template, pool) => BoundDefinitionRoute::Absent {
            pool: pool.is_none(),
            template: template.is_none(),
        },
    }
}

/// Only a nonempty recorded UID can reconstruct the expected missing template.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_template_uid_rule(recorded, result)))]
pub fn discovery_template_uid(recorded: Option<&str>) -> Option<&str> {
    match recorded {
        Some(uid) if !uid.is_empty() => Some(uid),
        _ => None,
    }
}

/// Cached verification must have the actual template, even when its pool survives.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cached_template_rule(template, result)))]
pub fn cached_template<T>(template: Option<T>) -> Result<T, ()> {
    match template {
        Some(template) => Ok(template),
        None => Err(()),
    }
}
