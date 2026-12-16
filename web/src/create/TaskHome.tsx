import { useCallback, useLayoutEffect, useRef, useState } from 'react';
import { useSandboxCapacity } from '../sandbox/useSandboxCapacity';
import { focusLostToDocument } from '../ui/focus';
import { focusable, recoverFocus } from '../ui/plate';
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
  const loadingFocusScope = useRef<HTMLElement | null>(null);
  const loadingStatus = useCallback((message: HTMLParagraphElement | null) => {
    if (!message) return;
    return () => {
      if (message.ownerDocument.activeElement === message) {
        loadingFocusScope.current = message.closest('main');
      }
    };
  }, []);
  useLayoutEffect(() => {
    const main = loadingFocusScope.current;
    loadingFocusScope.current = null;
    if (visible && main && focusLostToDocument()) {
      recoverFocus(focusable(main)[0] ?? main, { preventScroll: true });
    }
  }, [visible]);
  if (!visible && !pending) setVisible(true);
  if (!visible) return <TaskComposerLoading statusRef={loadingStatus} />;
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
