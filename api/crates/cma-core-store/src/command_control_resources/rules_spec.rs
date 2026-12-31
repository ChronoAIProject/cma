verus! {
    pub open spec fn control_snapshot_lookups<T>(target: Option<T>, result: Lookup<T>) -> bool {
        match result {
            Lookup::Resources => target.is_none(),
            Lookup::Targeted { target: selected, aliases } =>
                target == Some(selected) && aliases@[0]@ == "control"@ && aliases@[1]@ == "response"@,
        }
    }

    pub open spec fn control_required_row<T>(
        resource: Resource, observed: Option<(bool, T)>, result: Option<T>,
    ) -> bool {
        let exists = observed.is_some() && (resource is Agent || !observed.unwrap().0);
        result.is_some() == exists && (exists ==> result.unwrap() == observed.unwrap().1)
    }

    pub open spec fn control_command_row<T>(
        observed: Option<(bool, T)>, result: Result<Option<T>, IncompleteSnapshot>,
    ) -> bool {
        &&& result.is_ok() == observed.is_some()
        &&& observed.is_some() ==> result.unwrap().is_some() == !observed.unwrap().0
        &&& result.is_ok() && result.unwrap().is_some() ==> result.unwrap().unwrap() == observed.unwrap().1
    }
}
