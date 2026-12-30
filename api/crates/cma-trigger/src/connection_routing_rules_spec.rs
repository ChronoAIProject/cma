verus! {

pub open spec fn subscription_route_result(service: &str, subscription: &str, result: bool) -> bool {
    result == (service@ == subscription@)
}

pub open spec fn connection_requirements_route_result(provider: bool, integration_count: usize, result: bool) -> bool {
    result == (integration_count > 0 ==> provider)
}

pub open spec fn connection_request_position_result(service: &str, requested: &[&str], result: Option<usize>) -> bool {
    match result {
        Some(index) => index < requested@.len()
            && requested@[index as int]@ == service@
            && (forall|i:int| 0 <= i < index ==> (#[trigger] requested@[i])@ != service@),
        None => forall|i:int| 0 <= i < requested@.len() ==> (#[trigger] requested@[i])@ != service@,
    }
}
}
