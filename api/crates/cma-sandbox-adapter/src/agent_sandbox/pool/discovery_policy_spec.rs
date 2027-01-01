verus! {

pub open spec fn discovery_inventory_optional_rule<T, E>(observed: Result<T, E>, result: Option<T>) -> bool {
    result == match observed { Ok(value) => Some(value), Err(_) => None }
}

pub open spec fn bound_definition_route_rule<T, P>(
    template: Option<T>, pool: Option<P>, require_pool: bool, route: BoundDefinitionRoute<T, P>,
) -> bool {
    match route {
        BoundDefinitionRoute::Pair(t, p) => template == Some(t) && pool == Some(p),
        BoundDefinitionRoute::TemplateOnly(t) => template == Some(t) && pool is None && !require_pool,
        BoundDefinitionRoute::Absent { pool: missing_pool, template: missing_template } =>
            (template is None || (pool is None && require_pool))
                && missing_pool == pool.is_none() && missing_template == template.is_none(),
    }
}

pub open spec fn discovery_template_uid_rule(recorded: Option<&str>, result: Option<&str>) -> bool {
    result == if recorded.is_some() && recorded.unwrap()@.len() > 0 { recorded } else { None }
}

pub open spec fn cached_template_rule<T>(template: Option<T>, result: Result<T, ()>) -> bool {
    match template {
        Some(t) => result == Ok(t),
        None => result == Err(()),
    }
}

}
