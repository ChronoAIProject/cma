verus! {

pub open spec fn erasure_preflight_billing_rule(
    checked: bool, no_sandboxes: bool, reads: BillingReads,
) -> bool {
    &&& (reads is Skip) == checked
    &&& (reads is Usage) == (!checked && no_sandboxes)
    &&& (reads is LinkedThenUsage) == (!checked && !no_sandboxes)
}

pub open spec fn erasure_sandbox_preflight_rule(
    prior_waiting: bool, archive: bool, remains: bool, unfinished: bool, next: SandboxPreflight,
) -> bool {
    match next {
        SandboxPreflight::ArchiveHold => archive,
        SandboxPreflight::PhysicalHold => !archive && remains,
        SandboxPreflight::InspectLease { waiting } => !archive && !remains && waiting == (prior_waiting || unfinished),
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


pub open spec fn erasure_preflight_progress_rule(
    waiting: bool, has_more: bool, missing_keys: Seq<String>, owner_settled: Option<bool>,
    progress: PreflightProgress,
) -> bool {
    let pending = waiting || missing_keys.len() != 0 || owner_settled == Some(false);
    &&& progress.waiting == pending
    &&& progress.has_more == (has_more || pending)
}

pub open spec fn erasure_pending_keys_rule(
    prior: Seq<String>, discovered: Seq<String>, retained: Seq<String>,
) -> bool {
    retained =~= prior + discovered
}

}
