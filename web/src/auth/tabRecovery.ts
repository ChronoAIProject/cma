import { retainAgentDraftOwner } from '../agent/draftIdentity';
import { clearAgentTransport } from '../agent/transport/journal';
import { clearFatherDraftLink } from '../bots/fatherDraft';
import { retainTaskViewer } from '../create/taskIdentity';
import { releaseNavigationGuard } from '../routing/navigationGuard';
import { clearNewChannelDraft } from '../services/channelForm/newChannelDraft';
import { invalidateBotSetupDraft, retainBotSetupOwner } from '../state/botRecovery';
import { clearPersistedOnSignOut, retainPersistedOwner, tabStorage } from '../state/persisted';
import { retainPreparationDraftOwner } from '../state/preparationDraftIdentity';

export function retainVerifiedTabOwner(owner: string) {
  retainAgentDraftOwner(owner);
  if (retainBotSetupOwner(owner)) clearFatherDraftLink();
  retainPersistedOwner(owner);
  retainPreparationDraftOwner(owner);
}

export function clearSignedOutTab() {
  releaseNavigationGuard();
  invalidateBotSetupDraft();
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
