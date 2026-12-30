verus! {

pub open spec fn delegated_route_rule(
    path: Seq<&str>, read: bool, post: bool, update: bool, delete: bool, allowed: bool,
) -> bool {
    let depth = path.len();
    let root = path[3]@;
    let parent = path[4]@;
    let child = path[5]@;
    let form = path[7]@;
    let ordinary_profile = root == "agent-profiles"@ || root == "workspace-profiles"@ || root == "sandbox-profiles"@;
    let any_profile = ordinary_profile || root == "event-worker-profiles"@;
    let v1_read = {
        ||| depth == 4 && (root == "organizations"@ || root == "sandboxes"@ || root == "agents"@ || any_profile)
        ||| depth == 5 && (root == "sandboxes"@ || root == "sandbox-commands"@ || root == "workspaces"@
            || root == "worktrees"@ || root == "agents"@ || any_profile || root == "marketplace"@
            || root == "profile-authoring"@ && (parent == "bounds"@ || parent == "services"@ || parent == "skills"@))
        ||| depth == 6 && (root == "sandboxes"@ && (child == "workspaces"@ || child == "events"@)
            || root == "workspaces"@ && child == "worktrees"@
            || ordinary_profile && child == "revisions"@
            || root == "marketplace"@)
        ||| depth == 7 && any_profile && child == "revisions"@
    };
    let v1_post = {
        ||| depth == 4 && (root == "sandboxes"@ || any_profile)
        ||| depth == 6 && (root == "sandboxes"@ && (child == "workspaces"@ || child == "commands"@ || child == "pause"@ || child == "revive"@)
            || root == "workspaces"@ && child == "agents"@
            || ordinary_profile && (child == "revisions"@ || child == "retire"@))
        ||| depth == 7 && root == "marketplace"@ && path[6]@ == "fork"@
    };
    let v1_update = depth == 5 && any_profile;
    let v1_delete = depth == 5 && (root == "sandboxes"@ || root == "workspaces"@ || root == "agents"@);
    let v2_agent_control = depth == 8 && root == "agents"@ && child == "responses"@
        && (form == "controls"@ || form == "queued-cancellation"@);
    let v2_read = v2_agent_control
        || depth == 5 && (root == "responses"@ || root == "commands"@ || root == "conversations"@)
        || depth == 6 && root == "conversations"@ && child == "items"@;
    let v2_post = v2_agent_control
        || depth == 4 && root == "responses"@
        || depth == 6 && root == "agents"@ && child == "responses"@;
    let api = depth >= 4 && path[0]@ == ""@ && path[1]@ == "api"@;
    allowed == (api && (
        path[2]@ == "v1"@ && (read && v1_read || post && v1_post || update && v1_update || delete && v1_delete)
        || path[2]@ == "v2"@ && (read && v2_read || post && v2_post)
    ))
}

}
