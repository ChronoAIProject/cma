import { retainAgentDraftOwner } from './agent/draftIdentity';
import { clearAgentTransport } from './agent/transport/journal';
import type { TabCleanup } from './auth/tabRecovery';
import { clearFatherDraftLink } from './bots/fatherDraft';
import { clearConnectionPreparations } from './connections/preparation';
import { retainTaskViewer } from './create/taskIdentity';
import { clearNewChannelDraft } from './services/channelForm/newChannelDraft';
import { clearAgentFeedbackRecovery } from './state/agentRecovery';
import { clearDocumentDrafts } from './state/documents';

/** Loaded with the entry so that sign-out reaches features this tab has never opened. */
export const tabCleanup: TabCleanup = {
  retainAgentDraftOwner,
  retainTaskViewer,
  clearAgentFeedbackRecovery,
  clearAgentTransport,
  clearConnectionPreparations,
  clearDocumentDrafts,
  clearFatherDraftLink,
  clearNewChannelDraft,
};
