verus! {

pub open spec fn home_binding_step_rule<B>(
    observation: HomeBindingObservation<B>,
    result: HomeBindingStep<B>,
) -> bool {
    // Each observation admits only its immediate effect. In particular a missing
    // row never authorizes creation before both absence checks have run.
    &&& result is Unbound <==> observation == HomeBindingObservation::Configuration { bound: false }
    &&& result is ReadBinding <==> observation == HomeBindingObservation::Configuration { bound: true }
    &&& result is Reuse <==> (observation matches HomeBindingObservation::Binding(Some(_)))
    &&& result matches HomeBindingStep::Reuse(binding)
        ==> observation == HomeBindingObservation::Binding(Some(binding))
    &&& result is InspectInstallation <==> observation == HomeBindingObservation::Binding(None)
    &&& result is InspectDirectory <==> observation == HomeBindingObservation::Installation { present: false }
    &&& result is Create <==> observation == HomeBindingObservation::Directory { uninitialized: true }
    &&& result is Refuse <==> (
        observation == HomeBindingObservation::Installation { present: true }
        || observation == HomeBindingObservation::Directory { uninitialized: false }
    )
}

pub open spec fn initial_binding_matches_rule(
    observed: Option<(HomeBindingIdentity<'_>, bool)>,
    expected: HomeBindingIdentity<'_>,
    result: bool,
) -> bool {
    result <==> (observed matches Some((identity, restored)) && !restored
        && (identity.0, identity.1@, identity.2@, identity.3)
            == (expected.0, expected.1@, expected.2@, expected.3))
}

}
