import { useLayoutEffect, useRef, useState } from 'react';
import type { SandboxDetail } from '../api/types';
import { sandboxRoute } from '../routing/routes';
import { usePageSearch } from '../routing/useRouter';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import type { RuntimeDisclosure } from './SandboxRuntimeDisclosure';
import type { SandboxTab } from './SandboxTabs';

/** The part of a tab that takes focus when the address names it. */
const focusTab: Readonly<Record<string, SandboxTab>> = {
  progress: 'overview',
  workspaces: 'machine',
};

export function useSandboxPageNavigation(
  phase: 'loading' | 'error' | 'ready',
  sandbox?: SandboxDetail,
  disclosure?: RuntimeDisclosure,
  ownerVerified = false,
) {
  const heading = useRef<HTMLHeadingElement>(null);
  const [progress, setProgress] = useState<HTMLElement | null>(null);
  const [workspaces, setWorkspaces] = useState<HTMLHeadingElement | null>(null);
  const [{ tab, hash }, setSearch] = usePageSearch(sandboxRoute);
  const pendingFocus = useRef(focusTab[hash] === tab ? hash : undefined);
  const [progressRequest, setProgressRequest] = useState(0);
  useDocumentTitle(sandbox?.name, 'task');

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
    setSearch({ tab: next, hash: '' });
  };
  const viewProgress = () => {
    pendingFocus.current = 'progress';
    setSearch({ tab: 'overview', hash: 'progress' });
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
