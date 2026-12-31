verus! {
    pub open spec fn title_set_at_rule(recorded: Option<&str>, created: &str, selected: &str) -> bool {
        &&& recorded.is_some() ==> selected@ == recorded.unwrap()@
        &&& recorded.is_none() ==> selected@ == created@
    }

    pub open spec fn title_stored_source_rule(stored: Option<&str>, result: Result<Source, ()>) -> bool {
        let value = match stored {
            Some(name) => Some(name@),
            None => None,
        };
        &&& (value.is_none() || value == Some("user"@)) ==> result == Ok(Source::User)
        &&& value == Some("generated"@) ==> result == Ok(Source::Generated)
        &&& value == Some("fallback"@) ==> result == Ok(Source::Fallback)
        &&& (value.is_some() && value != Some("user"@) && value != Some("generated"@)
            && value != Some("fallback"@)) ==> result is Err
    }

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

    pub open spec fn title_projection_rule(retained: Option<&str>, projected: TitleProjection, accepted: bool) -> bool {
        let agrees = match projected {
            TitleProjection::Missing => true,
            TitleProjection::Null => retained.is_none(),
            TitleProjection::Text(text) => retained.is_some() && retained.unwrap()@ == text@,
        };
        accepted <==> agrees
    }

    pub open spec fn stored_title_authority_rule(
        source: Source, attempted: bool, has_lease: bool, completed: Option<ClaimMode>, allowed: bool,
    ) -> bool {
        allowed <==> !has_lease && (
            source == Source::User && completed.is_none()
            || source != Source::User && attempted && completed.is_some()
                && (source == Source::Fallback || completed == Some(ClaimMode::Generate))
        )
    }

    pub open spec fn title_empty_metadata_rule(source: bool, set_at: bool, completed: bool, user_token: bool, allowed: bool) -> bool {
        allowed <==> !source && !set_at && !completed && !user_token
    }

    pub open spec fn title_user_token_rule<T>(
        source: Option<Source>, token: Option<T>, result: Result<Option<T>, ()>,
    ) -> bool {
        let user = source == Some(Source::User);
        let foreign = source.is_some() && !user && token.is_some();
        &&& user ==> result == Ok(token)
        &&& foreign ==> result == Err(())
        &&& !user && !foreign ==> result == Ok(None)
    }

    pub open spec fn title_attempted_lease_rule(lease: bool, attempted: bool, allowed: bool) -> bool {
        allowed <==> (lease ==> attempted)
    }
}
