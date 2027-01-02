verus! {

pub open spec fn sandbox_forward_receipt_result<C, P, S, V, I>(
    kind: MajorOpKind,
    receipt: SandboxForwardReceipt<C, P, S, V, I>,
    result: Option<SandboxForwardReceipt<C, P, S, V, I>>,
) -> bool {
    let matching = match receipt {
        SandboxForwardReceipt::ColdCreate(_) => kind is ProvisionSandbox,
        SandboxForwardReceipt::PreparedCreate(_) => kind is ClaimPreparedSandbox,
        SandboxForwardReceipt::Pause(_) => kind is PauseSandbox,
        SandboxForwardReceipt::Revive(_) => kind is ReviveSandbox,
        SandboxForwardReceipt::ImageUpdate(_) => kind is UpdateSandboxImage,
    };
    &&& (result is Some <==> matching)
    &&& (matching ==> result == Some(receipt))
}

pub open spec fn sandbox_rollback_receipt_result<C, V, I>(
    kind: MajorOpKind,
    receipt: SandboxRollbackReceipt<C, V, I>,
    result: Option<SandboxRollbackReceipt<C, V, I>>,
) -> bool {
    let matching = match receipt {
        SandboxRollbackReceipt::Create(_) => kind is ProvisionSandbox || kind is ClaimPreparedSandbox,
        SandboxRollbackReceipt::Pause => kind is PauseSandbox,
        SandboxRollbackReceipt::Revive(_) => kind is ReviveSandbox,
        SandboxRollbackReceipt::ImageUpdate(_) => kind is UpdateSandboxImage,
    };
    &&& (result is Some <==> matching)
    &&& (matching ==> result == Some(receipt))
}

pub open spec fn sandbox_terminal_trace_result<E>(publication: &Result<Confirmed<()>, E>, result: Option<&str>) -> bool {
    &&& (result is Some <==> (publication matches Ok(Confirmed::Applied(()))))
    &&& (result is Some ==> result->Some_0 == "terminal_applied")
}

}
