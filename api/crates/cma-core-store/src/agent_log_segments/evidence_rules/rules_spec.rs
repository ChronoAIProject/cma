verus! {
    pub open spec fn agent_tool_chronology(
        tool: ToolChronology, through: u64, valid: bool,
    ) -> bool {
        valid <==> {
            &&& 1 <= tool.turn < tool.start <= through <= 9_007_199_254_740_991
            &&& (tool.item_ordinal as int + tool.turn as int) < tool.start
            &&& (tool.output matches Some(sequence) ==> tool.start < sequence <= through)
            &&& (tool.terminal matches Some(sequence) ==> tool.start <= sequence <= through)
        }
    }

    pub open spec fn agent_evidence_head_bounds(
        sequence: i64, revision: i64, head_sequence: i64, head_revision: i64, valid: bool,
    ) -> bool {
        valid <==> (1 <= sequence <= head_sequence && 1 <= revision <= head_revision)
    }
}
