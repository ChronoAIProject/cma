verus! {

pub open spec fn archive_original_bound_rule(
    stored: ArchiveBinding<'_>, wanted: ArchiveBinding<'_>, request_kept: bool, bound: bool,
) -> bool {
    bound == (stored.operation@ == wanted.operation@ && stored.plan@ == wanted.plan@
        && stored.source@ == wanted.source@ && stored.exclusion@ == wanted.exclusion@
        && stored.sandbox@ == wanted.sandbox@ && request_kept)
}

pub open spec fn archive_admission_unchanged_rule(
    expected: u64, revision: u64, admitted: &str, record: &str, unchanged: bool,
) -> bool {
    unchanged == (revision == expected + 1 && record@ == admitted@)
}

pub open spec fn archive_fence_held_rule(
    kind: MajorOpKind, phase: OpExecPhase, fence: u64, slot_released: Option<bool>, held: Option<u64>,
) -> bool {
    held == if kind is RetireSandbox && phase is Executing && fence > 0 && slot_released == Some(true) {
        Some(fence)
    } else {
        None
    }
}

pub open spec fn archive_source_owned_rule(stored: Option<&str>, sandbox: &str, same_owner: bool, owned: bool) -> bool {
    owned == (stored is Some && stored->0@ == sandbox@ && same_owner)
}

pub open spec fn archive_lease_continued_rule(
    held: bool, admitted: (&str, u64), current: (&str, u64), continued: bool,
) -> bool {
    continued == (held && admitted.0@ == current.0@ && admitted.1 == current.1)
}

pub open spec fn archive_intent_accepted_rule(intent: ArchiveIntent<'_>, accepted: bool) -> bool {
    accepted == (intent.status is Retiring && intent.to == Some(SandboxStatus::Retiring)
        && intent.revisions.0 == intent.revisions.1 && intent.homes.0@ == intent.homes.1@
        && intent.intents.0@ == intent.intents.1@ && intent.sandboxes.0@ == intent.sandboxes.1@)
}

pub open spec fn archive_release_window_rule<T>(qualified: T, expires: T, window: ArchiveReleaseWindow<T>) -> bool {
    &&& window.opened@ == "$lte"@ && window.from == qualified
    &&& window.open@ == "$lt"@ && window.until == expires
}

pub open spec fn archive_release_millis_rule(seconds: u64, millis: Option<i64>) -> bool {
    match millis {
        Some(millis) => millis == seconds * 1_000,
        None => seconds * 1_000 > i64::MAX,
    }
}

}
