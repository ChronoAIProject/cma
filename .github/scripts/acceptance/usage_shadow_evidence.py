"""Verify the per-record evidence produced by the paired usage drill."""

from hashlib import sha256
import json


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def payload(row):
    encoded = row["canonical"].encode()
    require(sha256(encoded).hexdigest() == row["digest"], "frozen bytes do not match the manifest digest")
    return json.loads(encoded)


def verify_delivery(manifest, observed, receipts, statements, scenarios):
    expected_events = {row["id"]: row for row in manifest["events"]}
    expected_statements = {row["id"]: row for row in statements["originals"]}
    require(observed["receipts"] == receipts, "sender and receiver event receipts differ")
    require(observed["statement_receipts"] == statements["receipts"], "sender and receiver statement receipts differ")
    require(set(observed["events"]) == set(expected_events), "the receiver event set differs from the sender set")
    require(set(observed["statements"]) == set(expected_statements), "the receiver statement set differs from the sender set")
    require(set(observed["http_counts"]) == expected_events.keys() | expected_statements.keys(),
            "an HTTP count is missing or belongs to an unknown event or statement")

    replayed = scenarios["replay"]["receipt"]["event_id"]
    sparse = scenarios["hole"]["pending"]["receipt"]["event_id"]
    receipt_by_id = {row["event_id"]: row for row in receipts}
    require(receipt_by_id.keys() == expected_events.keys() and len(receipts) == len(expected_events),
            "every event must have one sender ACK")
    heads = {}
    for key, row in expected_events.items():
        expected = payload(row)
        persisted = observed["events"][key]
        require(persisted == {"digest": row["digest"], "validation": "validated",
                              "owner": row["owner"], "sequence": row["sequence"], "stream": row["stream"]},
                "receiver custody does not bind the original event")
        require(expected["event_id"] == key and expected["owner_ref"]["subject"] == row["owner"]
                and expected["stream_id"] == row["stream"] and int(expected["sequence"]) == row["sequence"],
                "event manifest disagrees with its frozen payload")
        receipt = receipt_by_id[key]
        require(receipt["custody"] == "persisted" and receipt["payload_digest"] == row["digest"]
                and int(receipt["sequence"]) == row["sequence"] and receipt["stream_id"] == row["stream"],
                "event ACK does not bind the immutable event")
        counts = {"delivery": [] if key == sparse else [201],
                  "replay": [201] if key == sparse else [200] if key == replayed else []}
        require(observed["http_counts"][key] == counts, "unexpected event delivery or replay HTTP count")
        stream = row["stream"]
        if stream not in heads or row["sequence"] > heads[stream]["sequence"]:
            heads[stream] = row

    require(set(observed["cursors"]) == set(heads), "the receiver cursor set differs from the sender streams")
    for stream, head in heads.items():
        cursor = observed["cursors"][stream]
        require(cursor["stream_id"] == stream and cursor["missing_ranges"] == [] and cursor["next_page"] is None,
                "the receiver cursor still reports missing positions")
        sequence = str(head["sequence"])
        require(cursor["highest_received_sequence"] == cursor["contiguous_custody_sequence"]
                == cursor["contiguous_validated_sequence"] == sequence,
                "the cursor heads did not converge at the expected position")
        require(cursor["custody_chain_head"] == cursor["validated_chain_head"] == head["digest"],
                "a cursor head has a different chain digest")

    receipt_by_id = {row["statement_id"]: row for row in statements["receipts"]}
    require(receipt_by_id.keys() == expected_statements.keys()
            and len(statements["receipts"]) == len(expected_statements),
            "every statement must have one sender ACK")
    third = scenarios["statements"]["attempts"][-1]["id"]
    for key, row in expected_statements.items():
        expected = payload(row)
        persisted = observed["statements"][key]
        require(persisted["digest"] == row["digest"] and persisted["revision"] == int(expected["revision"]),
                "statement custody lost its revision or digest")
        require(receipt_by_id[key]["custody"] == "persisted" and receipt_by_id[key]["statement_digest"] == row["digest"],
                "statement ACK does not bind the original bytes")
        counts = {"delivery": [409, 201], "replay": [409, 409]} if key == third else {"delivery": [201], "replay": []}
        require(observed["http_counts"][key] == counts, "unexpected statement delivery or replay HTTP count")
        revised = any(payload(other)["previous_statement_digest"] == row["digest"]
                      for other in expected_statements.values() if other != row)
        current = persisted["current"]
        if revised:
            require(current == {"status": "superseded", "reason": "statement_revised"},
                    "an old statement is still effective")
        elif expected.get("producer_hold"):
            require(current == {"status": "pending", "reason": "producer_hold"}, "a held statement became effective")
        else:
            require(current == {"status": "validated"}, "a current statement lacks validation")
        require(persisted["received"]["status"] in ("validated", "pending", "superseded"),
                "statement was rejected at initial custody")
    return len(heads)


def plan(estimate, metric):
    return next(row for row in estimate["plans"] if row["metric"] == metric)


def verify_funded_pricing(manifest, finance):
    rows = [(row, payload(row)) for row in manifest["events"] if row["owner"] == manifest["owners"][0]]
    measured = [(row, event) for row, event in rows if event["basis"] == "measured" and event["kind"] != "stream_open"]
    measured.sort(key=lambda item: item[0]["sequence"])
    allocated = [(row, event) for row, event in rows if event["basis"] == "allocated" and event.get("facts")]
    allocated.sort(key=lambda item: item[0]["sequence"])
    require(len(allocated) == 2 and len(measured) == 4, "funded evidence does not cover both bases and both minutes")
    require(set(finance["pricing"]) == {row["id"] for row, _ in allocated + measured},
            "a funded observation or correction lacks an independent estimate")
    cpu = "sandbox_cpu_core_nanoseconds_v1"
    memory = "sandbox_memory_mib_seconds"
    amount = [0, 30_000_000_000, None, 60_000_000_000]
    initial_pin = None
    initial_tariff = None
    for index, (row, event) in enumerate(measured):
        evidence = finance["pricing"][row["id"]]
        require(evidence["basis"] == "measured" and evidence["estimate"]["source_event_id"] == row["id"]
                and evidence["estimate"]["financial_status"] == "shadow" and evidence["bucket"]["charge_mode"] == "shadow",
                "measured estimate lacks its event identity or shadow disposition")
        metric = plan(evidence["estimate"], cpu)
        if index == 2:
            require(metric["result"] == {"status": "pending", "reason": "incomplete_evidence"},
                    "missing measured input was priced as observed usage")
            require(metric["tariff_id"] != initial_tariff, "second minute ignored the tariff boundary")
            continue
        if index == 0:
            initial_pin, initial_tariff = metric["pin_id"], metric["tariff_id"]
        require(metric["pin_id"] == initial_pin and metric["tariff_id"] == initial_tariff,
                "correction abandoned the original usage-time price")
        require(metric["result"]["status"] == "candidate"
                and int(metric["result"]["numerator_pico"]) == amount[index] * 10**12,
                "priced measured evidence did not replace its full quantity")
        persisted_fact = next(fact for fact in evidence["bucket"]["input"]["facts"] if fact["stream_id"] == row["stream"])
        require(persisted_fact["event_id"] == row["id"] and persisted_fact["event_digest"] == row["digest"]
                and persisted_fact["evidence_revision"] == {0: 1, 1: 2, 3: 3}[index],
                "shadow estimate did not bind the new effective revision")
        other = allocated[0][0]
        if index != 0:
            require(any(fact["stream_id"] == other["stream"] and fact["event_digest"] == other["digest"]
                        for fact in evidence["bucket"]["input"]["facts"]),
                    "measured replacement changed the allocated minute")

    for index, (row, event) in enumerate(allocated):
        evidence = finance["pricing"][row["id"]]
        estimate = evidence["estimate"]
        require(evidence["basis"] == "allocated" and estimate["source_event_id"] == row["id"]
                and evidence["bucket"]["charge_mode"] == "shadow", "allocated estimate lacks its own basis or identity")
        require(plan(estimate, "sandbox_cpu_millis_seconds")["result"] == {"status": "nonbillable", "reason": "other_basis"},
                "allocated and measured CPU were both selected")
        result = plan(estimate, memory)["result"]
        quantity = int(event["facts"][0]["quantities"][memory])
        require(result["status"] == "candidate" and int(result["numerator_pico"]) == quantity * (index + 1) * 10**12,
                "allocated estimate used the wrong usage-time rate")


def verify_finance(manifest, finance, after_restart, providers):
    require(finance["before"] == after_restart == finance["after"], "financial collections changed")
    require(set(finance["before"]) == {"billing_wallet", "billing_ledger", "billing_plan_charges",
                                      "billing_usage_deliveries", "usage_meter", "sandbox_billing_windows"},
            "a financial collection was omitted from the snapshot")
    for collection, state in finance["before"].items():
        require(state["rows"] == (2 if collection == "billing_wallet" else 0)
                and len(state["sha256"]) == 64, "unexpected finance snapshot rows or digest")
    require(providers == [{"calls": 0, "loopback": True}] * 2, "shadow processing reached the payment provider")
    funded, no_wallet, zero_balance, retained, deleted = manifest["owners"]
    require(finance["owners"] == {
        funded: {"payer_exists": True, "wallet_balance_pico": str(100 * 10**12)},
        no_wallet: {"payer_exists": True, "wallet_balance_pico": None},
        zero_balance: {"payer_exists": True, "wallet_balance_pico": "0"},
    }, "wallet fixture states are missing")
    require(finance["deleted_owner"] == deleted, "retired owner erasure was not verified")
    other = finance["other_estimates"]
    require({value["owner"] for value in other.values()} == {no_wallet, zero_balance, retained, deleted},
            "a historical or unfunded owner lacks a retained observation")
    for result in other.values():
        owner, estimate = result["owner"], result["estimate"]
        require(result["bucket"]["charge_mode"] == estimate["financial_status"] == "shadow",
                "unfunded evidence acquired financial authority")
        if owner == no_wallet:
            require(estimate["owner_status"] == "resolved" and estimate["plans"]
                    and all(entry["result"]["reason"] == "free" for entry in estimate["plans"]),
                    "no-wallet evidence did not follow the free policy")
        if owner == deleted:
            require(estimate["owner_status"] == "unresolved" and not estimate["plans"],
                    "a removed owner was treated as a new payer")
    verify_funded_pricing(manifest, finance)


def verify_historical_scope(manifest, statements):
    retained, retired = manifest["owners"][3:]
    by_owner = {}
    for row in manifest["events"]:
        by_owner.setdefault(row["owner"], []).append(payload(row))
    history = by_owner[retained]
    opening = next(event["opening"] for event in history if event["kind"] == "stream_open")
    cutoff = int(opening["capture_start_ms"])
    require(opening["complete_lifecycle"] is False, "retained capture implies complete lifecycle")
    require(int(opening["tracking_started_at_ms"]) < cutoff, "the retained fixture lacks a pre-capture interval")
    require(opening["historical_missing_ranges"] == [
        {"start_ms": opening["tracking_started_at_ms"], "end_ms": opening["capture_start_ms"]},
    ], "retained history does not report the unsupported interval")
    retained_statements = [statement for row in statements["originals"]
                           if (statement := payload(row))["owner"]["subject"] == retained]
    require(retained_statements and all(int(row["scope"]["start_ms"]) >= cutoff for row in retained_statements),
            "retained completeness crossed or failed to establish its cutoff")
    terminal = by_owner[retired]
    prior = [fact for event in terminal if event["kind"] == "usage" for fact in event["facts"]]
    require(any(int(fact["quantities"]["sandbox_cpu_millis_seconds"]) > 0 for fact in prior),
            "the retired owner lacks retained compute evidence")
    latest = max(prior, key=lambda fact: int(fact["bucket_start_ms"]))
    require(latest["quantities"] == {"sandbox_cpu_millis_seconds": "0", "sandbox_memory_mib_seconds": "0",
                                     "sandbox_disk_gib_seconds": "0"},
            "the post-retirement interval still allocates compute or released storage")
