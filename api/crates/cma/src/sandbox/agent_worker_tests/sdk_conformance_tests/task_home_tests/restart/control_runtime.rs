use super::*;

pub(super) fn assert_control_runtime(observed: &RuntimeIdentity, sandbox: &Sandbox) {
    let runtime = sandbox.runtime.as_ref().unwrap();
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .attachment()
        .unwrap();
    assert_eq!(observed.sandbox_id, sandbox.id.as_str());
    assert_eq!(observed.boot_id, runtime.boot_id.as_deref().unwrap());
    assert_eq!(observed.generation, runtime.provision_generation.unwrap());
    assert_eq!(observed.home_identity, home.identity().unwrap());
}
