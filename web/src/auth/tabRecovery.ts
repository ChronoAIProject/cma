import { retainAgentDraftOwner } from '../agent/draftIdentity';
import { clearAgentTransport } from '../agent/transport/journal';
import { clearFatherDraftLink } from '../bots/fatherDraft';
import { clearConnectionPreparations } from '../connections/preparation';
import { retainTaskViewer } from '../create/taskIdentity';
import { clearUsageReports } from '../data/reportCache';
import { releaseNavigationGuard } from '../routing/navigationGuard';
import { clearNewChannelDraft } from '../services/channelForm/newChannelDraft';
import { clearAgentFeedbackRecovery } from '../state/agentRecovery';
import { clearDocumentDrafts } from '../state/documents';
import {
  clearPersistedOnOwnerChange,
  clearPersistedOnSignOut,
  retainPersistedOwner,
  tabStorage,
} from '../state/persisted';
import { retainPreparationDraftOwner } from '../state/preparationDraftIdentity';
import { tabRecoveryScope } from '../state/recoveryScope';
import { resetVerifiedHandoffOwner, retainVerifiedHandoffOwner } from '../state/verifiedHandoff';

const noticeKey = 'cma:recovery-owner-notice';
let verifiedOwner: string | undefined;

export function retainVerifiedTabOwner(owner: string) {
  const memoryReplaced = verifiedOwner !== undefined && verifiedOwner !== owner;
  let replaced = false;
  let signedOutElsewhere = false;
  try {
    const previous = tabRecoveryScope();
    const notice = tabStorage().getItem(noticeKey);
    replaced = previous.owner !== null && previous.owner !== owner;
    signedOutElsewhere = notice !== null && notice !== JSON.stringify(previous.signOutNotice);
  } catch {
    // If owner continuity cannot be established, retire the previous tab state.
    replaced = true;
  }
  if (signedOutElsewhere) {
    clearSignedOutTab();
  } else {
    if (memoryReplaced || replaced) clearMemoryRecovery();
    if (replaced) {
      clearTransportRecovery();
      clearPersistedOnOwnerChange();
      clearFatherDraftLink();
    }
  }
  retainAgentDraftOwner(owner);
  retainPersistedOwner(owner);
  if (retainVerifiedHandoffOwner(owner)) clearFatherDraftLink();
  retainPreparationDraftOwner(owner);
  retainTaskViewer(owner);
  verifiedOwner = owner;
  try {
    tabStorage().setItem(noticeKey, JSON.stringify(tabRecoveryScope().signOutNotice));
  } catch {
    console.warn('Could not retain the verified tab recovery scope.');
  }
}

export function clearSignedOutTab() {
  verifiedOwner = undefined;
  releaseNavigationGuard();
  resetVerifiedHandoffOwner();
  clearFatherDraftLink();
  clearMemoryRecovery();
  clearTransportRecovery();
  clearPersistedOnSignOut();
  retainTaskViewer();
  retainAgentDraftOwner();
  retainPreparationDraftOwner();
  clearNewChannelDraft();
}

function clearMemoryRecovery() {
  clearDocumentDrafts();
  clearAgentFeedbackRecovery();
  clearUsageReports();
  clearConnectionPreparations();
}

function clearTransportRecovery() {
  try {
    clearAgentTransport(tabStorage());
  } catch {
    // A storage failure must not keep the protected view mounted.
  }
}
