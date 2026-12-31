verus! {

pub open spec fn startup_binding_route_rule(
    status: SandboxStatus,
    has_runtime: bool,
    operation: Option<MajorOpKind>,
    route: BindingRoute,
) -> bool {
    let resume = status is Reviving && !has_runtime;
    let admit = status is Paused;
    let retire = status is Failed || status is Retiring || status is Retired || !has_runtime;
    let image = status is Rotating && operation is Some && operation.unwrap() is UpdateSandboxImage;
    match route {
        BindingRoute::ResumeRevive => resume,
        BindingRoute::AdmitRevive => admit,
        BindingRoute::RetireHold => !resume && !admit && retire,
        BindingRoute::KeepImageHold => has_runtime && image,
        BindingRoute::Inspect => !resume && !admit && !retire && !image,
    }
}

}
