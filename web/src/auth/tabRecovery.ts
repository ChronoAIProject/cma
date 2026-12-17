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
import { clearDeletionNoticeRecovery } from '../state/deletionNotice';
import { clearFirstTaskFailureDismissals } from '../state/firstTaskFailureDismissal';
import {
  clearPersistedOnOwnerChange,
  clearPersistedOnSignOut,
  recoveryOwnerNoticeKey,
  retainPersistedOwner,
  tabStorage,
} from '../state/persisted';
import { retainPreparationDraftOwner } from '../state/preparationDraftIdentity';
import { tabRecoveryScope } from '../state/recoveryScope';
import { resetVerifiedHandoffOwner, retainVerifiedHandoffOwner } from '../state/verifiedHandoff';

let verifiedOwner: string | undefined;

export function retainVerifiedTabOwner(owner: string) {
  const memoryReplaced = verifiedOwner !== undefined && verifiedOwner !== owner;
  let replaced = memoryReplaced;
  let signedOutElsewhere = false;
  let noticeVerified = false;
  try {
    const previous = tabRecoveryScope();
    if (previous) {
      const notice = tabStorage().getItem(recoveryOwnerNoticeKey);
      replaced ||= previous.owner !== null && previous.owner !== owner;
      signedOutElsewhere = notice !== null && notice !== JSON.stringify(previous.signOutNotice);
      noticeVerified = notice === JSON.stringify(previous.signOutNotice);
    } else {
      replaced = true;
    }
  } catch {
    // If owner continuity cannot be established, retire the previous tab state.
    replaced = true;
  }
  if (signedOutElsewhere) {
    releaseNavigationGuard();
    resetVerifiedHandoffOwner();
  }
  if (signedOutElsewhere || replaced) {
    clearMemoryRecovery();
    clearTransportRecovery();
    clearPersistedOnOwnerChange(noticeVerified && !signedOutElsewhere);
    if (replaced && !signedOutElsewhere) clearFatherDraftLink();
  }
  retainAgentDraftOwner(owner);
  retainPersistedOwner(owner);
  if (retainVerifiedHandoffOwner(owner)) clearFatherDraftLink();
  retainPreparationDraftOwner(owner);
  retainTaskViewer(owner);
  verifiedOwner = owner;
  try {
    const scope = tabRecoveryScope();
    if (scope) tabStorage().setItem(recoveryOwnerNoticeKey, JSON.stringify(scope.signOutNotice));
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
  clearFirstTaskFailureDismissals();
  retainTaskViewer();
  retainAgentDraftOwner();
  retainPreparationDraftOwner();
  clearNewChannelDraft();
}

function clearMemoryRecovery() {
  clearDeletionNoticeRecovery();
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
