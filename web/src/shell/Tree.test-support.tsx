import { render } from '@testing-library/react';
import { vi } from 'vitest';
import { navigationFixture } from '../test/hierarchy';
import type { NavigationSandbox } from './navigation';
import type { AppRoute } from '../routing/routes';
import { Tree, type TreeAction, type TreePermissions } from './Tree';

const FULL_ACCESS: TreePermissions = {
  createWorkspace: true,
  createAgent: true,
  pauseSandbox: true,
  deleteSandbox: true,
  removeWorkspace: true,
  stopAgent: true,
  deleteAgent: true,
  exportHistory: true,
};

export function expandTreeFixtures(viewer: string, nodes: readonly string[]) {
  const key = `cma:tree:${viewer}:collapsed`;
  if (localStorage.getItem(key) === null)
    localStorage.setItem(key, JSON.stringify(nodes.map((node) => `expanded:${node}`)));
}

export function renderTree(
  options: {
    readonly viewerId?: string;
    readonly view?: 'agent' | 'sandbox';
    readonly statusFilter?: string;
    readonly route?: AppRoute;
    readonly permissions?: TreePermissions;
    readonly paused?: boolean;
    readonly defaultExpansion?: boolean;
    readonly groupDirectories?: boolean;
    readonly items?: readonly NavigationSandbox[];
    readonly refreshError?: string;
    readonly lifecycleBusy?: boolean;
    readonly busySandboxIds?: ReadonlySet<string>;
    readonly onAction?: (action: TreeAction) => void;
    readonly onNavigate?: (route: AppRoute) => void;
    readonly deletingSandboxIds?: ReadonlySet<string>;
    readonly onViewDeletion?: (sandboxId: string) => void;
  } = {},
) {
  const viewer = options.viewerId ?? 'viewer-one';
  const inventory =
    options.items ?? navigationFixture(options.paused === true ? 'paused' : 'active');
  const items = options.groupDirectories
    ? inventory.map(({ sandbox, workspaces }) => ({
        sandbox,
        workspaces: workspaces.concat(
          workspaces.slice(0, 1).flatMap((workspace) =>
            (workspace.path === '/home/cma/workspace' ? ['other', 'extra'] : ['other']).map(
              (directory) => ({
                ...workspace,
                id: `${workspace.id}_${directory}`,
                name: directory,
                path: `/workspaces/${directory}`,
                agents: [],
              }),
            ),
          ),
        ),
      }))
    : inventory;
  if (!options.defaultExpansion && options.view !== 'agent')
    expandTreeFixtures(viewer, [
      'group:paused',
      'group:idle',
      ...items.map(({ sandbox }) => `sandbox:${sandbox.id}`),
    ]);
  return render(
    <Tree
      viewerId={viewer}
      view={options.view}
      statusFilter={options.statusFilter}
      items={items}
      refreshError={options.refreshError}
      lifecycleBusy={options.lifecycleBusy}
      busySandboxIds={options.busySandboxIds}
      deletingSandboxIds={options.deletingSandboxIds}
      onViewDeletion={options.onViewDeletion}
      route={options.route ?? { kind: 'home' }}
      permissions={options.permissions ?? FULL_ACCESS}
      onNavigate={options.onNavigate ?? vi.fn()}
      onAction={options.onAction ?? vi.fn()}
    />,
  );
}
