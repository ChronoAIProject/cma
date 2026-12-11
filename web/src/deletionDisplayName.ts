import { ApiError } from '@cma/client';
import { DeletionBlocked } from './agent/stopDeletion';
import { protocolCopy } from './vocabulary/protocolCopy';

const displayName = /^[\p{L}\p{N}][\p{L}\p{M}\p{N} .’'\p{Pd}]*$/u;
const opaqueId = /\b(?:[a-f\d]{24}|[a-f\d]{32}|[a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12})\b/i;

/** Resource names may be generated identifiers or transport diagnostics. */
export function deletionDisplayName(
  name: string | undefined,
  id: string,
  fallback = 'Environment',
): string {
  const label = name?.trim() ?? '';
  if (
    !displayName.test(label) ||
    (id !== '' && label.toLowerCase().includes(id.toLowerCase())) ||
    /[a-z0-9_-]{32,}/i.test(label) ||
    opaqueId.test(label) ||
    /\b(?:agent|agt|sandbox|sbx|workspace|wsp|worktree|wkt)[-_][a-z0-9_]+\b/i.test(label) ||
    protocolCopy.test(label)
  )
    return fallback;
  return label;
}

export function deletionCommandError(error: unknown) {
  if (error instanceof DeletionBlocked) return error.message;
  if (error instanceof ApiError && [401, 403].includes(error.status))
    return 'Your current access does not allow this request.';
  return 'The request could not be confirmed. Check its current status.';
}
