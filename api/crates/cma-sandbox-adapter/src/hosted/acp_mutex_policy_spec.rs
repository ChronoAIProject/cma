verus! {

pub open spec fn mutex_backing_route_rule(admitted: bool, platform_bytes: Option<usize>, route: MutexBackingRoute) -> bool {
    match route {
        MutexBackingRoute::Legacy => !admitted,
        MutexBackingRoute::Unsupported => admitted && platform_bytes is None,
        MutexBackingRoute::Reserve(bytes) => admitted && platform_bytes == Some(bytes),
    }
}

pub open spec fn mutex_backing_initialize_rule(reserved: bool, initialize: bool) -> bool {
    initialize <==> reserved
}

}
