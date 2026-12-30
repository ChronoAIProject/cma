use cma_sandbox_domain::runtime_generation_policy::{
    plan_runtime_generation, RuntimeGenerationPlan::*,
};

#[test]
fn generation_custody_precedes_new_allocation() {
    assert_eq!(
        plan_runtime_generation(Some(2), Some(8), u64::MAX, u64::MAX),
        Replay(2)
    );
    assert_eq!(
        plan_runtime_generation(None, Some(8), u64::MAX, 5),
        Reserve(8)
    );
    assert_eq!(plan_runtime_generation(None, Some(8), 1, 8), Reserve(8));
    assert_eq!(plan_runtime_generation(None, Some(8), 1, 9), Refuse);
    assert_eq!(plan_runtime_generation(None, None, 2, 10), Reserve(10));
    assert_eq!(plan_runtime_generation(None, None, 2, 1), Reserve(3));
    assert_eq!(
        plan_runtime_generation(None, None, u64::MAX - 1, 1),
        Reserve(u64::MAX)
    );
    assert_eq!(plan_runtime_generation(None, None, u64::MAX, 1), Refuse);
}
