"""Synthetic catalog row shared by source and governance tests."""

def row(key, path, symbol, **updates):
    service = updates.get("service", "agent_manager")
    site = {"path": path, "symbol": symbol}
    value = {
        "id": f"{service}:{key}",
        "key": key,
        "service": service,
        "kind": "bool",
        "default": {"literal": False},
        "definition": site,
        "read_sites": [site],
        "owner_role": "application",
        "lifecycle": "startup",
        "supported_environments": ["development"],
        "restart": "service_rollout",
        "allowed_values": [False, True],
        "dependencies": [],
        "rollback_class": "restore_input",
        "issues": [1],
        "expiry_policy": "not_supported",
        "exposure": "safe",
        "read_contract": {
            "origin": "rust",
            "default_sources": ["rust"],
            "boundary": "read",
        },
        "status": "active",
    }
    return value | updates
