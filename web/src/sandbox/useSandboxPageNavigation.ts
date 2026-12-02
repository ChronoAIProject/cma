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
  const activityTab = useRef<HTMLButtonElement>(null);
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
    const target =
      phase === 'ready' && chosen === 'activity' ? activityTab.current : heading.current;
    target?.focus({ preventScroll: target === activityTab.current });
  }, [sandboxId, phase, chosen]);
  useLayoutEffect(() => {
    if (tab !== 'activity' || !focusProgress.current) return;
    focusProgress.current = false;
    const button = activityTab.current;
    button?.focus({ preventScroll: true });
    revealHorizontalItem(button?.parentElement, button);
  }, [tab]);

  const selectTab = (next: SandboxTab) => {
    setChosen(next);
    rememberSandboxTab(sandboxId, next);
  };
  const viewProgress = () => {
    focusProgress.current = true;
    selectTab('activity');
  };
  return { heading, activityTab, tab, selectTab, viewProgress };
}
