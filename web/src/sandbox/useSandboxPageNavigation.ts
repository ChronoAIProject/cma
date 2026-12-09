import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { SandboxDetail } from '../api/types';
import { revealHorizontalItem } from '../ui/revealHorizontalItem';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { readSandboxTab, rememberSandboxTab, type SandboxTab } from './sandboxTabRoute';

export function useSandboxPageNavigation(
  sandboxId: string,
  phase: 'loading' | 'error' | 'ready',
  sandbox?: SandboxDetail,
) {
  const heading = useRef<HTMLHeadingElement>(null);
  const [activityButton, setActivityButton] = useState<HTMLButtonElement | null>(null);
  const focusProgress = useRef(false);
  const [chosen, setChosen] = useState(() => readSandboxTab(window.location.search));
  const [initial, setInitial] = useState<SandboxTab>();
  if (initial === undefined && sandbox !== undefined)
    setInitial(['provisioning', 'installing'].includes(sandbox.status) ? 'activity' : 'overview');
  const tab = chosen ?? initial ?? 'overview';

  useDocumentTitle(sandbox?.name, 'task');
  useEffect(() => {
    if (document.activeElement !== document.body && document.activeElement !== heading.current)
      return;
    const target = phase === 'ready' && chosen === 'activity' ? activityButton : heading.current;
    target?.focus({ preventScroll: target === activityButton });
    if (target && target === activityButton) revealHorizontalItem(target.parentElement, target);
  }, [sandboxId, phase, chosen, activityButton]);
  useLayoutEffect(() => {
    if (tab !== 'activity' || !focusProgress.current || !activityButton) return;
    focusProgress.current = false;
    activityButton.focus({ preventScroll: true });
    revealHorizontalItem(activityButton.parentElement, activityButton);
  }, [tab, activityButton]);

  const selectTab = (next: SandboxTab) => {
    setChosen(next);
    rememberSandboxTab(sandboxId, next);
  };
  const viewProgress = () => {
    focusProgress.current = true;
    selectTab('activity');
  };
  return { heading, activityTab: setActivityButton, tab, selectTab, viewProgress };
}
