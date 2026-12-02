import type { ResourceViewsClient } from './client';
import type { ShareTarget } from './sharing';
import type { RetainedShareChange } from '../state/resourceRecovery';

export {
  forgetShareChange,
  matchesShareChange,
  readShareChanges,
  saveShareChange,
  type RetainedShareChange,
} from '../state/resourceRecovery';

export function sendShareChange(
  client: ResourceViewsClient,
  target: ShareTarget,
  change: RetainedShareChange,
  signal: AbortSignal,
) {
  const options = { signal, idempotencyKey: change.key };
  return change.revoked
    ? client.resourceAccess.revokeShare(
        target.kind,
        target.id,
        change.shareId,
        change.revision,
        options,
      )
    : client.resourceAccess.updateShare(
        target.kind,
        target.id,
        change.shareId,
        { expected_revision: change.revision, mode: change.mode },
        options,
      );
}
