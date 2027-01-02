use cma_auth::consent_targets::*;

#[test]
fn only_resolved_new_keys_reach_review() {
    use TargetAction::*;
    for authority in [false, true] {
        for preflight in [false, true] {
            for snapshots in [false, true] {
                let step = target_action(TargetPoint::Install {
                    authority,
                    preflight,
                    snapshots,
                });
                assert_eq!(
                    step,
                    if authority {
                        Install {
                            public_choice: preflight && snapshots,
                        }
                    } else {
                        Skip
                    }
                );
            }
        }
    }
    for (target, start, end, check) in [
        (
            Selection::Create {
                sandbox: true,
                workspace: true,
            },
            Skip,
            Skip,
            Inline { pin: true },
        ),
        (
            Selection::Create {
                sandbox: false,
                workspace: false,
            },
            Inline { pin: false },
            AppendDefaults,
            Inline { pin: true },
        ),
        (
            Selection::Create {
                sandbox: false,
                workspace: true,
            },
            ReadWorkspace,
            AppendDefaults,
            Inline { pin: true },
        ),
        (
            Selection::Create {
                sandbox: true,
                workspace: false,
            },
            ReadSandbox,
            AppendDefaults,
            Inline { pin: true },
        ),
        (Selection::Message, ReadAgent, AsIs, Skip),
        (Selection::Profile, ReadProfile, AppendDefaults, ReadProfile),
    ] {
        for review in [false, true] {
            let first = target_action(TargetPoint::Select { review, target });
            assert_eq!(first, if review { check } else { start });
            assert_eq!(
                target_action(TargetPoint::Resolved {
                    review,
                    target,
                    found: false
                }),
                Skip
            );
            let last = target_action(TargetPoint::Resolved {
                review,
                target,
                found: true,
            });
            assert_eq!(
                last,
                if !review {
                    end
                } else if check == Skip {
                    Skip
                } else {
                    Review
                }
            );
        }
    }
}

#[test]
fn the_resource_and_each_parent_must_be_visible() {
    use TargetAction::*;
    for exact in [true, false] {
        for owned in [true, false] {
            let path = target_action(TargetPoint::Parent {
                row: Some((exact, owned)),
            });
            assert_eq!(path, if exact && owned { ReadSandbox } else { Skip });
            for retired in [true, false] {
                for public in [true, false] {
                    let profile = ProfileFacts {
                        exact,
                        owned,
                        retired,
                        public,
                    };
                    for requested in [0, 1, u32::MAX] {
                        let step = target_action(TargetPoint::Profile {
                            requested,
                            row: Some(profile),
                        });
                        assert_eq!(
                            step,
                            if requested != 0 && exact && !retired && (owned || public) {
                                ReadRevision
                            } else {
                                Skip
                            }
                        );
                        let step = target_action(TargetPoint::Revision {
                            requested,
                            row: Some((exact, 1)),
                        });
                        assert_eq!(
                            step,
                            if exact && requested == 1 {
                                Credentials
                            } else {
                                Skip
                            }
                        );
                    }
                    let sandbox = SandboxFacts {
                        exact,
                        owned,
                        retired,
                        managed: public,
                    };
                    let step = target_action(TargetPoint::Sandbox { row: Some(sandbox) });
                    assert_eq!(
                        step,
                        if exact && owned && !retired && sandbox.managed {
                            Reaches
                        } else {
                            Skip
                        }
                    );
                }
            }
        }
    }
    for point in [
        TargetPoint::Parent { row: None },
        TargetPoint::Sandbox { row: None },
        TargetPoint::Profile {
            requested: 1,
            row: None,
        },
        TargetPoint::Revision {
            requested: 1,
            row: None,
        },
    ] {
        assert_eq!(target_action(point), Skip);
    }
}

#[test]
fn only_the_first_exact_github_service_is_pinned() {
    use ScopeChange::*;
    let ids = ["api-github-extra", "api-github", "api-github"];
    for provided in [false, true] {
        assert_eq!(
            inline_scope(InlineStep::Permissions { provided }),
            if provided { Provided } else { Default }
        );
    }
    for public_choice in [false, true] {
        for repository in [false, true] {
            for operation in [false, true] {
                for connection in [false, true] {
                    let step = inline_scope(InlineStep::Repository {
                        public_choice,
                        repository,
                        operation,
                        connection,
                    });
                    assert_eq!(
                        step,
                        if public_choice && repository && !operation && !connection {
                            Public
                        } else {
                            Prompt
                        }
                    );
                    for pin in [false, true] {
                        let step = inline_scope(InlineStep::Credentials {
                            services: &ids,
                            pin,
                            connection,
                        });
                        assert_eq!(
                            step,
                            if pin && connection {
                                Pin { index: 1 }
                            } else {
                                Keep
                            }
                        );
                    }
                }
                for message in [false, true] {
                    for services in [&ids[..1], &ids[..]] {
                        let step = inline_scope(InlineStep::Validated {
                            services,
                            public: public_choice,
                            repository,
                            message,
                            operation,
                        });
                        let need = !public_choice
                            && repository
                            && (operation || message)
                            && services.len() == 1;
                        assert_eq!(step, if need { Append } else { Keep });
                    }
                }
            }
        }
    }
    assert_eq!(
        inline_scope(InlineStep::Credentials {
            services: &ids[..1],
            pin: true,
            connection: true
        }),
        Keep
    );
}
