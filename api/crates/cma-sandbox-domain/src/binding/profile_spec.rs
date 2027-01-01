verus! {

pub open spec fn binding_default_affinity_rule(affinity: SessionAffinity, result: bool) -> bool {
    result <==> affinity is Conversation
}

pub open spec fn binding_queue_lifetime_rule(seconds: Option<u32>, result: bool) -> bool {
    !result <==> (seconds is Some && ((seconds->0) == 0 || (seconds->0) > 86400))
}

pub open spec fn binding_effective_queue_rule(seconds: Option<u32>, result: u32) -> bool {
    &&& seconds is Some ==> result == seconds->0
    &&& seconds is None ==> result == 300
}

pub open spec fn binding_configuration_digest_rule(
    configuration: Option<&str>, legacy: &str, result: &str,
) -> bool {
    &&& configuration is Some ==> result@ == (configuration->0)@
    &&& configuration is None ==> result@ == legacy@
}

}
