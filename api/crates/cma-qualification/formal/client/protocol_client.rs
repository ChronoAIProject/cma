use cma_qualification::proof_rules::{admission::RevokeCase, protocol::*};
use vstd::prelude::*;

verus! {
    pub fn check_frames(bytes: usize) {
        let plan = frame_fits(bytes);
        assert(plan <==> bytes <= 2048); // checks frame_rule with protocol::check_frames in transport::build_and_plan_limits
        let plan_limit = frame_fits(2048);
        let plan_excess = frame_fits(2049);
        assert(plan_limit && !plan_excess);
    }

    pub fn check_requests(bytes: usize) {
        let request = request_fits(bytes);
        assert(request <==> bytes > 0 && bytes <= 2048); // checks request_rule with protocol::check_requests in transport::command_replay_and_sequence
        let boundary = request_fits(2048);
        let oversized = request_fits(2049);
        assert(boundary && !oversized);
    }

    pub fn check_store(mode: Mode) {
        let result = needs_store(mode);
        assert(result <==> mode == Mode::Renewal); // checks store_rule with protocol::check_store in transport::observation_selectors
        let renewal = needs_store(Mode::Renewal);
        let handoff = needs_store(Mode::Handoff);
        assert(renewal && !handoff);
    }

    pub fn check_binding(mode: Mode, coordinator: bool, store: bool) {
        let result = binding(mode, coordinator, store);
        assert(result == Binding::MissingCoordinator <==> !coordinator && mode != Mode::Control); // checks binding_rule with protocol::check_binding in transport::binding_refusal_order
        let allowed = binding(Mode::Renewal, true, true);
        let missing = binding(Mode::Renewal, false, false);
        let wrong = binding(Mode::Control, false, true);
        assert(allowed == Binding::Allowed && missing == Binding::MissingCoordinator && wrong == Binding::WrongStore);
    }

    pub fn check_revoke(mode: Mode, agent: [u8; 32], invalid: Option<[u8; 32]>) {
        let result = revoke_selectors(mode, agent, invalid);
        assert(result && mode == Mode::ReceiverRevoke ==> invalid.is_some() && !(invalid.unwrap()@ =~= agent@)); // checks selector_rule with protocol::check_revoke in transport::revoke_selector_boundaries
        let left: [u8; 32] = [1; 32];
        let right: [u8; 32] = [2; 32];
        assert(left@[0] == 1 && right@[0] == 2);
        let distinct = revoke_selectors(Mode::ReceiverRevoke, left, Some(right));
        let duplicate = revoke_selectors(Mode::ReceiverRevoke, left, Some(left));
        assert(distinct && !duplicate);
    }

    pub fn check_selection(mode: Mode, observation: Option<Selection>, owner: Option<[u8; 32]>) {
        let result = selection(mode, observation, owner);
        assert(result.is_ok() && mode == Mode::Handoff ==> observation == Some(Selection::Handoff) && owner.is_some()); // checks selection_rule with protocol::check_selection in transport::observation_selectors
        let digest: [u8; 32] = [0; 32];
        let accepted = selection(Mode::Handoff, Some(Selection::Handoff), Some(digest));
        let missing = selection(Mode::Handoff, None, None);
        assert(accepted == Ok(Some(Selection::Handoff)) && missing == Err(()));
    }

    pub fn check_index(case: RevokeCase) {
        let result = case.index();
        assert(result == (if case == RevokeCase::Stale { 0usize } else { 1usize })); // checks index_rule with protocol::check_index in transport::command_replay_and_sequence
        let stale = RevokeCase::Stale.index();
        let invalid = RevokeCase::Invalid.index();
        assert(stale == 0 && invalid == 1);
    }

    pub fn check_arguments(mode: Mode, request: &Request) {
        let result = valid_arguments(mode, request);
        assert(result && request.action == Action::InspectRevoke ==> mode == Mode::ReceiverRevoke && request.owner_digest.is_some() && request.revoke_case.is_some() && request.receiver_digest.is_none()); // checks arguments_rule with protocol::check_arguments in transport::command_replay_and_sequence
        let digest: [u8; 32] = [1; 32];
        let inspect = Request { sequence: 0, plan_digest: digest, action: Action::InspectRevoke, owner_digest: Some(digest), receiver_digest: None, revoke_case: Some(RevokeCase::Stale) };
        let revoke = valid_arguments(Mode::ReceiverRevoke, &inspect);
        let control = valid_arguments(Mode::Control, &inspect);
        assert(revoke && !control);
    }

    pub fn check_optional_digest(left: Option<[u8; 32]>, right: Option<[u8; 32]>) {
        let result = same_optional_digest(left, right);
        assert(result ==> left.is_some() == right.is_some()); // checks optional_digest_rule with protocol::check_optional_digest in transport::command_replay_and_sequence
        let digest: [u8; 32] = [1; 32];
        let accepted = same_optional_digest(Some(digest), Some(digest));
        let rejected = same_optional_digest(None, Some(digest));
        assert(accepted && !rejected);
    }

    pub fn check_replay(request: &Request, prior: &Request) {
        let result = same_command(request, prior);
        assert(result ==> request.action == prior.action); // checks replay_rule with protocol::check_replay in transport::command_replay_and_sequence
        let digest: [u8; 32] = [1; 32];
        let start = Request { sequence: 0, plan_digest: digest, action: Action::Wait, owner_digest: None, receiver_digest: None, revoke_case: None };
        let other = Request { sequence: 0, plan_digest: digest, action: Action::Release, owner_digest: None, receiver_digest: None, revoke_case: None };
        let replay = same_command(&start, &start);
        let changed = same_command(&start, &other);
        assert(replay && !changed);
    }

    pub fn check_command(request: &Request, plan: [u8; 32], count: usize) {
        let result = command(Mode::Control, plan, request, count, None);
        assert(result == Command::New ==> request.sequence as usize == count && count < 8); // checks command_rule with protocol::check_command in transport::command_replay_and_sequence
        let digest: [u8; 32] = [7; 32];
        let last = Request { sequence: 7, plan_digest: digest, action: Action::Wait, owner_digest: None, receiver_digest: None, revoke_case: None };
        let excess = Request { sequence: 8, plan_digest: digest, action: Action::Wait, owner_digest: None, receiver_digest: None, revoke_case: None };
        let accepted = command(Mode::Control, digest, &last, 7, None);
        let rejected = command(Mode::Control, digest, &excess, 8, None);
        assert(accepted == Command::New && rejected == Command::Sequence);
    }

    pub fn check_startup(args: &[&str]) {
        let result = startup_args(args);
        assert(result is Paths ==> args.len() == 4); // checks startup_rule with protocol::check_startup in transport::startup_is_explicit_and_renewal_is_lazy
        let normal = startup_args(&["--other"]);
        let missing = startup_args(&["--qualification-plan"]);
        let reversed = startup_args(&["--qualification-control-socket", "s", "--qualification-plan", "p"]);
        assert(normal is Other && missing is Usage);
        assert(reversed == StartupArgs::Paths("p", "s"));
    }

    pub fn check_private(uid: u32, owner: u32, mode: u32) {
        let result = private_file(uid, owner, mode);
        assert(result <==> owner == uid && mode % 64 == 0); // checks private_rule with protocol::check_private in transport::build_and_plan_limits
        let allowed = private_file(11, 11, 0o600);
        let group = private_file(11, 11, 0o640);
        let wrong_uid = private_file(11, 12, 0o600);
        assert(allowed && !group && !wrong_uid);
    }
}
