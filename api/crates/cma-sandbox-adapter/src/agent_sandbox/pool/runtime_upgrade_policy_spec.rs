verus! {

pub open spec fn runtime_upgrade_text(actual: Option<&str>, expected: &str) -> bool {
    match actual {
        Some(value) => value@ == expected@,
        None => false,
    }
}

pub open spec fn runtime_upgrade_readback_rule(
    observed: (Option<&str>, u64, Option<&str>, Option<&str>),
    retained: (&str, u64, &str, &str),
    result: bool,
) -> bool {
    result <==> runtime_upgrade_text(observed.0, retained.0)
        && runtime_upgrade_text(observed.2, retained.2)
        && (observed.1 > retained.1
            || observed.1 == retained.1 && runtime_upgrade_text(observed.3, retained.3))
}

pub open spec fn runtime_upgrade_journal_rule(
    version: u8,
    retained: Option<bool>,
    contract: &str,
    journal: Option<&str>,
    current_contract: &str,
) -> bool {
    match retained {
        None => true,
        Some(enabled) => match version {
            2 => contract@ == "3"@ && if enabled {
                runtime_upgrade_text(journal, "true")
            } else {
                runtime_upgrade_text(journal, "false")
            },
            3 => contract@ == current_contract@ && journal is None,
            _ => false,
        },
    }
}

pub open spec fn runtime_upgrade_request_check_rule(
    observed: (&str, u64, &str, Option<&str>),
    retained: (&str, u64, u8, Option<bool>),
    current_contract: &str,
    result: RuntimeUpgradeRequestCheck,
) -> bool {
    let allowed = observed.0@ == retained.0@
        && runtime_upgrade_journal_rule(retained.2, retained.3, observed.2, observed.3, current_contract);
    match result {
        RuntimeUpgradeRequestCheck::Refuse => !allowed || observed.1 < retained.1,
        RuntimeUpgradeRequestCheck::CompareOriginalRequest => allowed && observed.1 == retained.1,
        RuntimeUpgradeRequestCheck::AcceptLaterGeneration => allowed && observed.1 > retained.1,
    }
}

pub open spec fn runtime_upgrade_envelope_rule(
    version: u8,
    predecessor_version: Option<&str>,
    native_home: bool,
    result: bool,
) -> bool {
    result <==> native_home && match predecessor_version {
        None => version == 1,
        Some(predecessor) => (version == 2 || version == 3) && predecessor@.len() > 0,
    }
}

pub open spec fn runtime_upgrade_operation_size_rule(value: &[u8], result: bool) -> bool {
    result <==> 0 < value@.len() <= 128
}

pub open spec fn runtime_upgrade_lineage_rule(
    origin: (&str, &str),
    generation: (u64, u64, u64),
    request_digests: (bool, bool),
    previous: (Option<bool>, &str, &str),
    result: bool,
) -> bool {
    result <==> origin.0@ == origin.1@
        && generation.0 <= generation.1 < generation.2
        && request_digests.0 && request_digests.1
        && match previous.0 {
            None => previous.1@ == previous.2@,
            Some(valid) => valid,
        }
}

pub open spec fn runtime_upgrade_annotation_size_rule(value: &[u8], result: bool) -> bool {
    result <==> value@.len() <= 8192
}

pub open spec fn stopped_historical_request_rule(
    observed: (&str, &str, u64),
    retained: (&str, u64),
    result: bool,
) -> bool {
    result <==> observed.0@ == "3"@ && observed.1@ == retained.0@ && observed.2 >= retained.1
}

pub open spec fn stopped_historical_evidence_rule(
    observed: (&str, Option<&str>),
    retained: (&str, &str),
    result: bool,
) -> bool {
    result <==> match observed.1 {
        None => false,
        Some(digest) => observed.0@ == retained.0@ && digest@ == retained.1@,
    }
}

pub open spec fn retired_policy_candidate_rule(
    native_home: bool,
    static_network: bool,
    template_network: bool,
    result: bool,
) -> bool {
    result <==> native_home && !(template_network && !static_network)
}

}
