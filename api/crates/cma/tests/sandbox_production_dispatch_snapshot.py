"""Capture Workspace reservation evidence from the witness's disposable MongoDB."""

WORKSPACE_FIELDS = (
    "_id", "sandbox_id", "name", "status", "removed_at",
    "origin_type", "origin_index", "origin_operation_id",
)
OPERATION_FIELDS = ("op_id", "op_fence", "admitted_fence", "op_kind", "owner_member")
INSERT_FIELDS = (
    *WORKSPACE_FIELDS, "op_create_workspace.id",
    *(f"op_lease.{field}" for field in OPERATION_FIELDS),
)


def observe_workspace_inserts(database):
    # Open before serving so the original insert survives later lease settlement.
    return database.watch([
        {"$match": {"operationType": "insert", "ns.coll": {"$in": ["sandboxes", "workspaces"]}}},
        {"$project": {"ns.coll": 1, **{f"fullDocument.{field}": 1 for field in INSERT_FIELDS}}},
    ], max_await_time_ms=500)


def workspace_row(row):
    return {
        "id": row["_id"],
        "status": row["status"],
        "origin": {
            "type": row.get("origin_type"),
            "index": row.get("origin_index"),
            "operation_id": row.get("origin_operation_id"),
        },
        "live_name_key": {"sandbox_id": row["sandbox_id"], "name": row["name"]},
        "indexed_as_live": row.get("removed_at") is None,
    }


def capture_workspaces(database, changes):
    cold_admissions = {}
    workspace_inserts = []
    while (change := changes.try_next()) is not None:
        row = change["fullDocument"]
        if change["ns"]["coll"] == "workspaces":
            workspace_inserts.append(row)
        elif cold_pin := row.get("op_create_workspace"):
            cold_admissions[row["_id"]] = {
                "sandbox_id": row["_id"],
                "workspace_id": cold_pin["id"],
                "lifecycle_operation_id": row.get("origin_operation_id"),
                "operation": row.get("op_lease"),
            }

    reservations = {}
    for row in workspace_inserts:
        parent = cold_admissions.get(row["sandbox_id"])
        operation = row.get("op_lease")
        source = None
        if operation and operation.get("op_kind") == "create_workspace":
            source = "workspace_admission"
            if (parent and parent["lifecycle_operation_id"]
                    and row.get("origin_type") == "sandbox_profile" and row.get("origin_index") == 0
                    and operation.get("owner_member") == "workspace-admission"):
                source = "lifecycle_reservation"
        elif parent and row["_id"] == parent["workspace_id"]:
            source = "cold_admission"
            operation = parent["operation"]
        reservations[row["_id"]] = {
            **workspace_row(row),
            "reservation_source": source,
            "reserving_operation": operation,
            "cold_admission_workspace_id": parent["workspace_id"] if parent else None,
        }

    current = database.workspaces.find(
        {}, dict.fromkeys(WORKSPACE_FIELDS, 1), sort=[("_id", 1)], max_time_ms=3000,
    )
    return {
        "workspaces": [workspace_row(row) for row in current],
        "workspace_reservations": list(reservations.values()),
        "cold_workspace_admissions": list(cold_admissions.values()),
    }
