import { retainAgentDraftOwner } from '../agent/draftIdentity';
import { clearAgentTransport } from '../agent/transport/journal';
import { clearFatherDraftLink } from '../bots/fatherDraft';
import { retainTaskViewer } from '../create/taskIdentity';
import { releaseNavigationGuard } from '../routing/navigationGuard';
import { clearNewChannelDraft } from '../services/channelForm/newChannelDraft';
import { clearPersistedOnSignOut, retainPersistedOwner, tabStorage } from '../state/persisted';
import { retainPreparationDraftOwner } from '../state/preparationDraftIdentity';
import { resetVerifiedHandoffOwner, retainVerifiedHandoffOwner } from '../state/verifiedHandoff';

export function retainVerifiedTabOwner(owner: string) {
  retainAgentDraftOwner(owner);
  retainPersistedOwner(owner);
  if (retainVerifiedHandoffOwner(owner)) clearFatherDraftLink();
  retainPreparationDraftOwner(owner);
  retainTaskViewer(owner);
}

export function clearSignedOutTab() {
  releaseNavigationGuard();
  resetVerifiedHandoffOwner();
  clearFatherDraftLink();
  clearPersistedOnSignOut();
  retainTaskViewer();
  retainAgentDraftOwner();
  retainPreparationDraftOwner();
  clearNewChannelDraft();
  try {
    clearAgentTransport(tabStorage());
  } catch {
    // A storage failure must not keep the protected view mounted.
  }
}
