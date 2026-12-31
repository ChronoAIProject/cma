verus! {

pub open spec fn admitted_runtime_route_rule(owned: bool, handle: Seq<u8>, route: AdmittedRuntimeRoute) -> bool {
    let prefix = b"agent-sandbox:"@;
    let native = prefix.len() <= handle.len() &&
        forall|i: int| 0 <= i < prefix.len() ==> (#[trigger] handle[i]) == prefix[i];
    match route {
        AdmittedRuntimeRoute::ForeignOwnership => !owned,
        AdmittedRuntimeRoute::AgentSandbox => owned && native,
        AdmittedRuntimeRoute::OpenSandbox => owned && !native,
    }
}

}
