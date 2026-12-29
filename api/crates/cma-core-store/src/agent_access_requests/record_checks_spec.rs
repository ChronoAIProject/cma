verus! {

pub open spec fn request_envelope_identity(
    envelope_id: Option<&str>, record_id: &str, matches: bool,
) -> bool {
    &&& (envelope_id.is_none() ==> !matches)
    &&& (envelope_id.is_some() ==> (matches <==> envelope_id.unwrap()@ == record_id@))
}

pub open spec fn connection_binding_identity(
    request_sandbox: &str,
    expected_revision: Option<u64>,
    connection_present: bool,
    binding: Option<(&str, u64)>,
    matches: bool,
) -> bool {
    &&& (binding.is_none() ==> matches)
    &&& (binding.is_some() ==> {
        let (sandbox, revision) = binding.unwrap();
        &&& (matches ==> connection_present)
        &&& (matches ==> sandbox@ == request_sandbox@)
        &&& (matches ==> expected_revision == Some(revision))
        &&& (connection_present && sandbox@ == request_sandbox@ && expected_revision == Some(revision)
            ==> matches)
    })
}


pub open spec fn runtime_custody_matches(
    phase: super::AgentAccessPhase,
    fence: Option<u64>,
    pause: bool,
    revive: bool,
    grant: bool,
    hot: Option<HotRuntimeEvidence>,
    valid: bool,
) -> bool {
    valid <==> {
        &&& (phase is Updating ==> hot.is_some())
        &&& (hot.is_none() && fence.is_some() ==> fence.unwrap() > 0 && revive)
        &&& (hot.is_some() ==> {
            let retained = hot.unwrap();
            &&& (phase is Updating || phase is Notifying || phase is Succeeded || phase is Failed)
            &&& (pause, revive, grant) == (false, false, true)
            &&& retained.next_authority != 0
            &&& retained.provision_generation.is_some()
            &&& retained.delivered_runtime_matches_or_absent
        })
    }
}

}
