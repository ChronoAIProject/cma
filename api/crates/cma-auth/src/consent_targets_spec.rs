verus! {

pub open spec fn target_action_rule(point: TargetPoint, result: TargetAction) -> bool {
    match point {
        TargetPoint::Install { authority, preflight, snapshots } => {
            &&& result is Skip <==> !authority
            &&& result == TargetAction::Install { public_choice: preflight && snapshots } <==> authority
        },
        TargetPoint::Select { review, target } => match target {
            Selection::Create { sandbox, workspace } => {
                &&& result == TargetAction::Inline { pin: review } <==> review || (!sandbox && !workspace)
                &&& result is ReadWorkspace <==> !review && workspace && !sandbox
                &&& result is ReadSandbox <==> !review && sandbox && !workspace
                &&& result is Skip <==> !review && sandbox && workspace
            },
            Selection::Profile => result is ReadProfile,
            Selection::Message => {
                &&& result is ReadAgent <==> !review
                &&& result is Skip <==> review
            },
        },
        TargetPoint::Profile { requested, row } => {
            let p = row.unwrap();
            let visible = row is Some && p.exact && !p.retired && (p.owned || p.public) && requested > 0;
            &&& result is ReadRevision <==> visible
            &&& result is Skip <==> !visible
        },
        TargetPoint::Revision { requested, row } => {
            let exact = row is Some && row.unwrap().0 && row.unwrap().1 == requested;
            &&& result is Credentials <==> exact
            &&& result is Skip <==> !exact
        },
        TargetPoint::Parent { row } => {
            let exact = row is Some && row.unwrap().0 && row.unwrap().1;
            &&& result is ReadSandbox <==> exact
            &&& result is Skip <==> !exact
        },
        TargetPoint::Sandbox { row } => {
            let s = row.unwrap();
            let visible = row is Some && s.exact && s.owned && s.managed && !s.retired;
            &&& result is Reaches <==> visible
            &&& result is Skip <==> !visible
        },
        TargetPoint::Resolved { review, target, found } => {
            let ambiguous = target matches Selection::Create { sandbox, workspace } && sandbox && workspace;
            &&& result is Review <==> found && review && !(target is Message)
            &&& result is AsIs <==> found && !review && target is Message
            &&& result is AppendDefaults <==> found && !review && !(target is Message) && !ambiguous
            &&& result is Skip <==> !found || (review && target is Message) || (!review && ambiguous)
        },
    }
}

pub open spec fn github_absent(services: &[&str]) -> bool {
    forall |k: int| 0 <= k < services.len() ==> (#[trigger] services@[k])@ != "api-github"@
}

pub open spec fn inline_scope_rule(step: InlineStep, result: ScopeChange) -> bool {
    match step {
        InlineStep::Permissions { provided } => {
            &&& result is Provided <==> provided
            &&& result is Default <==> !provided
        },
        InlineStep::Repository { public_choice, repository, operation, connection } => {
            &&& result is Public <==> public_choice && repository && !operation && !connection
            &&& result is Prompt <==> !public_choice || !repository || operation || connection
        },
        InlineStep::Validated { services, repository, public, message, operation } => {
            let absent = github_absent(services);
            let needed = repository && !public && (message || operation);
            &&& result is Append <==> needed && absent
            &&& result is Keep <==> !needed || !absent
        },
        InlineStep::Credentials { services, pin, connection } => {
            let absent = github_absent(services);
            match result {
                ScopeChange::Pin { index: i } => {
                    &&& pin && connection
                    &&& i < services.len()
                    &&& services@[i as int]@ == "api-github"@
                    &&& forall |k: int| 0 <= k < i ==> (#[trigger] services@[k])@ != "api-github"@
                },
                _ => result is Keep && (!pin || !connection || absent),
            }
        },
    }
}

pub open spec fn consent_target(service: &str, connection: Option<(&str, &str)>) -> Seq<char> {
    match connection {
        Some((name, id)) if name@ == service@ => id@,
        _ => service@,
    }
}

pub open spec fn key_scope_rule(
    revision: Option<(&[&str], Option<(&str, &str)>)>,
    initial: Option<(&str, &str)>,
    own: &[&str],
    grants: &[&str],
    result: KeyScope,
) -> bool {
    let chosen = result.connection;
    &&& result.revised <==> revision is Some
    &&& match revision {
        Some((names, selected)) => chosen == selected && result.services@ == names@,
        None => chosen == initial && result.services@ == own@ + grants@,
    }
    &&& result.retains_initial <==> initial is Some && chosen is Some
        && (initial->0).0@ == (chosen->0).0@ && (initial->0).1@ == (chosen->0).1@
    &&& result.consent.len() == result.services.len()
    &&& forall |i: int| 0 <= i < result.services.len() ==>
        (#[trigger] result.consent@[i])@ == consent_target(result.services@[i], chosen)
}

}
