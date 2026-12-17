import type { NavigationState } from '../shell/navigation';
import { taskPresentation } from '../shell/taskPresentation';
import { taskActivityOrder } from '../shell/taskGroups';
import { deletionDisplayName } from '../deletionDisplayName';
import type { TaskHomeProps } from './TaskHome.types';

export function taskContextPresentation({
  workspaceId,
  workspaceLabel,
  sandboxId,
  sandboxLabel,
}: Pick<TaskHomeProps, 'workspaceId' | 'workspaceLabel' | 'sandboxId' | 'sandboxLabel'>) {
  const id = workspaceId || sandboxId;
  if (!id) return undefined;
  const kind = workspaceId ? 'Workspace' : 'Sandbox';
  const name = deletionDisplayName(workspaceId ? workspaceLabel : sandboxLabel, id, '');
  const label = name ? `${kind} ${name}` : `this ${kind}`;
  return { label, subtitle: name ? `Creating in ${label}` : `In ${label}` };
}

export function taskCrewCards(navigation?: NavigationState) {
  if (navigation?.status !== 'ready') return [];
  return navigation.items
    .flatMap(({ sandbox, workspaces }) =>
      workspaces
        .filter((workspace) => workspace.status !== 'removed')
        .flatMap((workspace) =>
          workspace.agents.flatMap((agent) => {
            const presentation = taskPresentation(
              agent,
              sandbox,
              navigation.refreshError ? 'stale' : 'fresh',
            );
            return presentation ? [{ agent, sandbox, presentation }] : [];
          }),
        ),
    )
    .sort(
      (a, b) =>
        taskActivityOrder(b.agent) - taskActivityOrder(a.agent) ||
        a.agent.id.localeCompare(b.agent.id),
    );
}

export function selectTaskHomePresentation({
  navigation,
  scope,
  contextual = false,
  templateSelected = false,
  submitted = false,
}: {
  readonly navigation?: NavigationState;
  readonly scope?: string;
  readonly contextual?: boolean;
  readonly templateSelected?: boolean;
  readonly submitted?: boolean;
}) {
  const personal = !scope && !contextual;
  const crew = personal ? taskCrewCards(navigation).slice(0, 3) : [];
  const fresh = personal && navigation?.status === 'ready' && !navigation.refreshError;
  const first = crew[0]?.presentation;
  const commonStatus =
    first &&
    !first.parentNotice &&
    !first.group &&
    !['failed', 'needs_attention', 'waiting_approval', 'unknown'].includes(first.status) &&
    crew.every(
      ({ presentation }) =>
        presentation.status === first.status &&
        presentation.label === first.label &&
        !presentation.parentNotice &&
        !presentation.group,
    )
      ? first.label
      : undefined;
  return {
    crew,
    empty: fresh && crew.length === 0,
    commonStatus,
    templates: submitted ? 'hidden' : fresh && !templateSelected ? 'expanded' : 'menu',
  } as const;
}
