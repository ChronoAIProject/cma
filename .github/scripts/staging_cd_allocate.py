"""Allocate component versions from develop ancestry using insert-only successor claims."""
from datetime import datetime
import json
import os
from pathlib import Path
import random
import sys
import time

import ci_retry
from ci_outcome import error_site, report
from staging_cd_admission import event_identity
from staging_cd_baselines import durable_baselines
from staging_cd_compatibility import GROUP
from staging_cd_transition import complete_group
from staging_cd_allocate_progress import allocation_progress
from staging_cd_allocation_io import AllocationGitHub as GitHub, AllocationIO, parallel_read
from staging_cd_allocation_snapshot import AllocationConflict, AllocationSnapshot as Reservations, SnapshotAPI
from staging_cd_common import Refusal, matches, require
from staging_cd_github import GitHubNotFound
from staging_cd_receipts import canonical
from staging_cd_reservations import next_reservation, pending_name
from staging_cd_resolve import output
from staging_cd_runtime import run_private
from staging_cd_promotion import UNAVAILABLE, available_proofs, proven_components
from staging_cd_versions import DEPLOYABLES, label_level, merged_pr, source_is_retired, version_tuple

REFUSAL_CODES = {
    "Reservation owner run could not be read": "RESERVATION_OWNER_UNREADABLE",
    "Reservation run identity is invalid": "RESERVATION_OWNER_INVALID",
    "Reservation run liveness is uncertain": "RESERVATION_OWNER_UNCERTAIN",
    "Reservation run and attempt disagree": "RESERVATION_OWNER_INCONSISTENT",
    "Release queue is invalid": "QUEUE_INVALID",
    "Release change identity is invalid": "CHANGE_INVALID",
    "Source already has conflicting final versions": "FINAL_VERSION_CONFLICT",
    "Source must belong to exactly one merged develop PR": "MERGED_PR_NOT_UNIQUE",
    "Merged PR identity changed": "MERGED_PR_IDENTITY_CHANGED",
    "Merged PR has conflicting or unsupported version-upgrade labels": "VERSION_LABEL_REQUIRED",
    "Version labels are malformed": "VERSION_LABELS_INVALID",
    "Release source is not on verified develop first-parent history": "SOURCE_HISTORY_INVALID",
    # Split by its cause in github_read_code; this is the code of no known cause.
    "GitHub API request failed": "GITHUB_READ_FAILED",
    "GitHub API response is invalid": "GITHUB_RESPONSE_INVALID",
    "GitHub read budget expired": "DEADLINE_EXCEEDED",
    "Version reservation collision limit exceeded": "RESERVATION_COLLISION_LIMIT",
    "Reservation push failed without a collision": "RESERVATION_PUSH_FAILED",
    "Reservation push was not verified": "RESERVATION_VERIFY_FAILED",
    "Reservation push was rejected": "RESERVATION_PUSH_REJECTED",
    "Terminal reservation settlement is uncertain": "FINAL_SETTLEMENT_UNCERTAIN",
    "Terminal reservation differs from final receipt": "FINAL_SETTLEMENT_CONFLICT",
    "Allocation deadline exceeded": "DEADLINE_EXCEEDED",
    "Allocation read failed": "READ_FAILED",
    "Allocation write settlement is uncertain": "WRITE_UNCERTAIN",
    "Allocation claim owner differs": "INVENTORY_CLAIM_CONFLICT",
    "Allocation claim has no durable version": "INVENTORY_CLAIM_ORPHANED",
    "Allocation reservation collision": "RESERVATION_COLLISION",
    "Allocation planned a duplicate reservation": "RESERVATION_PLAN_INVALID",
    "Unknown reservation component": "RESERVATION_PLAN_INVALID",
    "Allocation tag inventory is incomplete": "INVENTORY_INCOMPLETE",
    "Develop history has not reached the push": "DEVELOP_ADVERTISEMENT_UNSETTLED",
    "Develop ancestry could not be verified": "DEVELOP_ADVERTISEMENT_UNSETTLED",
    "Allocation tag inventory exceeds 16 MiB": "INVENTORY_TOO_LARGE",
    "Allocation reservation readback differs": "RESERVATION_VERIFY_FAILED",
    "Allocation reservation readback is unavailable": "RESERVATION_NOT_VISIBLE",
}
FALLBACK_CODES = frozenset({"UNEXPECTED_ERROR", "UNCLASSIFIED_REFUSAL"})
# Codes a failed GitHub read takes from its cause rather than its message.
GITHUB_READ_CAUSES = frozenset({"GITHUB_READ_TRANSIENT", "GITHUB_READ_DENIED"})
# The codes ci_outcomes.json catalogues as transient; a test keeps them equal.
# Such a refusal stops allocation at its settlement gate, the step catch-up
# re-runs a head run for, once. Every other refusal fails the allocation step.
TRANSIENT_CODES = frozenset({
    "RESERVATION_OWNER_UNREADABLE", "RESERVATION_OWNER_UNCERTAIN", "MERGED_PR_IDENTITY_CHANGED",
    "VERSION_LABELS_INVALID", "GITHUB_READ_TRANSIENT", "GITHUB_RESPONSE_INVALID", "RESERVATION_COLLISION_LIMIT",
    "RESERVATION_PUSH_FAILED", "RESERVATION_VERIFY_FAILED", "FINAL_SETTLEMENT_UNCERTAIN", "DEADLINE_EXCEEDED",
    "READ_FAILED", "WRITE_UNCERTAIN", "INVENTORY_INCOMPLETE", "INVENTORY_CLAIM_ORPHANED", "RESERVATION_COLLISION",
    "RESERVATION_NOT_VISIBLE", "DEVELOP_ADVERTISEMENT_UNSETTLED",
})
# A transient refusal raised before the reservation push started left nothing
# on the remote, so the whole allocation runs once more in the same job, with
# a fresh budget and inventory after a short jittered wait, or longer when
# GitHub asked for up to the longest wait. A longer request, such as a spent
# primary rate limit, is left to the gate and catch-up: an early rerun would
# only repeat every tag read. Two attempts and the wait take at most 260 s of
# the allocate job's 25 minute timeout.
ALLOCATION_ATTEMPTS = 2
RETRY_WAIT_SECONDS = (10, 20)
# WRITE_UNCERTAIN says a write may have committed. It never reruns
# allocation, whatever the push flag says.
RETRIED_CODES = TRANSIENT_CODES - {"WRITE_UNCERTAIN"}


def github_read_code(error):
    """Name a failed GitHub read by the cause its refusal carries."""
    if ci_retry.classify(error) == ci_retry.TRANSIENT:
        # A 5xx, 408 or 429 response, a rate-limited 403, or a transport failure.
        return "GITHUB_READ_TRANSIENT"
    # Without rate-limit headers, a 401 or 403 is the token's standing answer.
    return "GITHUB_READ_DENIED" if getattr(error, "status", None) in (401, 403) else "GITHUB_READ_FAILED"


def refusal_code(error):
    """The fixed public code of an allocation failure."""
    if not isinstance(error, Refusal):
        return "UNEXPECTED_ERROR"
    code = REFUSAL_CODES.get(str(error), "UNCLASSIFIED_REFUSAL")
    return github_read_code(error) if code == "GITHUB_READ_FAILED" else code


def run_allocation(operation, env=None):
    # Never echo exception text or private output. Only this closed vocabulary
    # crosses the existing output boundary; unknown failures remain generic.
    reason, site = "UNEXPECTED_ERROR", None

    def guarded(masker):
        nonlocal reason, site
        try:
            return operation(masker)
        except Exception as error:
            site = error_site(error)
            reason = refusal_code(error)
            raise

    status = run_private(guarded, None, subject="allocation", explain=False)
    if status and reason in TRANSIENT_CODES:
        # No matrix is emitted, so nothing downstream runs. The step succeeds
        # so that its settlement gate, the next step, reports the refusal and
        # fails the job: that is the stop catch-up re-runs.
        env = os.environ if env is None else env
        output(env, "transient", "true")
        output(env, "refused", reason)
        if site is not None:
            output(env, "site", site)
        return 0
    if status:
        report("allocation", reason, subject="allocation", site=site)
    return status


def require_settled(code, site):
    """Fail the job for the transient refusal the allocation step recorded."""
    report("allocation", code if code in TRANSIENT_CODES else "UNCLASSIFIED_REFUSAL", subject="allocation",
           site=site or None)
    return 1


def owner_attempt(api, reservation):
    path = f"actions/runs/{reservation['run_id']}"
    try:
        run = api.request(path + f"/attempts/{reservation['run_attempt']}", allow_not_found=True)
    except GitHubNotFound:
        try:
            api.request(path, allow_not_found=True)
        except GitHubNotFound:
            # ABANDONED-BURNED: retain this reservation in the watermark.
            # Allocation creates a new version; it never resumes this one.
            return None
        except Refusal as error:
            raise Refusal("Reservation owner run could not be read") from error
        raise Refusal("Reservation run and attempt disagree")
    except Refusal as error:
        raise Refusal("Reservation owner run could not be read") from error
    require(isinstance(run, dict) and run.get("id") == reservation["run_id"]
            and run.get("run_attempt") == reservation["run_attempt"]
            and run.get("event") == "push" and run.get("head_branch") == "develop"
            and isinstance(run.get("repository"), dict)
            and run["repository"].get("full_name") == "ChronoAIProject/cma",
            "Reservation run identity is invalid")
    require(run.get("status") in ("queued", "in_progress", "waiting", "pending", "requested", "completed"),
            "Reservation run liveness is uncertain")
    return run


def run_active(api, reservation):
    run = owner_attempt(api, reservation)
    return run is not None and run["status"] != "completed"


def attempt_jobs(api, reservation):
    run_id, attempt = reservation["run_id"], reservation["run_attempt"]
    result = api.request(f"actions/runs/{run_id}/attempts/{attempt}/jobs?per_page=100")
    jobs = result.get("jobs") if isinstance(result, dict) else None
    require(isinstance(jobs, list) and type(result.get("total_count")) is int and result["total_count"] == len(jobs)
            and all(isinstance(job, dict) and job.get("run_id") == run_id
                    and job.get("run_attempt") == attempt for job in jobs),
            "GitHub API response is invalid")
    return jobs


def web_finalizer_outcome(api, reservation):
    # A failed Publish can leave an uploaded receipt. Finalize can consume it
    # even after that failure, so wait for both jobs before settling the refs.
    jobs = attempt_jobs(api, reservation)
    prefixes = {
        "Release web",
        "Publish protected Web / Protect Web rollout / Finalize protected Web",
    }
    publishers = {prefix + " / Publish": prefix + " / Finalize" for prefix in prefixes}
    writers = [job for job in jobs if job.get("name") in publishers]
    if (len(writers) != 1 or writers[0].get("status") != "completed"
            or writers[0].get("conclusion") not in ("failure", "cancelled", "timed_out")):
        return None
    finalizer_name = publishers[writers[0]["name"]]
    finalizers = [job for job in jobs if job.get("name") == finalizer_name]
    if len(finalizers) == 1 and finalizers[0].get("status") == "completed":
        conclusion = finalizers[0].get("conclusion")
        if conclusion in ("success", "failure", "cancelled", "timed_out", "skipped"):
            return conclusion
    return None


def failed_publications(api, run, item):
    if not (run and run["status"] == "completed" and run.get("conclusion") == "failure"
            and run.get("path") == ".github/workflows/staging-cd.yml"
            and run.get("head_repository", {}).get("full_name") == "ChronoAIProject/cma"):
        return set()
    # A workflow can fail for a sibling. Only its own failed publisher counts.
    try:
        names = {f"Release {key} / Publish": key for key in DEPLOYABLES}
        return {names[job["name"]] for job in attempt_jobs(api, item)
                if job["name"] in names and job["head_sha"] == run["head_sha"]
                and job["status"] == "completed" and job["conclusion"] == "failure"
                and any(step["name"] == "Build once, scan every layer, and publish exact bytes"
                        and step["conclusion"] == "failure" for step in job["steps"])}
    except UNAVAILABLE:
        return set()


def failed_final(api, history, writer, receipt):
    if (not writer or writer.source not in history.positions
            or history.position(writer.source) < history.position(receipt["source"])):
        return False
    owner = receipt["identity"]
    if (writer.run_id, writer.attempt) == (owner["run_id"], owner["run_attempt"]):
        return True
    # A resume admits the latest immutable final. A final published after that
    # admission still needs its own deployment, even on the same branch.
    try:
        run = owner_attempt(api, owner)
        return (run is not None and run["status"] == "completed"
                and datetime.fromisoformat(run["updated_at"]) < datetime.fromisoformat(writer.started_at))
    except UNAVAILABLE:
        return False


def allocate_queue(queue, api, reservations, run_id, attempt, *, read_proofs=dict, failed_writers=None,
                   mark=lambda _component, _phase: None):
    require(isinstance(queue, dict) and matches(r"[0-9a-f]{40}", queue.get("head"))
            and isinstance(queue.get("changes"), list), "Release queue is invalid")
    mark("all", "final-inventory")
    finals = api.tags()
    mark("all", "pending-inventory")
    pending = reservations.list()
    mark("all", "history")
    history = api.history()
    jobs, seen = [], set()
    # A durable newer reservation/final makes an older source obsolete without
    # deleting its burned version. Reconcile in ancestry order, never input order.
    for change in queue["changes"]:
        require(isinstance(change, dict), "Release change identity is invalid")
        source, tree, deployables = (change.get(key) for key in ("source", "tree", "deployables"))
        require(matches(r"[0-9a-f]{40}", source) and matches(r"[0-9a-f]{40}", tree)
                and source not in seen and isinstance(deployables, list)
                and all(isinstance(name, str) for name in deployables)
                and deployables == sorted(set(deployables)) and set(deployables).issubset(DEPLOYABLES.values()),
                "Release change identity is invalid")
        seen.add(source)
        history.position(source)
    changes = durable_baselines(sorted(queue["changes"], key=lambda change: history.position(change["source"])),
                                pending, finals, history)
    newest = {name: change["source"] for change in changes for name in change["deployables"]}
    current_event = queue.get("event_source") == queue["head"] == history.head
    fresh = current_event and attempt == 1
    owners, busy = {}, set()
    group_sources = [newest[DEPLOYABLES[key]] for key in GROUP if DEPLOYABLES[key] in newest]
    transition = queue.get("contract_transition")
    group_tip = max(group_sources, key=history.position, default=None) if transition else None
    inventory = pending + [tag["receipt"]["identity"] for tag in finals]
    # A successor claims its complete group atomically. Once its newest source
    # has a reservation or final, replaying the queue cannot take ownership again.
    new_group_source = group_tip is not None and not any(
        item["component"] in GROUP and item["source"] == group_tip for item in inventory)
    for item in pending:
        if item["component"] not in DEPLOYABLES or DEPLOYABLES[item["component"]] not in newest:
            continue
        if source_is_retired(item["component"], item["source"]):
            continue
        # Check the latest durable Web owner even when a newer source selects
        # Web. Its failed publication can require the current publisher policy.
        # In other lanes only duplicate work for the same source needs a lookup.
        if (item["source"] != newest[DEPLOYABLES[item["component"]]]
                and not (current_event and item["component"] == "web")):
            continue
        if new_group_source and item["component"] in GROUP and item["source"] != group_tip:
            # A sibling source moves only with an actual group publication.
            # Defer it to the atomic group plan without waiting for its writer.
            busy.add(item["component"])
            continue
        owner = (item["run_id"], item["run_attempt"])
        if owner == (run_id, attempt):
            continue
        candidates = [value for value in inventory if value["component"] == item["component"]]
        # Use the same durable fence as publication. Queue intent alone cannot
        # revoke a writer between its last check and registry copy.
        if item["source"] not in history.positions or any(
                (value["source"] in history.positions
                 and history.position(value["source"]) > history.position(item["source"]))
                or version_tuple(value["version"]) > version_tuple(item["version"]) for value in candidates):
            continue
        owners.setdefault(owner, []).append(item)

    final_names = {tag["name"] for tag in finals}

    def owner_state(items):
        item = items[0]
        mark(item["component"], "owner-read")
        run = owner_attempt(api, item)
        active = run is not None and run["status"] != "completed"
        web = next((item for item in items if item["component"] == "web"
                    and "cma-web/v" + item["version"] not in final_names), None)
        outcome = None
        if (run is not None and current_event and web is not None
                and (active or web["source"] != newest[DEPLOYABLES["web"]])):
            outcome = web_finalizer_outcome(api, web)
        failed = set()
        if (fresh and run and run.get("head_sha") in history.positions and any(
                row["source"] != history.head and
                DEPLOYABLES[row["component"]] + "/v" + row["version"] not in final_names
                for row in items)):
            failed = failed_publications(api, run, item)
        return active, web, outcome, run is not None, failed

    to_reconcile, web_outcomes = [], {}
    failed_claims = set()
    states = parallel_read(owner_state, owners.values())
    for items, (active, web, outcome, known, failed) in zip(owners.values(), states):
        for item in items:
            selected = item["source"] == newest[DEPLOYABLES[item["component"]]]
            if not selected and (item != web or outcome is None):
                continue
            if active and (item != web or outcome is None):
                busy.add(item["component"])
            elif DEPLOYABLES[item["component"]] + "/v" + item["version"] not in final_names:
                to_reconcile.append(item)
                if selected and item["source"] != history.head and item["component"] in failed:
                    failed_claims.add(pending_name(item))
                if current_event and known and item == web:
                    web_outcomes[pending_name(item)] = outcome
    if transition and not new_group_source and busy & GROUP:
        # A partial resume would make group completion replace a live publisher.
        # Leave every peer to that owner while independent components proceed.
        busy.update(GROUP)
    failed_web, held = [], set()
    settled = parallel_read(reservations.final_after_owner, to_reconcile) if to_reconcile else []
    for item, tag in zip(to_reconcile, settled):
        if tag is not None:
            finals.append(tag)
            continue
        name = pending_name(item)
        if name in failed_claims:
            held.add(item["component"])
            continue
        if name not in web_outcomes:
            continue
        outcome = web_outcomes[name] or web_finalizer_outcome(api, item)
        # Successful Finalize proves a final exists. A pending-only advertisement
        # at this point is stale, so use the existing transient allocation retry.
        require(outcome != "success", "Terminal reservation settlement is uncertain")
        if outcome is not None:
            failed_web.append(item["source"])
    # A failed publication owes a release, even at a successor with zero new Web
    # changes. Build that successor with its current publication policy.
    if failed_web and "web" not in busy:
        final_sources = {tag["target"] for tag in finals if tag["receipt"]["identity"]["component"] == "web"}
        if any(source not in final_sources for source in failed_web):
            changes = include_web_head(api, changes, history.head)
            newest[DEPLOYABLES["web"]] = history.head
    latest = {}
    for tag in sorted(finals, key=lambda tag: history.position(tag["target"])):
        receipt = tag["receipt"]
        latest[receipt["identity"]["component"]] = receipt
    # A deployment can finish while this run is waiting for its allocator or
    # reading Git inventory. Check outcomes only for finals this pass can resume.
    recoverable = any(component not in busy and newest.get(DEPLOYABLES[component]) == receipt["source"]
                      for component, receipt in latest.items())
    verified = proven_components(read_proofs(), latest, history) if recoverable else set()
    if fresh and failed_writers:
        for key, writer in failed_writers.items():
            if (key in latest and latest[key]["source"] != history.head
                    and newest.get(DEPLOYABLES[key]) == latest[key]["source"]
                    and failed_final(api, history, writer, latest[key])):
                held.add(key)
    if transition and held & GROUP:
        # Refuse to split an atomic transition. A new group source still
        # takes its peers with it, including any previously failed member.
        if (new_group_source or history.head in group_sources or any(
                key not in latest or latest[key]["source"] != newest.get(DEPLOYABLES[key])
                for key in GROUP - held)):
            held -= GROUP
        else:
            held.update(GROUP)
    actions, needed_prs = [], {}
    for change in changes:
        source, tree, deployables = (change[key] for key in ("source", "tree", "deployables"))
        if not deployables:
            continue
        published = [tag["receipt"] for tag in finals if tag["target"] == source]
        for component, name in DEPLOYABLES.items():
            if name not in deployables or source != newest[name] or component in busy or component in held:
                continue
            # Keep the retired source in newest to prevent an implicit fallback
            # to its predecessor. An eligible successor may release normally.
            if source_is_retired(component, source):
                continue
            stored = [item for item in pending if item["component"] == component]
            stored += [tag["receipt"]["identity"] for tag in finals
                       if tag["receipt"]["identity"]["component"] == component]
            # Legacy reservations whose sources left history still burn versions,
            # but cannot establish a source ordering or authorize publication.
            if any(item["source"] in history.positions
                   and history.position(item["source"]) > history.position(source) for item in stored):
                continue
            existing = [receipt for receipt in published if receipt["identity"]["component"] == component]
            require(len(existing) <= 1, "Source already has conflicting final versions")
            if existing:
                # Finalization proves which bytes exist. Only a matching
                # controller result proves that the latest writer applied them.
                receipt = existing[0]
                if (latest[component] == receipt and component not in verified
                        and (source == queue.get("event_source") or current_event)
                        and all(version_tuple(row["version"]) <= version_tuple(receipt["identity"]["version"])
                                for row in stored)):
                    jobs.append({"component": component, "mode": "resume", "receipt": existing[0]})
                continue
            needed_prs.setdefault(source, (component, published))
            actions.append((component, source, tree))

    def read_pr(source):
        component, published = needed_prs[source]
        mark(component, "merged-pr")
        pr = merged_pr(source, api.request)
        return pr["number"], published[0]["identity"]["bump"] if published else label_level(pr)

    provenance = dict(zip(needed_prs, parallel_read(read_pr, needed_prs)))
    for component, source, tree in actions:
        pr, level = provenance[source]
        value = next_reservation(component, source, tree, pr, level, run_id, attempt, finals, pending)
        mark(component, "reserve")
        require(reservations.insert(value), "Allocation reservation collision")
        pending.append(value)
        jobs.append({"component": component, "mode": "publish", "reservation": value})
    # Queued sources without reservations are superseded. Existing versions
    # stay burned, and only the selected source supplies each new bump.
    complete = complete_group(transition, jobs, changes, api, reservations, finals, pending, run_id, attempt)
    grouped = [{"component": key, **({"contract_transition": transition} if complete and key in GROUP else {}),
                "tasks": canonical([job for job in jobs if job["component"] == key])}
               for key in DEPLOYABLES if any(job["component"] == key for job in jobs)]
    mark("all", "planned")
    return {"include": grouped}


def include_web_head(api, changes, head):
    rows = {row["source"]: row for row in changes}
    if head in rows:
        row = rows[head]
        rows[head] = dict(row, deployables=sorted({*row["deployables"], DEPLOYABLES["web"]}))
    else:
        commit = api.request("git/commits/" + head)
        tree = commit.get("tree", {}).get("sha") if isinstance(commit, dict) and isinstance(commit.get("tree"), dict) else None
        require(isinstance(commit, dict) and commit.get("sha") == head and matches(r"[0-9a-f]{40}", tree),
                "Release change identity is invalid")
        rows[head] = {"source": head, "tree": tree, "deployables": [DEPLOYABLES["web"]]}
    return list(rows.values())


def main(argv=()):
    env, argv = os.environ, list(argv)
    if argv == ["--require-settled"]:
        return require_settled(env.get("CD_ALLOCATION_REFUSED"), env.get("CD_ALLOCATION_SITE"))
    if argv:
        report("step", "refused", subject="allocation")
        return 1
    def operation(_masker):
        event_identity(env)
        require(env["GITHUB_EVENT_NAME"] == "push", "Version allocation only accepts develop pushes")
        queue = json.loads(env["CD_QUEUE"])
        require(isinstance(queue, dict) and matches(r"[0-9a-f]{40}", queue.get("event_source"))
                and queue["event_source"] == env["GITHUB_SHA"], "Release queue is invalid")
        matrix = allocate_attempts(queue, env, mark, mark.retry)
        mark("all", "complete")
        output(env, "matrix", canonical(matrix))
        output(env, "changed", "true" if matrix["include"] else "false")
        return True
    with allocation_progress() as mark:
        return run_allocation(operation, env)


def allocate_attempts(queue, env, mark, retry, *, sleep=time.sleep, rand=random.random):
    """Allocate, once more after a transient refusal raised before the push started."""
    for attempt in range(1, ALLOCATION_ATTEMPTS + 1):
        io = AllocationIO()
        try:
            matrix = allocate_current(queue, env, io, mark)
            io.remaining()
            return matrix
        except Refusal as error:
            code = refusal_code(error)
            requested = ci_retry.requested_wait(error) or 0
            # Once the push has started, the remote may hold this attempt's
            # refs: settlement and the gate decide, as for every other stop.
            if (attempt == ALLOCATION_ATTEMPTS or io.push_started or code not in RETRIED_CODES
                    or requested > RETRY_WAIT_SECONDS[1]):
                raise
        low, high = RETRY_WAIT_SECONDS
        wait = max(low + (high - low) * rand(), requested)
        retry(code, attempt + 1, ALLOCATION_ATTEMPTS, wait)
        sleep(wait)


def allocate_current(queue, env, io, mark):
    # A lost race proves another atomic allocation completed. Only then may we
    # plan a distinct transaction, from a fresh history and complete inventory.
    require(matches(r"[0-9a-f]{40}", queue.get("head")) and isinstance(queue.get("changes"), list),
            "Release queue is invalid")
    if queue["event_source"] != queue["head"]:
        mark("all", "stale-source")
        return {"include": []}
    def read_proofs():
        return available_proofs(env.get("GH_TOKEN"), env["CD_STAGING_ENVIRONMENT"], failed=failed_writers)
    api = GitHub(env.get("GH_TOKEN"), io)
    while True:
        io.remaining()
        reservations = Reservations(api, env.get("CD_TAG_PUSH_TOKEN"), Path.cwd(), io,
                                    read_token=env["GH_TOKEN"], mark=mark)
        if not reservations.load(event_source=queue["event_source"]):
            mark("all", "stale-source")
            return {"include": []}
        failed_writers = {}
        matrix = allocate_queue(queue, SnapshotAPI(api, reservations), reservations,
                                int(env["GITHUB_RUN_ID"]), int(env["GITHUB_RUN_ATTEMPT"]),
                                read_proofs=read_proofs, failed_writers=failed_writers, mark=mark)
        try:
            reservations.commit()
        except AllocationConflict:
            mark("all", "replan")
            continue
        return matrix


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
