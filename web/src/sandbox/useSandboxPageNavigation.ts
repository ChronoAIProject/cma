import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import type { SandboxDetail } from '../api/types';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import { readSandboxTab, rememberSandboxTab, type SandboxTab } from './sandboxTabRoute';
import type { RuntimeDisclosure } from './SandboxRuntimeDisclosure';

export function useSandboxPageNavigation(
  sandboxId: string,
  phase: 'loading' | 'error' | 'ready',
  sandbox?: SandboxDetail,
  disclosure?: RuntimeDisclosure,
  ownerVerified = false,
) {
  const heading = useRef<HTMLHeadingElement>(null);
  const [progress, setProgress] = useState<HTMLElement | null>(null);
  const [workspaces, setWorkspaces] = useState<HTMLHeadingElement | null>(null);
  const [initial] = useState(() => readSandboxTab(window.location.search, window.location.hash));
  const [tab, setTab] = useState<SandboxTab>(initial.tab);
  const pendingFocus = useRef(initial.focus);
  const [progressRequest, setProgressRequest] = useState(0);
  useDocumentTitle(sandbox?.name, 'task');

  useEffect(() => {
    if (!initial.legacy) return;
    rememberSandboxTab(
      sandboxId,
      initial.focus === 'progress'
        ? 'activity'
        : initial.focus === 'workspaces'
          ? 'workspaces'
          : initial.tab,
    );
  }, [sandboxId, initial]);

  useLayoutEffect(() => {
    const destination = pendingFocus.current;
    if (phase === 'ready' && destination) {
      const target = destination === 'progress' ? progress : workspaces;
      if (target) {
        pendingFocus.current = undefined;
        if (target.parentElement instanceof HTMLDetailsElement)
          target.parentElement.setAttribute('open', '');
        target.focus();
        return;
      }
    }
    if (disclosure?.restore({ ready: ownerVerified, onMachineTab: tab === 'machine' })) return;
    if (document.activeElement === document.body) heading.current?.focus({ preventScroll: true });
  }, [phase, tab, progress, workspaces, progressRequest, disclosure, ownerVerified]);

  const selectTab = (next: SandboxTab) => {
    pendingFocus.current = undefined;
    setTab(next);
    rememberSandboxTab(sandboxId, next);
  };
  const viewProgress = () => {
    pendingFocus.current = 'progress';
    setTab('overview');
    rememberSandboxTab(sandboxId, 'activity');
    setProgressRequest((revision) => revision + 1);
  };
  return {
    heading,
    progress: setProgress,
    workspaces: setWorkspaces,
    tab,
    selectTab,
    viewProgress,
  };
}
