import { useState } from 'react';
import { useSandboxCapacity } from '../sandbox/useSandboxCapacity';
import { resourceScopeId } from '../data/sourceIdentity';
import { useTaskCreationSupport } from './useTaskCreationSupport';
import { useTaskExperience } from '../taskExperience';
import { TaskComposerLoading } from './TaskComposer';
import { TaskHomeContent } from './TaskHomeContent';
import type { TaskHomeProps, TaskHomeWithCapacity } from './TaskHome.types';

export type { TaskHomeProps } from './TaskHome.types';

export function TaskHome(props: TaskHomeProps) {
  const { client, viewerId, workspaceId, sandboxId } = props;
  const scope = JSON.stringify([resourceScopeId(client), viewerId, workspaceId, sandboxId]);
  return <TaskHomeScope key={scope} {...props} />;
}

function TaskHomeScope(props: TaskHomeProps) {
  const contextual = Boolean(props.workspaceId || props.sandboxId);
  const capacity = useSandboxCapacity(props.client, props.viewerId, !contextual);
  const pending =
    props.initialReadsPending !== undefined &&
    (props.initialReadsPending || (!contextual && !capacity.value && !capacity.error));
  const [visible, setVisible] = useState(!pending);
  if (!visible && !pending) setVisible(true);
  if (!visible) return <TaskComposerLoading />;
  return props.checks ? (
    <TaskHomeContent {...props} checks={props.checks} capacity={capacity} />
  ) : (
    <StandaloneTaskHome {...props} capacity={capacity} />
  );
}

function StandaloneTaskHome(props: TaskHomeWithCapacity) {
  const policy = useTaskExperience(props.client, props.viewerId, { requireFreshAdmission: true });
  const support = useTaskCreationSupport(props.client);
  return <TaskHomeContent {...props} checks={{ policy, support }} />;
}
