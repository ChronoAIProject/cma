use vstd::string::StringSliceAdditionalSpecFns;
verus! {

pub open spec fn origin_rule(origin: &EffectOrigin<'_>, stop: &StoppedRuntime<'_>, workspace: &str, result: bool) -> bool {
    result <==> {
        &&& origin.fence > 0
        &&& origin.sandbox@ == stop.sandbox@
        &&& origin.generation == stop.generation
        &&& origin.home@ == stop.home@
        &&& origin.boot@ == stop.boot@
        &&& crate::agent_control_lineage::rules::lineage_text_rule(origin.workspace, workspace, true)
    }
}

pub open spec fn reopened(
    effect: &RestartEffect<'_>, key: &str, agent: &str, conversation: &str, digest: Option<&str>,
) -> bool {
    &&& effect.key@ == key@ && effect.attachment_key@ == key@
    &&& effect.slot@ == agent@ && effect.attachment_slot@ == agent@
    &&& effect.conversation@ == conversation@
    &&& crate::agent_control_lineage::rules::lineage_text_rule(effect.resume, conversation, true)
    &&& crate::agent_control_lineage::rules::lineage_text_rule(digest, effect.payload, true)
}

#[verifier::prophetic]
pub open spec fn reopen_rule<F: FnOnce() -> bool>(
    effect: &RestartEffect<'_>, key: &str, agent: &str, conversation: &str, digest: Option<&str>, sealed: F, result: bool,
) -> bool {
    if reopened(effect, key, agent, conversation, digest) {
        sealed.ensures((), result)
    } else {
        !result
    }
}

#[verifier::prophetic]
pub open spec fn dispatch_rule<F: FnOnce() -> bool>(
    effect: &RestartEffect<'_>, lease: &LeaseObservation<'_>, agent: &EffectAgent<'_>, key: &str, digest: Option<&str>,
    sealed: F, result: bool,
) -> bool {
    let held = {
        &&& effect.operation@ == lease.id@
        &&& lease.origin <= effect.write_fence <= lease.fence
        &&& effect.origin.fence == lease.origin
        &&& effect.origin.sandbox@ == agent.sandbox@
        &&& crate::agent_control_lineage::rules::lineage_text_rule(effect.origin.workspace, agent.workspace, true)
        &&& effect.stream != Some(0u128)
        &&& agent.conversation is Some
    };
    if held {
        reopen_rule(effect, key, agent.id, agent.conversation->0, digest, sealed, result)
    } else {
        !result
    }
}

#[verifier::prophetic]
pub open spec fn settled_restart_rule<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    effect: &RestartEffect<'_>, finality: &EffectOrigin<'_>, stop: &StoppedRuntime<'_>, agent: &EffectAgent<'_>, key: &str,
    digest: Option<&str>, sealed: F, proved: G, result: Option<RelayEffect<'_>>,
) -> bool {
    let earlier = {
        &&& origin_rule(finality, stop, agent.workspace, true)
        &&& origin_rule(&effect.origin, stop, agent.workspace, true)
        &&& finality.fence == effect.origin.fence
        &&& effect.write_fence < stop.fence
        &&& effect.operation@.len() > 0
        &&& reopened(effect, key, agent.id, stop.conversation, digest)
    };
    match result {
        Some(relay) => {
            &&& earlier && sealed.ensures((), true) && proved.ensures((), true)
            &&& relay.key@ == effect.key@ && relay.request@ == effect.attachment_request@
        },
        None => !earlier || sealed.ensures((), false) || proved.ensures((), false),
    }
}

pub open spec fn first_open_rule(
    witness: &OpenWitness<'_>, stop: &StoppedRuntime<'_>, agent: &EffectAgent<'_>, place: &OpenPlace<'_>, key: &str,
    result: Option<RelayEffect<'_>>,
) -> bool {
    let proof = witness.proof;
    let opened = {
        &&& origin_rule(&witness.origin, stop, agent.workspace, true)
        &&& witness.operation@.len() > 0
        &&& crate::agent_control_lineage::rules::lineage_number_rule(witness.fence, witness.origin.fence, true)
        &&& crate::agent_control_lineage::rules::lineage_text_rule(witness.created, agent.created, true)
        &&& crate::agent_control_lineage::rules::lineage_text_rule(witness.request, proof.request, true)
        &&& witness.origin.fence <= proof.authority < stop.fence
        &&& proof.agent@ == agent.id@ && proof.key@ == key@
        &&& proof.conversation@ == stop.conversation@
        &&& proof.place.path@ == place.path@ && proof.place.branch@ == place.branch@ && proof.place.base@ == place.base@
        &&& crate::rules::lower_hex_rule(proof.request.spec_bytes(), true)
    };
    match result {
        Some(relay) => opened && relay.key@ == proof.key@ && relay.request@ == proof.request@,
        None => !opened,
    }
}

#[verifier::prophetic]
pub open spec fn last_relay_rule<D, R, F: FnOnce(D) -> R, G: FnOnce() -> R>(
    dispatch: Option<D>, restarted: F, opened: G, result: R,
) -> bool {
    match dispatch {
        Some(dispatch) => restarted.ensures((dispatch,), result),
        None => opened.ensures((), result),
    }
}

pub open spec fn nullable_field_rule<V>(stored: Option<V>, null: bool, result: Option<V>) -> bool {
    result == (if null { None } else { stored })
}

}
