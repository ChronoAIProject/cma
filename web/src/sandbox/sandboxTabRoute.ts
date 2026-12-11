import { routePath } from '../routing/routes';

export const SANDBOX_TABS = ['overview', 'tools', 'machine'] as const;
export type SandboxTab = (typeof SANDBOX_TABS)[number];
type SandboxLinkTab = SandboxTab | 'access' | 'workspaces' | 'activity';
export type SandboxTabFocus = 'progress' | 'workspaces';

export function readSandboxTab(search: string, hash = '') {
  const value = new URLSearchParams(search).get('tab');
  if (value === 'activity') return { tab: 'overview', focus: 'progress', legacy: true } as const;
  if (value === 'access') return { tab: 'tools', legacy: true } as const;
  if (value === 'workspaces') return { tab: 'machine', focus: 'workspaces', legacy: true } as const;
  const tab = SANDBOX_TABS.find((tab) => tab === value) ?? 'overview';
  const focus =
    tab === 'overview' && hash === '#progress'
      ? 'progress'
      : tab === 'machine' && hash === '#workspaces'
        ? 'workspaces'
        : undefined;
  return { tab, focus, legacy: false } as const;
}

export function sandboxTabPath(sandboxId: string, tab: SandboxLinkTab): string {
  const path = routePath({ kind: 'sandbox', sandboxId });
  if (tab === 'activity') return `${path}#progress`;
  if (tab === 'workspaces') return `${path}?tab=machine#workspaces`;
  if (tab === 'overview') return path;
  return `${path}?tab=${tab === 'access' ? 'tools' : tab}`;
}

/** Keep Back as page navigation and reject late writes to a different route. */
export function rememberSandboxTab(sandboxId: string, tab: SandboxLinkTab): void {
  if (window.location.pathname !== routePath({ kind: 'sandbox', sandboxId })) return;
  window.history.replaceState(window.history.state, '', sandboxTabPath(sandboxId, tab));
}

export function openSandboxTab(navigate: () => void, sandboxId: string, tab: SandboxLinkTab): void {
  navigate();
  rememberSandboxTab(sandboxId, tab);
}
