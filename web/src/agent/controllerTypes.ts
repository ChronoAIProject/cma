import type { Input, StopAction, StopState } from './live';
import type { StopRequestResult } from './useStopCommands';
import type { AgentSummary } from '../api/types';
import type { AgentLoadLineage, ReadyAgent } from './loadAgent';
import type {
  useSandboxInput,
  SandboxInputAvailability,
  SandboxResourceAvailability,
} from './sandboxInput';
import type { MessageCommands } from './useAgentMessages';
import type { SelectedRetiredAgent } from '../useDeletionNoticeReconciliation';
import type { RetainedAgentRead } from './retainedHistory';
import type { SetupAuthority } from './usePreparation';

export type AgentResourceState =
  | { readonly status: 'idle' }
  | { readonly status: 'loading' }
  | {
      readonly status: 'error';
      readonly message?: string;
      readonly retryAt?: number;
      readonly workspaceUnavailable?: boolean;
    }
  | ({ readonly status: 'ready' } & ReadyAgent);

export type AgentCommand = 'interrupt' | 'approval' | 'restart';
export type ApprovalDecision = 'allow' | 'deny' | 'abort';

export interface AgentController {
  readonly retained?: RetainedAgentRead;
  readonly applyAgentTitle?: (title: string) => void;
  /** The messages of this tab and those that wait. */
  readonly input: Input;
  /** The list of the messages that wait may be out of date. */
  readonly listUnreadable?: boolean;
  readonly messages: MessageCommands;
  /** An approval or a Stop has no answer yet. */
  readonly pendingControl?: boolean;
  readonly controlNotice?: string;
  readonly controlsUnavailable?: boolean;
  /** Everything about stopping the running response. */
  readonly stop: StopState;
  readonly controlBaselineReady?: boolean;
  readonly recoverPending?: () => Promise<void>;
  readonly state: AgentResourceState;
  readonly inputAvailability: SandboxInputAvailability;
  readonly resourceAvailability: SandboxResourceAvailability;
  readonly progressObservation?: ReturnType<typeof useSandboxInput>['progressObservation'];
  readonly setupAuthority?: SetupAuthority;
  readonly pending?: AgentCommand;
  readonly actionError?: string;
  readonly streamError?: string;
  readonly reload: () => void;
  /** Another account answers now, whoever has learned that. Ends the page. */
  readonly accountChanged: () => void;
  readonly refreshDetail: () => void;
  readonly clearActionError: () => void;
  readonly interrupt: () => Promise<void>;
  readonly interruptForControl?: () => Promise<StopRequestResult>;
  /** The step the Stop state offers beside its text. */
  readonly continueStop?: (action: StopAction) => Promise<void>;
  readonly approve: (approvalId: string, decision: ApprovalDecision) => Promise<void>;
  readonly restart?: () => Promise<void>;
}

export interface AgentControllerOptions {
  readonly selectedRetired?: SelectedRetiredAgent;
  readonly authEpoch?: number;
  readonly viewerId?: string;
  readonly suspended?: boolean;
  readonly authorizedLineage?: AgentLoadLineage;
  readonly summary?: AgentSummary;
  readonly onHierarchyChange?: () => void;
}
