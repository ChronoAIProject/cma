verus! {

pub open spec fn erasure_preflight_billing_rule(
    checked: bool, no_sandboxes: bool, reads: BillingReads,
) -> bool {
    &&& (reads is Skip) == checked
    &&& (reads is Usage) == (!checked && no_sandboxes)
    &&& (reads is LinkedThenUsage) == (!checked && !no_sandboxes)
}

pub open spec fn erasure_sandbox_preflight_rule(
    archive: bool, remains: bool, unfinished: bool, next: SandboxPreflight,
) -> bool {
    match next {
        SandboxPreflight::ArchiveHold => archive,
        SandboxPreflight::PhysicalHold => !archive && remains,
        SandboxPreflight::InspectLease { waiting } => !archive && !remains && waiting == unfinished,
    }
}

pub open spec fn erasure_legacy_credentials_rule(sealed: bool, next: LegacyCredentialProbe) -> bool {
    match next {
        LegacyCredentialProbe::Read => !sealed,
        LegacyCredentialProbe::Skip => sealed,
    }
}

pub open spec fn erasure_missing_legacy_key_rule(
    candidate: &str, retained: &[String], missing: bool,
) -> bool {
    missing <==> (forall |index: int| 0 <= index < retained@.len() ==> #[trigger] retained@[index]@ != candidate@)
}

pub open spec fn erasure_sandbox_filter_rule<C>(
    waiting: bool, claim: Option<C>, action: SandboxDeleteFilter<C>,
) -> bool {
    match action {
        SandboxDeleteFilter::Hold => waiting,
        SandboxDeleteFilter::RequireClaim(exact) => !waiting && claim == Some(exact),
        SandboxDeleteFilter::RequireUnclaimed => !waiting && claim is None,
    }
}

}
