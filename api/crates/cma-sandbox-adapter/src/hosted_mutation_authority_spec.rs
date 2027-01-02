use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn mutation_origin_rule<T>(provenance: Option<(u64, T)>, authority: u64, result: MutationOrigin<T>) -> bool {
    match result {
        MutationOrigin::Missing => provenance is None,
        MutationOrigin::Invalid => provenance is Some
            && !(0 < provenance->Some_0.0 <= authority),
        MutationOrigin::Receiver(receiver) => provenance is Some && receiver == provenance->Some_0.1
            && 0 < provenance->Some_0.0 <= authority,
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

pub open spec fn mutation_receipt_rule(expected: (u64, &str), observed: (u64, &str), result: bool) -> bool {
    result == (expected.0 == observed.0 && expected.1@ == observed.1@)
}

}
