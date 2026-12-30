verus! {

pub open spec fn attachment_path_rule(agent: &str, upload: &str, name: &str, path: &String) -> bool {
    path@ == "/home/attachments/"@ + agent@ + "/"@ + upload@ + "/"@ + name@
}

} // verus!
