verus! {

pub open spec fn revive_failure_text(class: SandboxReviveFailureClass) -> Seq<char> {
    match class {
        SandboxReviveFailureClass::RestoreFailed => "restore_failed"@,
        SandboxReviveFailureClass::ProvisioningFailed => "provisioning_failed"@,
        SandboxReviveFailureClass::RuntimeLost => "runtime_lost"@,
    }
}

pub open spec fn revive_failure_tag_rule(class: SandboxReviveFailureClass, tag: &str) -> bool {
    tag@ == revive_failure_text(class)
}

pub open spec fn revive_typed_failure_rule(
    class: SandboxReviveFailureClass, detail: Seq<char>, failure: TypedFailure,
) -> bool {
    failure.class@ == revive_failure_text(class) && failure.detail@ == detail
}

}
