use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn producer_bind_steps_rule(existing: bool, result: Seq<ProducerBindStep>) -> bool {
    &&& result.len() == 2
    &&& (result[0] is Keep) == existing
    &&& (result[0] is Insert) == !existing
    &&& result[1] is ReadBack
}

pub open spec fn producer_insert_outcome_rule<E>(error: E, duplicate: bool, result: Result<(), E>) -> bool {
    &&& (duplicate ==> result == Ok(()))
    &&& (!duplicate ==> result == Err(error))
}

pub open spec fn producer_readback_rule(
    stored: &ProducerRecord<'_>, destination: &str, result: Option<bool>,
) -> bool {
    &&& result.is_some() == (stored.version == 1 && stored.destination@ == destination@)
    &&& (result matches Some(forbidden) ==> forbidden == stored.forbidden)
}

}
