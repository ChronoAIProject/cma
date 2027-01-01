//! Typed errors shared by native Sandbox provider effects.

#[derive(Debug)]
pub enum LifecycleError {
    Provider(kube::Error),
    Rejected(&'static str),
    Unavailable(&'static str),
    Wire(cma_runtime_wire::runtime_failure::WireValueError),
}
