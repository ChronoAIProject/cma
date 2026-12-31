verus! {
    pub open spec fn frame_rule(length: usize) -> bool {
        length < 2049
    }

    pub open spec fn request_rule(length: usize) -> bool {
        1 <= length <= 2048
    }

    pub open spec fn store_rule(mode: Mode) -> bool {
        mode == Mode::Renewal
    }

    pub open spec fn binding_rule(mode: Mode, coordinator: bool, store: bool) -> Binding {
        if mode != Mode::Control && !coordinator {
            Binding::MissingCoordinator
        } else if (mode == Mode::Renewal) == store {
            Binding::Allowed
        } else {
            Binding::WrongStore
        }
    }

    pub open spec fn selector_rule(mode: Mode, agent: [u8; 32], invalid: Option<[u8; 32]>) -> bool {
        if mode == Mode::ReceiverRevoke {
            invalid.is_some() && !(invalid.unwrap()@ =~= agent@)
        } else {
            invalid.is_none()
        }
    }

    pub open spec fn selection_rule(
        mode: Mode, observation: Option<Selection>, owner: Option<[u8; 32]>,
    ) -> Result<Option<Selection>, ()> {
        let allowed = match observation {
            None => mode != Mode::Handoff && owner.is_none(),
            Some(Selection::Stop | Selection::Delete) =>
                (mode == Mode::Control && owner.is_none())
                || (mode == Mode::ControlWithOwner && owner.is_some()),
            Some(Selection::Renewal) => mode == Mode::Renewal && owner.is_some(),
            Some(Selection::Handoff) => mode == Mode::Handoff && owner.is_some(),
        };
        if allowed { Ok(observation) } else { Err(()) }
    }

    pub open spec fn index_rule(case: RevokeCase) -> usize {
        if case == RevokeCase::Invalid { 1 } else { 0 }
    }

    pub open spec fn arguments_rule(mode: Mode, request: &Request) -> bool {
        let has_owner = request.owner_digest.is_some();
        let has_receiver = request.receiver_digest.is_some();
        let has_case = request.revoke_case.is_some();
        let revoking = mode == Mode::ReceiverRevoke;
        if request.action == Action::Arm {
            has_case == revoking && has_receiver == revoking && (has_owner || !revoking)
        } else if request.action == Action::InspectRevoke {
            revoking && has_owner && has_case && !has_receiver
        } else {
            !has_owner && !has_receiver && !has_case
        }
    }

    pub open spec fn optional_digest_rule(left: Option<[u8; 32]>, right: Option<[u8; 32]>) -> bool {
        left.is_some() == right.is_some()
            && (left.is_none() || left.unwrap()@ =~= right.unwrap()@)
    }

    pub open spec fn replay_rule(request: &Request, previous: &Request) -> bool {
        request.sequence == previous.sequence
            && (request.plan_digest@ =~= previous.plan_digest@)
            && request.action == previous.action
            && optional_digest_rule(request.owner_digest, previous.owner_digest)
            && optional_digest_rule(request.receiver_digest, previous.receiver_digest)
            && request.revoke_case == previous.revoke_case
    }

    pub open spec fn command_rule(
        mode: Mode, plan: [u8; 32], request: &Request, history_len: usize, previous: Option<&Request>,
    ) -> Command {
        if request.plan_digest@ =~= plan@ && arguments_rule(mode, request) {
            match previous {
                Some(original) => if replay_rule(request, original) {
                    Command::Replay
                } else {
                    Command::Changed
                },
                None => if history_len == request.sequence && history_len < 8 {
                    Command::New
                } else {
                    Command::Sequence
                },
            }
        } else {
            Command::Mismatch
        }
    }

    pub open spec fn startup_rule<'a>(args: &[&'a str]) -> StartupArgs<'a> {
        let plan = "--qualification-plan"@;
        let socket = "--qualification-control-socket"@;
        if args.len() == 4 && args@[0]@ == plan && args@[2]@ == socket {
            StartupArgs::Paths(args@[1], args@[3])
        } else if args.len() == 4 && args@[2]@ == plan && args@[0]@ == socket {
            StartupArgs::Paths(args@[3], args@[1])
        } else if exists|i: int| 0 <= i < args.len()
            && (#[trigger] args@[i]@ == plan || args@[i]@ == socket) {
            StartupArgs::Usage
        } else {
            StartupArgs::Other
        }
    }

    pub open spec fn private_rule(expected_uid: u32, uid: u32, mode: u32) -> bool {
        uid == expected_uid && mode % 64 == 0
    }
}
