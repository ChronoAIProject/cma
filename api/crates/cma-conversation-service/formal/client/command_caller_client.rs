use cma_conversation_service::agent_command_service::caller_rules::{
    first_end, known_caller, lookup_custody, observed_revision, offered_model, read_end, receipt_credential, rechecks_authority_last,
    same_interface, send_now_credential, submission_interface, Caller, Credential, Ends, Interface,
};
use vstd::prelude::*;

verus! {
    pub fn only_a_valid_subject_is_known(subject: &str) {
        let known = known_caller(true, Some(subject));
        let forged = known_caller(false, Some(subject));
        let unnamed = known_caller(true, None);
        assert(known && !forged && !unnamed); // checks known_caller_rule with command_caller_client::only_a_valid_subject_is_known in command_service_rules::only_a_valid_subject_is_known
    }

    pub fn a_delegated_client_stays_in_the_api() {
        let api = submission_interface(Caller::DelegatedApi, Interface::Api);
        let page = submission_interface(Caller::DelegatedApi, Interface::UserInterface);
        let person = submission_interface(Caller::Human, Interface::UserInterface);
        let client = submission_interface(Caller::Api, Interface::UserInterface);
        assert(api && !page && person && client); // checks submission_interface_rule with command_caller_client::a_delegated_client_stays_in_the_api in command_service_rules::a_delegated_client_stays_in_the_api
    }

    pub fn a_receipt_keeps_its_interface(saved: Interface, asked: Interface) {
        let own = same_interface(saved, saved);
        let pair = same_interface(saved, asked);
        let other = same_interface(Interface::Api, Interface::Channel);
        assert(own && !other && pair == (saved == asked)); // checks same_interface_rule with command_caller_client::a_receipt_keeps_its_interface in command_service_rules::a_receipt_keeps_its_interface
    }

    pub fn only_an_independent_credential_reads_receipts() {
        let independent = lookup_custody(Credential::Independent);
        let retained = lookup_custody(Credential::Retained);
        let read_only = lookup_custody(Credential::RequestBoundRead);
        assert(independent is Receipt && retained is Admission && read_only is Admission); // checks lookup_custody_rule with command_caller_client::only_an_independent_credential_reads_receipts in command_service_rules::only_an_independent_credential_reads_receipts
    }

    pub fn send_now_needs_an_own_credential() {
        let retained = send_now_credential(Credential::Retained);
        let independent = send_now_credential(Credential::Independent);
        let proxy = send_now_credential(Credential::IdentityProxy);
        let delegated = send_now_credential(Credential::Delegated);
        let binding = send_now_credential(Credential::Binding);
        let read_only = send_now_credential(Credential::RequestBoundRead);
        assert(retained && independent && proxy && !delegated && !binding && !read_only); // checks send_now_credential_rule with command_caller_client::send_now_needs_an_own_credential in command_service_rules::send_now_needs_an_own_credential
    }

    pub fn a_control_receipt_needs_its_own_credential() {
        let retained = receipt_credential(Credential::Retained);
        let delegated = receipt_credential(Credential::Delegated);
        let independent = receipt_credential(Credential::Independent);
        let binding = receipt_credential(Credential::Binding);
        let proxy = receipt_credential(Credential::IdentityProxy);
        let read_only = receipt_credential(Credential::RequestBoundRead);
        assert(retained && delegated && independent && !binding && !proxy && !read_only); // checks receipt_credential_rule with command_caller_client::a_control_receipt_needs_its_own_credential in command_service_rules::a_control_receipt_needs_its_own_credential
    }

    pub fn an_independent_credential_is_checked_last() {
        let independent = rechecks_authority_last(Credential::Independent);
        let retained = rechecks_authority_last(Credential::Retained);
        let delegated = rechecks_authority_last(Credential::Delegated);
        assert(independent && !retained && !delegated); // checks rechecks_authority_last_rule with command_caller_client::an_independent_credential_is_checked_last in command_service_rules::an_independent_credential_is_checked_last
    }

    pub fn an_ended_credential_wins_over_a_late_read() {
        let both = read_end(Some(0), 0);
        let late = read_end(Some(5), 0);
        let free = read_end(None, 0);
        let good = read_end(Some(5), 3);
        let open = read_end(None, 3);
        let ended = read_end(Some(0), 3);
        assert(both is Expired && ended is Expired && late is Late && free is Late && good is InTime && open is InTime); // checks read_end_rule with command_caller_client::an_ended_credential_wins_over_a_late_read in command_service_rules::an_ended_credential_wins_over_a_late_read
    }

    pub fn the_earlier_end_binds(distance: u128)
        requires distance > 0,
    {
        let open = first_end(Ends::Open);
        let left = first_end(Ends::Left);
        let right = first_end(Ends::Right);
        let same = first_end(Ends::Both { left_after_right: 0 });
        let later = first_end(Ends::Both { left_after_right: distance });
        assert(open is Open && left is Left && right is Right && same is Left && later is Right); // checks first_end_rule with command_caller_client::the_earlier_end_binds in command_service_rules::the_earlier_end_binds
    }

    pub fn revision_zero_is_never_observed(revision: u64) {
        let absent = observed_revision(None);
        let zero = observed_revision(Some(0));
        let given = observed_revision(Some(revision));
        assert(absent && !zero && given == (revision > 0)); // checks observed_revision_rule with command_caller_client::revision_zero_is_never_observed in command_service_rules::revision_zero_is_never_observed
    }

    pub fn another_model_is_refused(model: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let open = offered_model(None, Some(model));
        let same = offered_model(Some(model), Some(model));
        let other = offered_model(Some("a"), Some("b"));
        let missing = offered_model(Some(model), None);
        assert(open && same && !other && !missing); // checks offered_model_rule with command_caller_client::another_model_is_refused in command_service_rules::another_model_is_refused
    }
}
