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
import type { StopState } from './live';
import type { ComposerSuggestionEditorHandle } from './ComposerSuggestionEditor';
import type { FirstTextSend } from './useFirstTextSend';
import type { WaitingPress } from './usePreparedPress';

/** What the owner of the message box wants to know, and has to tell, about one press. */
export interface MessagePress {
  /** Whether the text is the one in the message box, and not a ready one beside it. */
  readonly fromBox: boolean;
  /** Whether the message box still has the text that was pressed. Always, if it never was there. */
  readonly current: () => boolean;
  /** The message is in the record of the tab, so its text leaves the message box. */
  readonly saved: () => void;
  /** The accounts, if the press has already checked them. */
  readonly verified?: ConnectionReport;
}

export interface ComposerProps {
  readonly fundingBlocked?: boolean;
  readonly rechecking?: boolean;
  readonly editorRef?: RefObject<ComposerSuggestionEditorHandle | null>;
  readonly suggestionScope?: string;
  readonly draft?: AgentDraft;
  readonly availableCommands?: readonly SessionCommand[];
  readonly settings?: (statusSlot: HTMLDivElement | null) => ReactNode;
  readonly steeringMode?: SteeringMode | 'send';
  readonly onSteeringModeChange?: (mode: SteeringMode) => void;
  readonly status: AgentStatus;
  readonly onRestart?: () => Promise<void>;
  readonly pausedNotice?: string;
  readonly running: boolean;
  readonly queueWhileRunning?: boolean;
  readonly queueWhileStarting?: boolean;
  readonly controlsUnavailable?: boolean;
  /** Without one, a running response can be stopped. */
  readonly stop?: StopState;
  /** The conversation shows the Stop status beside the reply. */
  readonly stopShownAtReply?: boolean;
  readonly inputAvailability: SandboxInputAvailability;
  readonly busy: boolean;
  /** A press has not ended yet, so no other one is taken. The response can still be stopped. */
  readonly sending?: boolean;
  /** That press waits, because the settings or the accounts are checked first. */
  readonly waiting?: WaitingPress;
  readonly quickMessages?: readonly TriggerQuickMessage[];
  readonly uploadAttachment?: UploadAttachment;
  readonly attachmentMedia?: MessageMediaAccess;
  readonly firstTextSend?: FirstTextSend;
  readonly onSend: (content: string, press: MessagePress) => void;
  /**
   * The keyboard has pressed Send, so the box has the focus until there is an answer (`true`), or
   * the person uses the box again (`false`).
   */
  readonly onFocusHeld?: (held: boolean) => void;
  readonly onStop: () => Promise<void> | void;
  readonly onReload?: () => void;
}
