use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn challenge_blank_prefix(text: Seq<char>, remaining: Seq<char>) -> bool {
    let offset = text.len() - remaining.len();
    &&& 0 <= offset <= text.len()
    &&& remaining =~= text.skip(offset)
    &&& forall|i: int| 0 <= i < offset ==> (#[trigger] text[i]).is_whitespace()
}

pub open spec fn desktop_challenge_request_rule(sandbox: &str, receiver: &str, runtime: &str, valid: bool) -> bool {
    valid <==> sandbox@ == receiver@ && runtime.spec_bytes().len() <= 512
        && (exists|i: int| 0 <= i < runtime@.len() && !(#[trigger] runtime@[i]).is_whitespace())
}

pub open spec fn desktop_confirmation_mode_rule<T>(previous: Option<T>, mode: DesktopConfirmationMode<T>) -> bool {
    &&& (mode is Fresh) <==> previous is None
    &&& mode matches DesktopConfirmationMode::Renewal(owner) ==> previous == Some(owner)
}

pub open spec fn desktop_takeover_rule(
    retained: Option<u64>, offered: DesktopSession<'_>, revision: u64, plan: DesktopTakeover,
) -> bool {
    let stale = retained matches Some(epoch) && epoch >= offered.epoch;
    &&& (plan is Stale) <==> stale
    &&& (plan is ClearDeadlineAndRefuse) <==> (!stale && revision == u64::MAX)
    &&& plan matches DesktopTakeover::Advance(next) ==> next == revision + 1
}

pub open spec fn desktop_takeover_write_rule(tasks_empty: bool, write: DesktopTakeoverWrite) -> bool {
    (write is TombstoneBeforeDrain) <==> !tasks_empty
}

}
