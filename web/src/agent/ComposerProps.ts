import type { ReactNode, RefObject } from 'react';
import type { AgentStatus } from '../api/types';
import type { AgentDraft } from './draft';
import type { SandboxInputAvailability } from './sandboxInput';
import type { TriggerQuickMessage } from '@cma/client';
import type { ConnectionReport } from '../connections/client';
import type { UploadAttachment } from './attachments';
import type { MessageMediaAccess } from './mediaSources';
import type { SessionCommand } from './slashCommands';
import type { SteeringMode } from './SteeringMode';
import type { ResponseControlAvailability } from './controlReadiness';
import type { ResponseStopState } from './ResponseStop';
import type { ComposerSuggestionEditorHandle } from './ComposerSuggestionEditor';
import type { FirstTextSend } from './useFirstTextSend';

export interface ComposerProps {
  readonly showFileSaveRecovery?: boolean;
  readonly fundingBlocked?: boolean;
  readonly editorRef?: RefObject<ComposerSuggestionEditorHandle | null>;
  readonly suggestionScope?: string;
  readonly draft?: AgentDraft;
  readonly availableCommands?: readonly SessionCommand[];
  readonly settings?: (statusSlot: HTMLDivElement | null) => ReactNode;
  /** Shared conversations retain the draft here until their direct input can run. */
  readonly beforeSend?: (() => Promise<boolean>) | null;
  readonly steeringMode?: SteeringMode | 'send';
  readonly onSteeringModeChange?: (mode: SteeringMode) => void;
  readonly status: AgentStatus;
  readonly onRestart?: () => Promise<void>;
  readonly pausedNotice?: string;
  readonly running: boolean;
  readonly queueWhileRunning?: boolean;
  readonly queueWhileStarting?: boolean;
  readonly starting?: boolean;
  readonly controlsUnavailable?: boolean;
  readonly responseControls?: ResponseControlAvailability;
  readonly responseStopState?: ResponseStopState;
  readonly requestPending?: boolean;
  readonly inputCoolingDown?: boolean;
  readonly acceptedMessage?: string;
  readonly acceptedSteeringMessage?: string;
  readonly acceptedInterruptionMessage?: string;
  readonly inputAvailability: SandboxInputAvailability;
  readonly busy: boolean;
  readonly quickMessages?: readonly TriggerQuickMessage[];
  readonly uploadAttachment?: UploadAttachment;
  readonly attachmentMedia?: MessageMediaAccess;
  readonly firstTextSend?: FirstTextSend;
  readonly onSend: (
    content: string,
    onAccepted: () => void,
    verified?: ConnectionReport,
  ) => Promise<void> | void;
  readonly onStop: () => Promise<void> | void;
  /** The interrupt request is pending; the active turn remains server-authoritative. */
  readonly stopping?: boolean;
}
