"""Exercise environment metadata mutations through the real registry gate."""


def check_environment_default_risks(case):
    entry = case.rows[0]
    profile = {
        "profile": "acceptance-v2",
        "boundary": "operation",
        "qualification": {
            "required_checks": ["mixed_release_replay"],
            "minimum_rollback_version": None,
        },
    }
    entry.update(
        activation_class="reversible",
        environment_defaults={"staging": True, "production": False},
        runtime_eligibility=profile,
        supported_environments=["development", "staging", "production"],
    )
    case.write_rows()
    case.gate()

    reversible = entry.copy()
    mutations = [
        (
            {"environment_defaults": {"staging": True, "production": True}},
            "does not match",
        ),
        ({"activation_class": "planned_only"}, "requires reversible activation"),
        ({"owner_role": "configuration-controller"}, "reversible application switch"),
        ({"rollback_class": "forward_only"}, "reversible application switch"),
        ({"default": {"literal": True}}, "active rollout boolean"),
        ({"activation_class": "lifecycle_external"}, "retain external defaults"),
    ]
    for updates, diagnostic in mutations:
        with case.subTest(updates=updates):
            entry.update(reversible | updates)
            case.write_rows()
            case.gate(1, diagnostic)

    entry.update(reversible)
    del entry["runtime_eligibility"]
    case.write_rows()
    case.gate(1, "requires runtime qualification")

    entry.update(
        activation_class="planned_only",
        environment_defaults={"staging": False, "production": False},
        rollback_class="forward_only",
    )
    case.write_rows()
    case.gate()
    entry["environment_defaults"] = {"staging": True, "production": False}
    case.write_rows()
    case.gate(1, "requires reversible activation")
    entry["environment_defaults"] = {"staging": False, "production": False}
    entry["expiry_policy"] = "restore_input"
    case.write_rows()
    case.gate(1, "cannot restore through expiry")
