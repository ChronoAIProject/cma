use cma_runtime_wire::nonblank_text_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn exchange_reply_rule(requested: WireOperation, observed: Option<WireOperation>, result: bool) -> bool {
    result == (observed == Some(requested))
}

pub open spec fn mutation_origin_rule<T>(provenance: Option<(u64, T)>, authority: u64, result: MutationOrigin<T>) -> bool {
    match result {
        MutationOrigin::Missing => provenance is None,
        MutationOrigin::Invalid => provenance is Some
            && !(0 < provenance->Some_0.0 <= authority),
        MutationOrigin::Receiver(receiver) => provenance is Some && receiver == provenance->Some_0.1
            && 0 < provenance->Some_0.0 <= authority,
    }
}

pub open spec fn required_receiver_rule<T>(receiver: Option<T>, result: RequiredReceiver<T>) -> bool {
    match result {
        RequiredReceiver::Receiver(value) => receiver == Some(value),
        RequiredReceiver::Missing => receiver is None,
    }
}

pub open spec fn retained_target_rule<T>(
    expected: (&str, u64), observed: (&str, u64), home: Option<T>, result: RetainedTarget<T>,
) -> bool {
    let same = expected.0@ == observed.0@ && expected.1 == observed.1;
    match result {
        RetainedTarget::Changed => !same,
        RetainedTarget::NoHome => same && home is None,
        RetainedTarget::VerifyHome(selected) => same && home == Some(selected),
    }
}

pub open spec fn retained_home_rule(expected: &str, observed: &str, result: bool) -> bool {
    result == (expected@ == observed@)
}

pub open spec fn live_receiver_rule(
    expected: (&str, u64, &str, &str), observed: (&str, u64, &str, &str), result: bool,
) -> bool {
    result == (expected.0@ == observed.0@ && expected.1 == observed.1
        && expected.2@ == observed.2@ && expected.3@ == observed.3@)
}

pub open spec fn open_options_rule(
    requested_mode: bool, retained_mode: bool, slot: &str, working: &str, home: &str, result: OpenOptions,
) -> bool {
    let paths = working.spec_bytes().len() > 0 && working.spec_bytes()[0] == b'/'
        && home.spec_bytes().len() > 0 && home.spec_bytes()[0] == b'/';
    let fields = nonblank_text_rule(slot@, true) && paths;
    match result {
        OpenOptions::CredentialMode => requested_mode != retained_mode,
        OpenOptions::RequiredFields => requested_mode == retained_mode && !fields,
        OpenOptions::Accepted => requested_mode == retained_mode && fields,
    }
}

pub open spec fn mutation_receipt_rule(expected: (u64, &str), observed: (u64, &str), result: bool) -> bool {
    result == (expected.0 == observed.0 && expected.1@ == observed.1@)
}

pub open spec fn exchange_path_byte(value: u8) -> bool {
    (48 <= value <= 57) || (65 <= value <= 90) || (97 <= value <= 122)
        || value == 45 || value == 46 || value == 95
}

pub open spec fn exchange_path_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (1 <= bytes.len() <= 64 && bytes[0] != b'.'
        && forall |i: int| 0 <= i < bytes.len() ==> exchange_path_byte(#[trigger] bytes[i]))
}

}
