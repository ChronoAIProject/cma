verus! {

pub open spec fn restart_source_runtime_rule(
    source: &AgentRestartSource, selected: &AgentRuntimeLineage,
) -> bool {
    match source.qualified_runtime {
        Some(qualified) => *selected == qualified,
        None => *selected == source.stop.runtime,
    }
}

}
