import type { CmaWebClient } from '../api/client';
import type { AppRoute } from '../routing/routes';
import type { useTaskExperience } from '../taskExperience';
import type { useSandboxCapacity } from '../sandbox/useSandboxCapacity';
import type { useTaskCreationSupport } from './useTaskCreationSupport';
import type { TaskHomeOverview } from './TaskHomeLayout';

export interface TaskHomeChecks {
  readonly policy: ReturnType<typeof useTaskExperience>;
  readonly support: ReturnType<typeof useTaskCreationSupport>;
}

export interface TaskHomeProps {
  readonly client: CmaWebClient;
  readonly viewerId?: string;
  readonly workspaceId?: string;
  readonly workspaceLabel?: string;
  readonly sandboxId?: string;
  readonly sandboxLabel?: string;
  readonly canCreateSandbox: boolean;
  readonly onCreated: (route: AppRoute) => void;
  readonly home?: TaskHomeOverview;
  readonly checks?: TaskHomeChecks;
  readonly initialReadsPending?: boolean;
  readonly onComposerReady?: (target: HTMLTextAreaElement | null) => void;
  readonly onCloseManual?: () => void;
}

export type TaskHomeWithCapacity = TaskHomeProps & {
  readonly capacity: ReturnType<typeof useSandboxCapacity>;
};
