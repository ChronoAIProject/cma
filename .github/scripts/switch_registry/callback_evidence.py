"""Canonical evidence for the resolved dispatch graph and its inputs."""

import json
from dataclasses import astuple, replace

from ci_tracks.syntax import descendants
from effective_config_reads import compact

from .callback_flow import Analysis, Slot
from .contract_inputs import guard_inputs
from .dispatch import digest
from .key_inputs import guard_key_inputs
from .source_index import ancestry


def adapter_items(index, read):
    return [
        item
        for item in index.by_file[read.site.path]
        if item.identity.qualified[-1] == read.site.symbol
        and item.node.type == "function_item"
        and any(
            node.type in {"call_expression", "macro_invocation"}
            and digest(compact(node).encode()) == read.fingerprint
            for node in descendants(item.node)
        )
    ]


def evidence(index, read, references):
    items = adapter_items(index, read)
    if not items:
        return (
            None,
            (),
            {(read.site.path, read.line, "dynamic read has no indexed adapter")},
        )
    analysis = Analysis(index, references)
    boundary_calls = []
    for item in items:
        analysis.guard(item)
        slot = Slot(item.identity, "adapter")
        analysis.function_references(item, slot)
        for call in descendants(item.node):
            if (
                call.type != "call_expression"
                or digest(compact(call).encode()) != read.fingerprint
            ):
                continue
            boundary_calls.append((item, call))
            closure = next(
                (
                    parent
                    for parent in ancestry(call.parent)
                    if parent.type in {"closure_expression", "function_item"}
                ),
                None,
            )
            if closure is not None and closure.type == "closure_expression":
                analysis.record(item, closure, slot, "closure", "capture")
        head = item.node.child_by_field_name("return_type")
        if head is not None and (
            "RegisteredLookup<" in compact(head) or "FnMut(" in compact(head)
        ):
            analysis.function_references(item, slot, returned=True)
    analysis.finish()
    guard_key_inputs(index, analysis, boundary_calls)
    guard_inputs(index, analysis)
    guarded = sorted(
        (astuple(owner), tokens) for owner, tokens in analysis.items.items()
    )
    edges = sorted(astuple(edge) for edge in analysis.edges)
    build = sorted(
        {
            path
            for owner in analysis.items
            for path in index.build_inputs.get(owner.qualified[0], ())
        }
    )
    contract = digest(
        json.dumps([guarded, edges, build], separators=(",", ":")).encode()
    )
    return contract, analysis.invocations, analysis.errors


def dispatch_evidence(index, reads, references):
    diagnostics = set()
    observations = []
    invocations = set()
    cache = {}
    for read in reads:
        if read.keys is not None:
            observations.append(read)
            continue
        adapters = adapter_items(index, read)
        identity = (tuple(sorted(item.identity for item in adapters)), read.fingerprint)
        if identity not in cache:
            cache[identity] = evidence(index, read, references)
        contract, calls, errors = cache[identity]
        invocations.update(calls)
        diagnostics.update(errors)
        observations.append(
            replace(read, dispatch_digest=contract if not errors else None)
        )
    return (
        observations,
        invocations,
        tuple(
            f"{path}:{line}: incomplete switch callback analysis: {reason}"
            for path, line, reason in sorted(diagnostics)
        ),
    )
