verus! {
    pub open spec fn title_claim_identity_rule(
        stored: &ClaimIdentity, requested: &ClaimIdentity, result: bool,
    ) -> bool {
        result <==> (stored.holder@ == requested.holder@
            && stored.token@ == requested.token@
            && stored.mode == requested.mode
            && stored.acquired_ms == requested.acquired_ms
            && stored.expires_ms == requested.expires_ms)
    }

    pub open spec fn title_settlement_rule(
        existing: Option<Source>, mutation: Mutation, result: Settlement,
    ) -> bool {
        match mutation {
            Mutation::User => ((result == Settlement::Proceed && existing.is_none())
                || (result == Settlement::AlreadySet && existing.is_some())),
            Mutation::Automatic { effect, proposed, source, requested, completion, lease } => {
                let completed = completion.is_some()
                    && title_claim_identity_rule(&completion.unwrap(), &requested, true);
                let lease_matches = lease.is_some()
                    && title_claim_identity_rule(&lease.unwrap(), &requested, true);
                let mode = requested.mode;
                let publish = !completed && (existing.is_none() || existing == Some(Source::Fallback))
                    && lease_matches
                    && (mode == ClaimMode::FallbackOnly ==> source == Source::Fallback)
                    && match effect {
                        Effect::Legacy => true,
                        Effect::Ready => source == Source::Fallback,
                        Effect::Unresolved => source == Source::Fallback && mode == ClaimMode::FallbackOnly,
                        Effect::Accepted(accepted) => source == Source::Generated && accepted@ == proposed@,
                    };
                &&& (result == Settlement::Proceed <==> publish)
                &&& (result == Settlement::Automatic(true) <==> completed)
                &&& (result == Settlement::Automatic(false) <==> !completed && !publish)
            },
        }
    }
}
