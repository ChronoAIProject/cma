verus! {

pub open spec fn audit_subject_rule(reason: ErasureBlock, result: Option<&str>) -> bool {
    match reason {
        ErasureBlock::RetirementArchiveHold { sandbox_id }
        | ErasureBlock::SandboxRetirementFailed { sandbox_id }
        | ErasureBlock::HomeNotFinal { sandbox_id } => result.is_some() && result->Some_0@ == sandbox_id@,
        _ => result.is_none(),
    }
}

pub open spec fn audit_rewrite_rule(original: ErasureBlock, digest: String, stored: ErasureBlock) -> bool {
    match stored {
        ErasureBlock::RetirementArchiveHold { sandbox_id } => original is RetirementArchiveHold && sandbox_id == digest,
        ErasureBlock::SandboxRetirementFailed { sandbox_id } => original is SandboxRetirementFailed && sandbox_id == digest,
        ErasureBlock::HomeNotFinal { sandbox_id } => original is HomeNotFinal && sandbox_id == digest,
        _ => stored == original,
    }
}

}
