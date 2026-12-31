verus! {

pub open spec fn channel_prepare_rule<Key, Port>(
    key: Option<Key>, port: Option<Port>, result: ChannelPreparation<Key, Port>,
) -> bool {
    match result {
        ChannelPreparation::MissingProof => key is None,
        ChannelPreparation::Unavailable => key is Some && port is None,
        ChannelPreparation::Ready { key: offered, port: target } => {
            key == Some(offered) && port == Some(target)
        }
    }
}

pub open spec fn channel_requalifying_rule(attempt: ChannelAttempt, result: bool) -> bool {
    result <==> attempt is Requalification
}

pub open spec fn channel_requalified_rule<T>(
    attempt: ChannelAttempt, evidence: Option<T>, result: Option<T>,
) -> bool {
    (attempt is Original ==> result is None)
        && (attempt is Requalification ==> result == evidence)
}

pub open spec fn channel_first_reply_rule<T, E>(
    first: Result<T, ChannelFault<E>>, result: ChannelReply<T, E>,
) -> bool {
    let conflict = matches!(first, Err(ChannelFault::VersionConflict));
    match result {
        ChannelReply::Finish(outcome) => !conflict && outcome == first,
        ChannelReply::Requalify => conflict,
    }
}

pub open spec fn channel_finish_rule<T, E>(
    reply: Result<T, ChannelFault<E>>, result: Result<T, ChannelFault<E>>,
) -> bool {
    let conflict = matches!(reply, Err(ChannelFault::VersionConflict));
    (conflict ==> result == Err(ChannelFault::ProofUnavailable))
        && (!conflict ==> result == reply)
}

}
