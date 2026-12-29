#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delegated_routes_spec.rs");

/// The HTTP method and path components are those of the local composed API.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delegated_route_rule(parts@, read, post, update, delete, result)))]
pub fn delegated_route(parts: &[&str], read: bool, post: bool, update: bool, delete: bool) -> bool {
    if parts.len() < 4
        || !crate::response_rules::matches_text(Some(parts[0]), "")
        || parts[1] != "api"
    {
        return false;
    }
    let resource = parts[3];
    if parts[2] == "v2" {
        return match parts.len() {
            4 => resource == "responses" && post,
            5 => {
                (resource == "responses" || resource == "commands" || resource == "conversations")
                    && read
            }
            6 => {
                (resource == "conversations" && parts[5] == "items" && read)
                    || (resource == "agents" && parts[5] == "responses" && post)
            }
            8 => {
                resource == "agents"
                    && parts[5] == "responses"
                    && (parts[7] == "controls" || parts[7] == "queued-cancellation")
                    && (read || post)
            }
            _ => false,
        };
    }
    if parts[2] != "v1" {
        return false;
    }
    let retained_profile = resource == "agent-profiles"
        || resource == "workspace-profiles"
        || resource == "sandbox-profiles";
    let profile = retained_profile || resource == "event-worker-profiles";
    match parts.len() {
        4 => {
            (resource == "organizations" || resource == "agents") && read
                || (resource == "sandboxes" || profile) && (read || post)
        }
        5 => {
            (resource == "sandboxes" || resource == "workspaces" || resource == "agents")
                && (read || delete)
                || (resource == "sandbox-commands"
                    || resource == "worktrees"
                    || resource == "marketplace")
                    && read
                || profile && (read || update)
                || resource == "profile-authoring"
                    && (parts[4] == "bounds" || parts[4] == "services" || parts[4] == "skills")
                    && read
        }
        6 => {
            let action = parts[5];
            if resource == "sandboxes" {
                (action == "workspaces" && (read || post))
                    || ((action == "commands" || action == "pause" || action == "revive") && post)
                    || (action == "events" && read)
            } else if resource == "workspaces" {
                (action == "agents" && post) || (action == "worktrees" && read)
            } else if retained_profile {
                (action == "revisions" && (read || post)) || (action == "retire" && post)
            } else {
                resource == "marketplace" && read
            }
        }
        7 => {
            profile && parts[5] == "revisions" && read
                || resource == "marketplace" && parts[6] == "fork" && post
        }
        _ => false,
    }
}
