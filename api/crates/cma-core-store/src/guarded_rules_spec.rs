verus! {

pub open spec fn lifecycle_schema_rule(schema: LifecycleSchema) -> bool {
    &&& schema.generation@ == "runtime_generation"@
    &&& schema.nested_generations@[0]@ == "record.conversation.runtime_generation"@
    &&& schema.nested_generations@[1]@ == "record.runtime.provision_generation"@
    &&& schema.terminal@[0]@ == "retired"@
    &&& schema.terminal@[1]@ == "deleted"@
    &&& schema.terminal@[2]@ == "removed"@
}

pub open spec fn runtime_generation_rule(
    field: RuntimeGenerationField, selected: NestedGeneration,
) -> bool {
    &&& (selected is First) == (field is AgentConversation)
    &&& (selected is Second) == (field is SandboxProvision)
}

} // verus!
