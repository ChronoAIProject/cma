//! Which service scopes may be named for an owner or reviewed for a new key.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("consent_targets_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Selection {
    Create { sandbox: bool, workspace: bool },
    Profile,
    Message,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ProfileFacts {
    pub exact: bool,
    pub retired: bool,
    pub owned: bool,
    pub public: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SandboxFacts {
    pub exact: bool,
    pub retired: bool,
    pub owned: bool,
    pub managed: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum TargetPoint {
    Install {
        authority: bool,
        preflight: bool,
        snapshots: bool,
    },
    Select {
        review: bool,
        target: Selection,
    },
    Profile {
        requested: u32,
        row: Option<ProfileFacts>,
    },
    Revision {
        requested: u32,
        row: Option<(bool, u32)>,
    },
    Parent {
        row: Option<(bool, bool)>,
    },
    Sandbox {
        row: Option<SandboxFacts>,
    },
    Resolved {
        review: bool,
        target: Selection,
        found: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetAction {
    Skip,
    Install { public_choice: bool },
    Inline { pin: bool },
    ReadProfile,
    ReadRevision,
    ReadWorkspace,
    ReadAgent,
    ReadSandbox,
    Credentials,
    Reaches,
    AppendDefaults,
    AsIs,
    Review,
}

// Rule — Name only visible services, appending defaults except for messages. Review only resolved creation targets with the selected connection pinned.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures target_action_rule(point, result)
))]
pub fn target_action(point: TargetPoint) -> TargetAction {
    use TargetAction::*;
    match point {
        TargetPoint::Install {
            authority,
            preflight,
            snapshots,
        } => {
            if authority {
                Install {
                    public_choice: preflight && snapshots,
                }
            } else {
                Skip
            }
        }
        TargetPoint::Select { review, target } => match target {
            Selection::Create { sandbox, workspace } => {
                if review {
                    Inline { pin: true }
                } else if sandbox && workspace {
                    Skip
                } else if sandbox {
                    ReadSandbox
                } else if workspace {
                    ReadWorkspace
                } else {
                    Inline { pin: false }
                }
            }
            Selection::Profile => ReadProfile,
            Selection::Message if review => Skip,
            Selection::Message => ReadAgent,
        },
        TargetPoint::Profile { requested, row } => match row {
            Some(p) if p.exact && requested > 0 && !p.retired && (p.owned || p.public) => {
                ReadRevision
            }
            _ => Skip,
        },
        TargetPoint::Revision { requested, row } => match row {
            Some((true, revision)) if revision == requested => Credentials,
            _ => Skip,
        },
        TargetPoint::Parent {
            row: Some((true, true)),
        } => ReadSandbox,
        TargetPoint::Parent { .. } => Skip,
        TargetPoint::Sandbox { row } => match row {
            Some(s) if s.exact && s.owned && !s.retired && s.managed => Reaches,
            _ => Skip,
        },
        TargetPoint::Resolved {
            review,
            target,
            found,
        } => {
            if !found {
                return Skip;
            }
            match (review, target) {
                (true, Selection::Message) => Skip,
                (true, _) => Review,
                (false, Selection::Message) => AsIs,
                (
                    false,
                    Selection::Create {
                        sandbox: true,
                        workspace: true,
                    },
                ) => Skip,
                _ => AppendDefaults,
            }
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum InlineStep<'a> {
    Permissions {
        provided: bool,
    },
    Repository {
        public_choice: bool,
        repository: bool,
        operation: bool,
        connection: bool,
    },
    Validated {
        services: &'a [&'a str],
        repository: bool,
        public: bool,
        message: bool,
        operation: bool,
    },
    Credentials {
        services: &'a [&'a str],
        pin: bool,
        connection: bool,
    },
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ScopeChange {
    Provided,
    Default,
    Public,
    Prompt,
    Keep,
    Append,
    Pin { index: usize },
}

// Rule — Select the permission source. Add GitHub once to validated services for nonpublic repository work and pin only the first exact service in a selected grant.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures inline_scope_rule(step, result)
))]
pub fn inline_scope(step: InlineStep<'_>) -> ScopeChange {
    use ScopeChange::*;
    let (services, append) = match step {
        InlineStep::Permissions { provided } => return if provided { Provided } else { Default },
        InlineStep::Repository {
            public_choice,
            repository,
            operation,
            connection,
        } => {
            return if public_choice && repository && !operation && !connection {
                Public
            } else {
                Prompt
            };
        }
        InlineStep::Validated {
            services,
            repository,
            public,
            message,
            operation,
        } => {
            if public || !repository || (!message && !operation) {
                return Keep;
            }
            (services, true)
        }
        InlineStep::Credentials {
            services,
            pin,
            connection,
        } => {
            if !pin || !connection {
                return Keep;
            }
            (services, false)
        }
    };
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= services.len(),
            step is Validated || step is Credentials,
            step matches InlineStep::Validated { services: ids, repository, public, message, operation }
                ==> ids == services && append && repository && !public && (message || operation),
            step matches InlineStep::Credentials { services: ids, pin, connection }
                ==> ids == services && !append && pin && connection,
            forall |k: int| 0 <= k < i ==> (#[trigger] services@[k])@ != "api-github"@,
        decreases services.len() - i,
    ))]
    while i < services.len() {
        if services[i] == "api-github" {
            return if append { Keep } else { Pin { index: i } };
        }
        i += 1;
    }
    if append {
        Append
    } else {
        Keep
    }
}

/// The service name and its selected connection ID.
pub type KeyConnection<'a> = (&'a str, &'a str);

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct KeyScope<'a> {
    pub revised: bool,
    pub connection: Option<KeyConnection<'a>>,
    pub retains_initial: bool,
    /// Keep revision order. Otherwise these are the members of the sorted, distinct union.
    pub services: Vec<&'a str>,
    /// One consent target per service, before collecting the set.
    pub consent: Vec<&'a str>,
}

// Rule — A revision alone sets services and connection, even when empty or cleared. Otherwise use own services and grants with the initial connection. Retain repository authority only for the initial pair and substitute the connection ID for its exact service alone.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures key_scope_rule(revision, initial, own, grants, result)
))]
pub fn key_scope<'a>(
    revision: Option<(&[&'a str], Option<KeyConnection<'a>>)>,
    initial: Option<KeyConnection<'a>>,
    own: &[&'a str],
    grants: &[&'a str],
) -> KeyScope<'a> {
    let mut services = Vec::new();
    let connection = match revision {
        Some((names, selected)) => {
            services.extend_from_slice(names);
            #[cfg(verus_keep_ghost)]
            proof! { assert(services@ =~= names@); }
            selected
        }
        None => {
            services.extend_from_slice(own);
            services.extend_from_slice(grants);
            #[cfg(verus_keep_ghost)]
            proof! { assert(services@ =~= own@ + grants@); }
            initial
        }
    };
    let retains_initial = match (initial, connection) {
        (Some((service, id)), Some((name, selected))) => service == name && id == selected,
        _ => false,
    };
    let mut consent = Vec::new();
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= services.len(), consent.len() == i,
            forall |j: int| 0 <= j < i ==> (#[trigger] consent@[j])@
                == consent_target(services@[j], connection),
        decreases services.len() - i,
    ))]
    while i < services.len() {
        let service = services[i];
        consent.push(match connection {
            Some((name, id)) if name == service => id,
            _ => service,
        });
        i += 1;
    }
    KeyScope {
        revised: revision.is_some(),
        connection,
        retains_initial,
        services,
        consent,
    }
}
