use crate::byte_sink::{be_u64, framed_u64, tagged_u64};
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn agent_slot_text(slot: &AgentSlot, text: &str) -> bool {
    text@ == slot.0@
}

pub open spec fn reasoning_label(value: ReasoningEffort) -> Seq<u8> {
    match value {
        ReasoningEffort::Minimal => "minimal".spec_bytes(),
        ReasoningEffort::Low => "low".spec_bytes(),
        ReasoningEffort::Medium => "medium".spec_bytes(),
        ReasoningEffort::High => "high".spec_bytes(),
        ReasoningEffort::XHigh => "xhigh".spec_bytes(),
    }
}

pub open spec fn reasoning_label_rule(effort: ReasoningEffort, result: &str) -> bool {
    result.spec_bytes() == reasoning_label(effort)
}

pub open spec fn string_bytes(value: &String) -> Seq<u8> {
    encode_utf8(value@)
}

pub open spec fn optional_text(value: &Option<String>) -> Seq<u8> {
    tagged_u64(match value {
        Some(text) => Some(string_bytes(text)),
        None => None,
    })
}

pub open spec fn runtime_options_bytes(options: &RuntimeOptions) -> Seq<u8> {
    let permission = match options.permission {
        PermissionLevel::Guarded => "guarded",
        PermissionLevel::Autonomous => "autonomous",
    };
    let retained = optional_text(&options.model)
        + framed_u64(reasoning_label(options.reasoning_effort))
        + framed_u64(permission.spec_bytes())
        + seq![if options.own_credential { 1u8 } else { 0u8 }]
        + framed_u64(string_bytes(&options.working_directory))
        + framed_u64(string_bytes(&options.home_directory))
        + framed_u64(string_bytes(&options.slot.0));
    retained + (if options.isolated_agent {
        framed_u64("isolated-agent-v1".spec_bytes())
    } else {
        seq![]
    })
}

pub open spec fn options_field_rule(before: Seq<u8>, after: Seq<u8>, options: &RuntimeOptions) -> bool {
    after =~= before + runtime_options_bytes(options)
}

pub open spec fn agent_open_bytes_rule(before: Seq<u8>, after: Seq<u8>, request: &AgentOpenRequest) -> bool {
    after =~= before + "chrono.agent.open.request.v1\0".spec_bytes()
        + runtime_options_bytes(&request.options) + optional_text(&request.resume_conversation)
}

pub open spec fn agent_close_bytes_rule(before: Seq<u8>, after: Seq<u8>, request: &AgentCloseRequest) -> bool {
    after =~= before + "chrono.agent.close.request.v1\0".spec_bytes()
        + framed_u64(string_bytes(&request.agent_id.0))
}

pub open spec fn agent_remove_bytes_rule(before: Seq<u8>, after: Seq<u8>, request: &AgentHomeRemoveRequest) -> bool {
    after =~= before + "chrono.agent.home.remove.request.v1\0".spec_bytes()
        + framed_u64(string_bytes(&request.agent_id.0))
}

pub open spec fn unnamed_skills(skills: Seq<AgentSkill>) -> Seq<u8>
    decreases skills.len(),
{
    if skills.len() == 0 {
        seq![]
    } else {
        let skill = skills.last();
        unnamed_skills(skills.drop_last()) + framed_u64(string_bytes(&skill.id))
            + optional_text(&skill.version) + framed_u64(string_bytes(&skill.archive_sha256))
    }
}

pub open spec fn skill_names(skills: Seq<AgentSkill>) -> Seq<u8>
    decreases skills.len(),
{
    if skills.len() == 0 {
        seq![]
    } else {
        skill_names(skills.drop_last()) + optional_text(&skills.last().name)
    }
}

pub open spec fn skills_bytes(skills: Seq<AgentSkill>) -> Seq<u8> {
    let names = exists |i: int| 0 <= i < skills.len() && #[trigger] skills[i].name.is_some();
    be_u64(skills.len() as u64) + unnamed_skills(skills) + if names {
        framed_u64("skill-names-v1".spec_bytes()) + be_u64(skills.len() as u64) + skill_names(skills)
    } else {
        seq![]
    }
}

pub open spec fn skills_field_rule(before: Seq<u8>, after: Seq<u8>, skills: Seq<AgentSkill>) -> bool {
    after =~= before + skills_bytes(skills)
}

pub open spec fn agent_home_bytes_rule(before: Seq<u8>, after: Seq<u8>, request: &AgentHomeRequest) -> bool {
    after =~= before + "chrono.agent.home.request.v1\0".spec_bytes() + runtime_options_bytes(&request.options)
        + framed_u64(string_bytes(&request.system_prompt)) + skills_bytes(request.skills@)
}

pub open spec fn file_entries(files: Seq<HomeFile>) -> Seq<u8>
    decreases files.len(),
{
    if files.len() == 0 {
        seq![]
    } else {
        file_entries(files.drop_last()) + framed_u64(string_bytes(&files.last().path))
            + framed_u64(files.last().bytes@)
    }
}

pub open spec fn link_entries(links: Seq<HomeSymlink>) -> Seq<u8>
    decreases links.len(),
{
    if links.len() == 0 {
        seq![]
    } else {
        link_entries(links.drop_last()) + framed_u64(string_bytes(&links.last().path))
            + framed_u64(string_bytes(&links.last().target))
    }
}

pub open spec fn agent_plan_bytes_rule(before: Seq<u8>, after: Seq<u8>, plan: &AgentHomePlan) -> bool {
    after =~= before + "chrono.agent.home.plan.v1\0".spec_bytes()
        + framed_u64(string_bytes(&plan.agent_id.0))
        + be_u64(plan.files@.len() as u64) + file_entries(plan.files@)
        + be_u64(plan.symlinks@.len() as u64) + link_entries(plan.symlinks@)
        + skills_bytes(plan.skills@)
}

pub open spec fn argument_entries(args: Seq<String>) -> Seq<u8>
    decreases args.len(),
{
    if args.len() == 0 {
        seq![]
    } else {
        argument_entries(args.drop_last()) + framed_u64(string_bytes(&args.last()))
    }
}

pub open spec fn launch_prefix_rule(before: Seq<u8>, after: Seq<u8>, launch: &AgentLaunch) -> bool {
    after =~= before + "chrono.agent.launch.v1\0".spec_bytes() + framed_u64(string_bytes(&launch.agent_id.0))
        + framed_u64(string_bytes(&launch.cwd)) + framed_u64(string_bytes(&launch.home))
        + framed_u64(string_bytes(&launch.program)) + be_u64(launch.args@.len() as u64)
        + argument_entries(launch.args@)
}

pub open spec fn agent_home_construction(request: &AgentHomeRequest, operation_id: &String, options: &RuntimeOptions, system_prompt: &String, skills: &Vec<AgentSkill>) -> bool {
    &&& request.operation_id@ == operation_id@
    &&& request.request_sha256@.len() == 0
    &&& request.options == *options
    &&& request.system_prompt@ == system_prompt@
    &&& request.skills@ == skills@
}

pub open spec fn agent_open_construction(request: &AgentOpenRequest, operation_id: &String, options: &RuntimeOptions, resume_conversation: &Option<String>) -> bool {
    &&& request.operation_id@ == operation_id@
    &&& request.request_sha256@.len() == 0
    &&& request.options == *options
    &&& request.resume_conversation == *resume_conversation
}

pub open spec fn agent_close_construction(request: &AgentCloseRequest, operation_id: &String, agent_id: &AgentSlot) -> bool {
    &&& request.operation_id@ == operation_id@
    &&& request.request_sha256@.len() == 0
    &&& request.agent_id == *agent_id
}

pub open spec fn agent_remove_construction(request: &AgentHomeRemoveRequest, operation_id: &String, agent_id: &AgentSlot) -> bool {
    &&& request.operation_id@ == operation_id@
    &&& request.request_sha256@.len() == 0
    &&& request.agent_id == *agent_id
}

}
