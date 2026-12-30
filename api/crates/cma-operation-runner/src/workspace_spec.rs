pub use rules::fold_ascii;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

// The response must name the request's immutable identity and current write authority.
pub open spec fn same_attempt_result(expected: Attempt<'_>, observed: Attempt<'_>, result: bool) -> bool {
    result == (expected.operation_id@ == observed.operation_id@
        && expected.workspace_id@ == observed.workspace_id@
        && expected.name@ == observed.name@
        && expected.authority_fence == observed.authority_fence)
}

pub open spec fn hex_width(length: int, allow_short: bool) -> bool {
    length == 64 || (length == 40 && allow_short)
}

pub open spec fn hex_prefix(bytes: Seq<u8>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> (48 <= #[trigger] bytes[i] <= 57
        || 65 <= bytes[i] <= 70 || 97 <= bytes[i] <= 102)
}

pub open spec fn hex_result(text: &str, allow_short: bool, result: bool) -> bool {
    let bytes = text.spec_bytes();
    result == (hex_width(bytes.len() as int, allow_short) && hex_prefix(bytes, bytes.len() as int))
}

pub open spec fn folded_ascii(byte: u8) -> u8 {
    if 65 <= byte <= 90 { (byte as int + 32) as u8 } else { byte }
}

pub open spec fn ascii_prefix(a: Seq<u8>, b: Seq<u8>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> folded_ascii(#[trigger] a[i]) == folded_ascii(b[i])
}

pub open spec fn ascii_case_result(left: &str, right: &str, result: bool) -> bool {
    let a = left.spec_bytes();
    let b = right.spec_bytes();
    result == (a.len() == b.len() && ascii_prefix(a, b, a.len() as int))
}

// The connection and reference spelling carry no extra constraint. A
// syntactically valid commit reference is a pin, compared without ASCII case.
pub open spec fn source_result(source: Source<'_>, recorded: Option<&str>, result: bool) -> bool {
    let snapshot = source matches Source::Snapshot { reference }
        && recorded matches Some(commit)
        && hex_result(commit, true, true)
        && (match reference {
            Some(pin) => !hex_result(pin, true, true) || ascii_case_result(commit, pin, true),
            None => true,
        });
    let public_snapshot = source matches Source::PublicSnapshot { commit }
        && recorded matches Some(value) && value@ == commit@;
    let other = source is Other && recorded is None;
    result == (snapshot || public_snapshot || other)
}

pub open spec fn command_at(command: Command<'_>, index: int) -> bool {
    command.index as int == index && command.exit_code == 0
        && hex_result(command.stdout_sha256, false, true)
        && hex_result(command.stderr_sha256, false, true)
}

pub open spec fn commands_prefix(commands: Seq<Command<'_>>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> command_at(#[trigger] commands[i], i)
}

pub open spec fn commands_result(count: usize, commands: Seq<Command<'_>>, result: bool) -> bool {
    result == (count == commands.len() && commands_prefix(commands, commands.len() as int))
}

// Success binds both the wire plan and the claimed Workspace. A discard binds
// only the request because it attests to staging finality, with no checkout.
pub open spec fn completion_receipt(expected: Initialization<'_>, receipt: Receipt<'_>) -> bool {
    &&& same_attempt_result(expected.request, receipt.attempt, true)
    &&& receipt.attempt.workspace_id@ == expected.workspace_id@
    &&& receipt.attempt.name@ == expected.name@
    &&& receipt.path@ == expected.path@
    &&& hex_result(receipt.resolved_commit, true, true)
    &&& source_result(expected.source, receipt.source_commit, true)
    &&& commands_result(expected.command_count, receipt.commands@, true)
}

pub open spec fn initialization_result(expected: Initialization<'_>, reply: Reply<'_>, result: Outcome) -> bool {
    let stale = reply is Stale;
    let discard = reply matches Reply::Discard(proof) && same_attempt_result(expected.request, proof, true);
    let complete = reply matches Reply::Receipt(receipt) && completion_receipt(expected, receipt);
    &&& (result is Stale <==> stale)
    &&& (result is Discarded <==> discard)
    &&& (result is Complete <==> complete)
    &&& (result is InvalidReceipt <==> reply is Receipt && !complete)
    &&& (result is Unavailable <==> !stale && !discard && !(reply is Receipt))
}

pub open spec fn publication_result<W, E>(
    outcome: Outcome, constructed: Result<Option<W>, E>, result: Publication<W, E>,
) -> bool {
    let stale = outcome is Stale;
    let failed = constructed is Err;
    let discard = outcome is Discarded && failed;
    let ready = outcome is Complete && constructed matches Ok(Some(_));
    &&& (result is Conflict <==> stale)
    &&& (result is Discard <==> discard)
    &&& (result is Ready <==> ready)
    &&& (result is RetryUnavailable <==> failed && !stale && !discard)
    &&& (result is RetryInvalidReceipt <==> !failed && !stale && !ready)
    &&& (result matches Publication::Ready(workspace) ==> constructed == Ok(Some(workspace)))
    &&& (result matches Publication::Discard(error) ==> constructed == Err(error))
    &&& (result matches Publication::RetryUnavailable(error) ==> constructed == Err(error))
}

pub open spec fn construction_input_result<R, E>(
    outcome: Outcome, reply: Result<R, E>, result: Result<Option<R>, E>,
) -> bool {
    &&& (result is Err <==> reply is Err)
    &&& (result matches Err(error) ==> reply == Err(error))
    &&& (result matches Ok(Some(response)) ==> outcome is Complete && reply == Ok(response))
    &&& (result == Ok(None) <==> reply is Ok && !(outcome is Complete))
}

}
