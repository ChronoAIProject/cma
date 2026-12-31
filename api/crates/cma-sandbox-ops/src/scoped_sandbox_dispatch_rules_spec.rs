verus! {
pub open spec fn scoped_sandbox_route_rule(kind: MajorOpKind, route: ScopedSandboxRoute) -> bool {
    &&& (route is ColdCreate <==> kind is ProvisionSandbox)
    &&& (route is PreparedCreate <==> kind is ClaimPreparedSandbox)
    &&& (route is Pause <==> kind is PauseSandbox)
    &&& (route is Revive <==> kind is ReviveSandbox)
    &&& (route is ImageUpdate <==> kind is UpdateSandboxImage)
}

pub open spec fn original_quiescence_required_rule<T>(
    recovery: Option<Option<&T>>, required: bool,
) -> bool {
    required <==> recovery == Some(None)
}

pub open spec fn scoped_publication_receipt_rule<Cold, Prepared, Pause, Revive, Image>(
    kind: MajorOpKind,
    receipt: ScopedSandboxReceipt<Cold, Prepared, Pause, Revive, Image>,
    result: Option<ScopedSandboxReceipt<Cold, Prepared, Pause, Revive, Image>>,
) -> bool {
    let permitted = match receipt {
        ScopedSandboxReceipt::ColdCreate(_) => kind is ProvisionSandbox,
        ScopedSandboxReceipt::PreparedCreate(_) => kind is ClaimPreparedSandbox,
        ScopedSandboxReceipt::Pause(_) => kind is PauseSandbox,
        ScopedSandboxReceipt::Revive(_) => kind is ReviveSandbox,
        ScopedSandboxReceipt::ImageUpdate(_) => kind is UpdateSandboxImage,
    };
    &&& result.is_some() <==> permitted
    &&& result.is_some() ==> result == Some(receipt)
}

pub open spec fn scoped_rollback_receipt_rule<Create, Revive, Image>(
    kind: MajorOpKind,
    receipt: ScopedRollbackReceipt<Create, Revive, Image>,
    result: Option<ScopedRollbackReceipt<Create, Revive, Image>>,
) -> bool {
    let permitted = match receipt {
        ScopedRollbackReceipt::Create(_) => kind is ProvisionSandbox || kind is ClaimPreparedSandbox,
        ScopedRollbackReceipt::Pause => kind is PauseSandbox,
        ScopedRollbackReceipt::Revive(_) => kind is ReviveSandbox,
        ScopedRollbackReceipt::ImageUpdate(_) => kind is UpdateSandboxImage,
    };
    &&& result.is_some() <==> permitted
    &&& result.is_some() ==> result == Some(receipt)
}
}
