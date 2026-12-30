verus! {
    pub open spec fn conversation_fences_rule(
        settings: Option<bool>, execution: Option<bool>, trigger: Option<bool>,
    ) -> bool {
        !(settings == Some(false) || execution == Some(false) || trigger == Some(false))
    }

    pub open spec fn conversation_commit_rule(
        current: bool, claimed: bool, dispatches_prompt: bool, can_start_prompt: Option<bool>,
        result: CommitAdmission,
    ) -> bool {
        &&& ((result == CommitAdmission::RefuseAuthorization) <==> !current)
        &&& ((result == CommitAdmission::RequireRenewal) <==>
            (current && claimed && dispatches_prompt && can_start_prompt == Some(false)))
    }

    pub open spec fn conversation_probe_rule<T>(
        execution: Option<T>, has_guard: bool, result: Option<T>,
    ) -> bool {
        match result {
            Some(target) => has_guard && execution == Some(target),
            None => execution.is_none() || !has_guard,
        }
    }

    pub open spec fn conversation_parent_rule<T>(
        guard: Option<&str>, snapshot: Option<(&str, T)>, result: ParentRead<T>,
    ) -> bool {
        let reusable = guard.is_some() && snapshot.is_some()
            && guard.unwrap()@ == snapshot.unwrap().0@;
        match result {
            ParentRead::Absent => guard.is_none(),
            ParentRead::Read(id) => guard.is_some() && !reusable && id@ == guard.unwrap()@,
            ParentRead::Reuse(parent) => reusable && parent == snapshot.unwrap().1,
        }
    }

    pub open spec fn conversation_parent_authority_rule<S, E>(
        settings: Option<S>, execution: Option<E>, has_claim: bool, has_trigger: bool,
        result: ParentAuthority<S, E>,
    ) -> bool {
        match result {
            ParentAuthority::Settings(fence) => settings == Some(fence),
            ParentAuthority::Execution(fence) => settings.is_none() && execution == Some(fence),
            ParentAuthority::PersonalOwner =>
                settings.is_none() && execution.is_none() && has_claim && !has_trigger,
            ParentAuthority::None =>
                settings.is_none() && execution.is_none() && (!has_claim || has_trigger),
        }
    }
}
