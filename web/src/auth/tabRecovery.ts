import { clearUsageReports } from '../data/usage/reportCache';
import { releaseNavigationGuard } from '../routing/navigationGuard';
import { clearDeletionNoticeRecovery } from '../state/deletionNotice';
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

/**
 * Cleanup owned by features, supplied by the entry module. Every function is required: a feature
 * that has never been opened can still have records in this tab.
 */
export interface TabCleanup {
  readonly retainAgentDraftOwner: (owner?: string) => void;
  readonly retainTaskViewer: (owner?: string) => void;
  readonly clearAgentFeedbackRecovery: () => void;
  readonly clearAgentTransport: (storage: Storage) => void;
  readonly clearConnectionPreparations: () => void;
  readonly clearDocumentDrafts: () => void;
  readonly clearFatherDraftLink: () => void;
  readonly clearNewChannelDraft: () => void;
}

let verifiedOwner: string | undefined;

export function retainVerifiedTabOwner(owner: string, cleanup: TabCleanup) {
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
    clearMemoryRecovery(cleanup);
    clearTransportRecovery(cleanup);
    clearPersistedOnOwnerChange(noticeVerified && !signedOutElsewhere);
    if (replaced && !signedOutElsewhere) cleanup.clearFatherDraftLink();
  }
  cleanup.retainAgentDraftOwner(owner);
  retainPersistedOwner(owner);
  if (retainVerifiedHandoffOwner(owner)) cleanup.clearFatherDraftLink();
  retainPreparationDraftOwner(owner);
  cleanup.retainTaskViewer(owner);
  verifiedOwner = owner;
  try {
    const scope = tabRecoveryScope();
    if (scope) tabStorage().setItem(recoveryOwnerNoticeKey, JSON.stringify(scope.signOutNotice));
  } catch {
    console.warn('Could not retain the verified tab recovery scope.');
  }
}

export function clearSignedOutTab(cleanup: TabCleanup) {
  verifiedOwner = undefined;
  releaseNavigationGuard();
  resetVerifiedHandoffOwner();
  cleanup.clearFatherDraftLink();
  clearMemoryRecovery(cleanup);
  clearTransportRecovery(cleanup);
  clearPersistedOnSignOut();
  cleanup.retainTaskViewer();
  cleanup.retainAgentDraftOwner();
  retainPreparationDraftOwner();
  cleanup.clearNewChannelDraft();
}

function clearMemoryRecovery(cleanup: TabCleanup) {
  clearDeletionNoticeRecovery();
  cleanup.clearDocumentDrafts();
  cleanup.clearAgentFeedbackRecovery();
  clearUsageReports();
  cleanup.clearConnectionPreparations();
}

function clearTransportRecovery(cleanup: TabCleanup) {
  try {
    cleanup.clearAgentTransport(tabStorage());
  } catch {
    // A storage failure must not keep the protected view mounted.
  }
}
