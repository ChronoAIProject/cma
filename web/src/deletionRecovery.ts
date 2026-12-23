import { deleteMayHaveBeenSent, blockedBeforeDelete } from './agent/stopDeletion';
import type { DeletionRequest } from './deletion';
import { browserStorage } from './state/persisted';

export function deletionStorageKey(viewerId: string): string {
  return `cma:deletion:${viewerId}`;
}

function requestPrefix(viewerId: string): string {
  return `cma:deletion-requests:${encodeURIComponent(viewerId)}:`;
}

function combinedPrefix(viewerId: string): string {
  return `cma:stop-delete:v1:${encodeURIComponent(viewerId)}:`;
}

function uncertaintyKey(viewerId: string, requestKey: string, step: 'stop' | 'delete'): string {
  return `cma:deletion-uncertain:${encodeURIComponent(viewerId)}:${encodeURIComponent(requestKey)}:${step}`;
}

function uncertaintyStep(request: DeletionRequest): 'stop' | 'delete' {
  return request.stop && !deleteMayHaveBeenSent(request) ? 'stop' : 'delete';
}

function restoreUncertainty(viewerId: string, request: DeletionRequest): DeletionRequest {
  const step = uncertaintyStep(request);
  if (request.accepted || (step === 'stop' && request.stop?.phase === 'accepted')) return request;
  const uncertain = browserStorage().getItem(uncertaintyKey(viewerId, request.key, step));
  return uncertain === JSON.stringify([request.action, request.stop?.key])
    ? { ...request, uncertainWrite: true }
    : request;
}

function decode(raw: string | null, combined = false): DeletionRequest | undefined {
  try {
    const stored = JSON.parse(raw ?? 'null');
    if (combined && stored?.version !== 1) return undefined;
    const value = (combined ? stored.request : stored) as DeletionRequest | null;
    if (
      value == null ||
      typeof value.key !== 'string' ||
      value.key.length === 0 ||
      value.key.length > 128 ||
      typeof value.accepted !== 'boolean' ||
      (value.deleteSent !== undefined && typeof value.deleteSent !== 'boolean')
    )
      return undefined;
    const { retryAfterAt, uncertainWrite, ...request } = value;
    const validDelay =
      retryAfterAt === null ||
      (typeof retryAfterAt === 'number' &&
        Number.isSafeInteger(retryAfterAt) &&
        retryAfterAt > 0 &&
        retryAfterAt - Date.now() <= 2_147_483_647);
    const action = value.action;
    const stop = value.stop;
    if (combined !== (stop !== undefined)) return undefined;
    if (
      stop !== undefined &&
      (action?.kind !== 'delete_agent' ||
        stop === null ||
        typeof stop.key !== 'string' ||
        stop.key.length === 0 ||
        stop.key.length > 128 ||
        stop.key === value.key ||
        !['requested', 'accepted', 'blocked'].includes(stop.phase) ||
        ![stop.sandboxId, stop.workspaceId, stop.worktreeId].every(
          (id) => typeof id === 'string' && /^[a-zA-Z0-9_-]{1,128}$/.test(id),
        ))
    )
      return undefined;
    const id =
      action?.kind === 'delete_sandbox'
        ? action.sandboxId
        : action?.kind === 'remove_workspace'
          ? action.workspaceId
          : action?.kind === 'delete_agent'
            ? action.agentId
            : undefined;
    if (typeof id !== 'string' || !/^[a-zA-Z0-9_-]{1,128}$/.test(id)) return undefined;
    if (request.accepted) return request;
    return {
      ...request,
      ...(validDelay ? { retryAfterAt } : {}),
      ...(uncertainWrite === true ? { uncertainWrite } : {}),
    };
  } catch {
    return undefined;
  }
}

export function restoreDeletions(viewerId: string): readonly DeletionRequest[] {
  try {
    const requests = new Map<string, DeletionRequest>();
    const legacy = decode(localStorage.getItem(deletionStorageKey(viewerId)));
    if (legacy) requests.set(legacy.key, legacy);
    const prefix = requestPrefix(viewerId);
    const combined = combinedPrefix(viewerId);
    for (let index = 0; index < localStorage.length; index++) {
      const key = localStorage.key(index);
      const namespace = key?.startsWith(prefix)
        ? prefix
        : key?.startsWith(combined)
          ? combined
          : undefined;
      if (key === null || namespace === undefined) continue;
      const request = decode(localStorage.getItem(key), namespace === combined);
      if (request && key === `${namespace}${encodeURIComponent(request.key)}`)
        requests.set(request.key, request);
    }
    return [...requests.values()].map((request) => restoreUncertainty(viewerId, request));
  } catch {
    return [];
  }
}

export function restoreDeletion(viewerId: string): DeletionRequest | undefined {
  const requests = restoreDeletions(viewerId);
  return requests.find((request) => !request.accepted) ?? requests.at(-1);
}

export function sameDeletionRequest(left: DeletionRequest, right: DeletionRequest): boolean {
  return (
    left.key === right.key &&
    JSON.stringify(left.action) === JSON.stringify(right.action) &&
    (left.stop === undefined) === (right.stop === undefined) &&
    (!right.stop ||
      (['key', 'sandboxId', 'workspaceId', 'worktreeId'] as const).every(
        (field) => left.stop?.[field] === right.stop?.[field],
      ))
  );
}

export function matchingDeletion(
  viewerId: string,
  expected: DeletionRequest,
): DeletionRequest | undefined {
  return restoreDeletions(viewerId).find((retained) => sameDeletionRequest(retained, expected));
}

export function sameDeletionStep(left: DeletionRequest, right: DeletionRequest): boolean {
  return (
    sameDeletionRequest(left, right) && deleteMayHaveBeenSent(left) === deleteMayHaveBeenSent(right)
  );
}

function withoutRetryState(request: DeletionRequest): DeletionRequest {
  const receipt = { ...request };
  delete receipt.retryAfterAt;
  delete receipt.uncertainWrite;
  return receipt;
}

export function persistDeletion(viewerId: string, request: DeletionRequest): DeletionRequest {
  const retained = matchingDeletion(viewerId, request);
  if (retained?.accepted) return retained;
  if (retained && !request.accepted) {
    const wasDeleting = deleteMayHaveBeenSent(retained);
    const isDeleting = deleteMayHaveBeenSent(request);
    const sendingStop = request.stop?.phase === 'requested' && !isDeleting;
    if (
      (wasDeleting && !isDeleting) ||
      (blockedBeforeDelete(retained) && request.stop?.phase !== 'blocked') ||
      (retained.stop?.phase === 'accepted' && sendingStop)
    )
      return retained;
    if (
      retained.uncertainWrite &&
      wasDeleting === isDeleting &&
      (isDeleting || request.stop?.phase !== 'accepted')
    )
      request = { ...request, uncertainWrite: true };
  }
  try {
    if (request.accepted) request = withoutRetryState(request);
    // A concurrent refusal can replace the receipt but cannot erase this step's uncertainty.
    if (request.uncertainWrite && !request.accepted) {
      browserStorage().setItem(
        uncertaintyKey(viewerId, request.key, uncertaintyStep(request)),
        JSON.stringify([request.action, request.stop?.key]),
      );
    }
    if (request.stop) {
      localStorage.setItem(
        `${combinedPrefix(viewerId)}${encodeURIComponent(request.key)}`,
        JSON.stringify({ version: 1, request }),
      );
      return request;
    }
    localStorage.setItem(
      `${requestPrefix(viewerId)}${encodeURIComponent(request.key)}`,
      JSON.stringify(request),
    );
    const legacy = decode(localStorage.getItem(deletionStorageKey(viewerId)));
    if (!legacy || legacy.key === request.key)
      localStorage.setItem(deletionStorageKey(viewerId), JSON.stringify(request));
  } catch {
    // Browser recovery is optional; the mounted dialog retains the original key.
  }
  return request;
}

export function forgetDeletion(viewerId: string, key: string): void {
  try {
    browserStorage().removeItem(uncertaintyKey(viewerId, key, 'stop'));
    browserStorage().removeItem(uncertaintyKey(viewerId, key, 'delete'));
    localStorage.removeItem(`${requestPrefix(viewerId)}${encodeURIComponent(key)}`);
    localStorage.removeItem(`${combinedPrefix(viewerId)}${encodeURIComponent(key)}`);
    if (decode(localStorage.getItem(deletionStorageKey(viewerId)))?.key === key)
      localStorage.removeItem(deletionStorageKey(viewerId));
  } catch {
    // An accepted request can be observed again safely if storage is unavailable.
  }
}

export function acceptedDeletion(request: DeletionRequest): DeletionRequest {
  const receipt = { ...withoutRetryState(request), accepted: true };
  return request.action.kind === 'delete_agent'
    ? { ...receipt, acceptedAt: new Date().toISOString() }
    : receipt;
}

export function acknowledgeRetainedDeletion(viewerId: string, sent: DeletionRequest) {
  const retained = matchingDeletion(viewerId, sent);
  if (!retained || retained.deleteSent === false) return;
  return persistDeletion(viewerId, acceptedDeletion(retained));
}

export function acknowledgeRetainedStop(viewerId: string, sent: DeletionRequest) {
  const retained = matchingDeletion(viewerId, sent);
  if (retained?.stop?.phase !== 'requested' || retained.deleteSent !== false || retained.accepted)
    return;
  return persistDeletion(viewerId, {
    ...retained,
    retryAfterAt: undefined,
    uncertainWrite: undefined,
    stop: { ...retained.stop, phase: 'accepted' },
  });
}
