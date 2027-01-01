use cma_sandbox_adapter::home_port_rules::{
    HomePreparationPlan, HomePreparationStep, home_preparation_route, selected_home_route,
    native_finality_scope, home_scope_matches, home_scope_observed,
};
use vstd::prelude::*;

verus! {

pub fn check_home_preparation_route() {
    let existing = home_preparation_route(HomePreparationPlan::<u32,u32>::Existing(19), false);
    let create = home_preparation_route(HomePreparationPlan::<u32,u32>::Create(23), true);
    let withheld = home_preparation_route(HomePreparationPlan::<u32,u32>::Create(29), false);
    assert(existing == HomePreparationStep::Return(19u32) && create == HomePreparationStep::Poll(23u32) && withheld is Withhold); // checks home_preparation_route_rule with home_port_client::check_home_preparation_route in home_port::home_port_rules_keep_original_provider_and_scope
}

pub fn check_selected_home_route() {
    let local = selected_home_route(false, Some(19u32), Some(23u32));
    let hosted = selected_home_route(true, Some(19u32), Some(23u32));
    let absent = selected_home_route(true, Some(19u32), None);
    assert(local == Some(19u32) && hosted == Some(23u32) && absent.is_none()); // checks selected_home_route_rule with home_port_client::check_selected_home_route in home_port::home_port_rules_keep_original_provider_and_scope
}

pub fn check_native_finality_scope() {
    let present = native_finality_scope(true, Some(19u32));
    let absent = native_finality_scope(true, None::<u32>);
    let ordinary = native_finality_scope(false, Some(19u32));
    assert(present == Some(19u32) && absent.is_none() && ordinary.is_none()); // checks native_finality_scope_rule with home_port_client::check_native_finality_scope in home_port::home_port_rules_keep_original_provider_and_scope
}

pub fn check_home_scope_matches() {
    let matched = home_scope_matches(Some("original"), "original");
    let wrong = home_scope_matches(Some("original"), "foreign");
    let absent = home_scope_matches(None, "original");
    assert(matched && !wrong && !absent); // checks home_scope_matches_rule with home_port_client::check_home_scope_matches in home_port::home_port_rules_keep_original_provider_and_scope
}

pub fn check_home_scope_observed() {
    let accepted = home_scope_observed(Some(true));
    let refused = home_scope_observed(Some(false));
    let absent = home_scope_observed(None);
    assert(accepted && !refused && !absent); // checks home_scope_observed_rule with home_port_client::check_home_scope_observed in home_port::home_port_rules_keep_original_provider_and_scope
}

}
