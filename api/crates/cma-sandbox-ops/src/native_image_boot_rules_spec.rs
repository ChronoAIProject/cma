verus! {
pub open spec fn image_boot_effect_rule(
    kind: MajorOpKind, phase: OpExecPhase, effect: Option<ImageUpdateEffect>,
) -> bool {
    &&& (effect == Some(ImageUpdateEffect::StartTarget) <==>
        kind is UpdateSandboxImage && phase is Executing)
    &&& (effect == Some(ImageUpdateEffect::StartAnchor) <==>
        kind is UpdateSandboxImage && phase is FencingRollback)
    &&& (effect is None <==> !(kind is UpdateSandboxImage))
}

pub open spec fn boot_funded_until_rule<Error>(
    funding: Result<Option<u64>, Error>, result: Result<Option<u64>, ImageUpdateRefusal>,
) -> bool {
    &&& (funding matches Ok(original) ==> result == Ok(original))
    &&& (result == Err(ImageUpdateRefusal::RetryAfterSeconds(1)) <==> funding is Err)
}
}
