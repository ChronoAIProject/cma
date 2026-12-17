import { expect } from '@playwright/test';
import type { GitHubConnectionFacts } from '../src/api-client/repository-connection-facts';
import { LocalStartup } from './agent-startup-fixtures';
import { operationsAccessibilityTest } from './operations-a11y-matrix';
import {
  RepositoryTaskFixture,
  retainedTask,
  submitRepository,
} from './task-home-repository-failure.fixture';

const manageUrl = 'https://identity.example/keys';
const checkedAt = '2026-01-01T00:00:00Z';

function githubInventory() {
  return {
    owner: 'local-owner',
    github: {
      manage_url: manageUrl,
      connections: [
        {
          id: 'grant-profile',
          label: 'Work GitHub',
          granted_scopes: ['public_repo'],
          account: { login: 'example', observed_scopes: ['public_repo'] },
          manage_url: `${manageUrl}/grant-profile`,
        },
        {
          id: 'grant-repository',
          label: 'Work GitHub',
          granted_scopes: ['repo', 'read:user'],
          account: { login: 'example', observed_scopes: ['repo', 'read:user'] },
          manage_url: `${manageUrl}/grant-repository`,
        },
      ],
    },
  };
}

function githubProjection(
  target: GitHubConnectionFacts['target'],
  binding: GitHubConnectionFacts['binding'],
  assessment?: GitHubConnectionFacts['assessment'],
) {
  const legacy = githubInventory();
  const facts: GitHubConnectionFacts = {
    target,
    checked_at: checkedAt,
    inventory: {
      status: 'complete',
      connections: legacy.github.connections.map((row) => ({
        id: row.id,
        label: row.label,
        state: 'active',
        checked_at: checkedAt,
        source: 'personal',
        account: { login: row.account.login, account_key: 'test-account' },
        reported_scopes: row.granted_scopes,
        observed_scopes: row.account.observed_scopes,
        manage_url: row.manage_url,
      })),
    },
    binding,
    assessment,
    actions: {
      can_preview: true,
      can_approve_exact_connection: target.type === 'agent_service_access',
      can_replace_retained_task_connection: false,
      manage_url: manageUrl,
    },
  };
  return { ...legacy, ux_v1: facts };
}

operationsAccessibilityTest(
  'GitHub connection selection and approval',
  async ({ page, baseURL }, info) => {
    const mobile = page.viewportSize()?.width === 390;
    await page.setViewportSize(mobile ? { width: 390, height: 844 } : { width: 1440, height: 900 });
    const boundary = new LocalStartup();
    const reach = ['chrono-llm-public', 'ornn-api', 'api-github'];
    boundary.agent = { ...boundary.agent, reach };
    boundary.sandbox = { ...boundary.sandbox, nyxid_services: reach };
    await boundary.route(page, baseURL!);
    const id = 'github-access-browser';
    let applying = false;
    const request = {
      id,
      agent_id: boundary.agent.id,
      status: 'pending',
      services: ['api-github'],
      reason: 'The task needs access to its GitHub repository.',
      github_approval: {
        sandbox_id: boundary.sandbox.id,
        sandbox_name: 'Shared Sandbox',
        other_agents: ['agt_other'],
        current_user_service_id: null,
        scope_revision: 3,
        credential_generation: 7,
      },
    };
    const appliedRequest = {
      id,
      agent_id: boundary.agent.id,
      status: 'applying',
      services: request.services,
      reason: request.reason,
    };
    const endpoint = `**/api/agent-manager/v1/agents/${request.agent_id}/access-requests`;
    await page.route(endpoint, (route) =>
      route.fulfill({ json: { items: [applying ? appliedRequest : request] } }),
    );
    const decisions: unknown[] = [];
    await page.route(`${endpoint}/${id}/approve`, (route) => {
      decisions.push(route.request().postDataJSON());
      applying = true;
      return route.fulfill({ json: appliedRequest });
    });
    const reads: unknown[] = [];
    let releaseRefresh = () => {};
    const refreshResponse = new Promise<void>((resolve) => {
      releaseRefresh = resolve;
    });
    await page.route('**/auth/connections/repository-access', async (route) => {
      const body = route.request().postDataJSON();
      reads.push(body);
      if (reads.length === 2) await refreshResponse;
      const binding: GitHubConnectionFacts['binding'] = applying
        ? { state: 'applying', pending_connection_id: 'grant-repository' }
        : {
            state: 'applied',
            applied_connection_id: 'grant-profile',
            scope_revision: 3,
            credential_generation: 7,
          };
      return route.fulfill({ json: githubProjection(body.target, binding) });
    });
    await page.goto(`/agents/${request.agent_id}`);
    const dialog = page.getByRole('dialog', { name: 'Agent key access' });
    const close = dialog.getByRole('button', { name: 'Close', exact: true });
    await expect(close).toBeFocused();
    const additions = dialog.getByRole('list', { name: 'Services to approve' });
    await expect(additions.getByText('GitHub', { exact: true })).toBeVisible();
    const disclosure = dialog.getByText('Already granted (2)', { exact: true });
    const granted = dialog.getByRole('list', { name: 'Already granted services' });
    await expect(granted).toBeHidden();
    await disclosure.press('Space');
    await expect(granted.getByRole('listitem')).toHaveCount(2);
    await expect(granted.getByText('GitHub', { exact: true })).toHaveCount(0);
    await disclosure.press('Enter');
    await expect(granted).toBeHidden();
    await close.press('Escape');
    const reopen = page.getByRole('button', { name: 'Review access request' });
    await expect(reopen).toBeFocused();
    await reopen.press('Enter');
    await expect(close).toBeFocused();
    const card = dialog.getByRole('region', { name: 'GitHub connections' });
    const group = card.getByRole('group', { name: 'Choose a GitHub connection' });
    const profile = group.getByRole('radio', { name: /Work GitHub.*rofile/ });
    const repository = group.getByRole('radio', { name: /Work GitHub.*sitory/ });
    const approve = dialog.getByRole('button', { name: 'Approve', exact: true });
    await expect(profile).toBeDisabled();
    await expect(repository).not.toBeChecked();
    await expect(approve).toBeDisabled();
    await expect(card.getByText('GitHub account @example')).toHaveCount(2);
    await expect(card.getByText(/Some connections share a GitHub account/)).toBeVisible();
    await expect(card.getByText(/Current applied connection · Work GitHub.*rofile/)).toBeVisible();
    await expect(
      card.getByRole('link', { name: /Manage permissions in NyxID.*sitory/ }),
    ).toHaveAttribute('href', `${manageUrl}/grant-repository`);
    await repository.focus();
    await page.keyboard.press('Space');
    await expect(repository).toBeChecked();
    await expect(card.getByText('Selected for approval')).toBeVisible();
    await expect(approve).toBeEnabled();
    await page.screenshot({ path: info.outputPath('github-selected.png') });
    const refresh = card.getByRole('button', { name: 'Refresh GitHub connections' });
    // Tab through the exact grant and inventory management links to the action.
    for (let link = 0; link < 3; link++) await page.keyboard.press('Tab');
    await expect(refresh).toBeFocused();
    await expect(refresh).toBeInViewport({ ratio: 1 });
    try {
      await page.keyboard.press('Enter');
      await expect(card.getByText('Checking GitHub connections…')).toBeVisible();
    } finally {
      releaseRefresh();
    }
    await expect(repository).toBeVisible();
    await expect(refresh).toBeFocused();
    await expect(refresh).toBeInViewport({ ratio: 1 });
    if (page.viewportSize()?.width === 390) {
      const dialogBounds = await dialog.boundingBox();
      const buttonBounds = await refresh.boundingBox();
      expect(dialogBounds).not.toBeNull();
      expect(buttonBounds).not.toBeNull();
      if (!dialogBounds || !buttonBounds) throw new Error('Expected the dialog and refresh button');
      // Include the shared 4px focus ring in the dialog's visible area.
      expect(buttonBounds.y - 4).toBeGreaterThanOrEqual(dialogBounds.y);
      expect(buttonBounds.y + buttonBounds.height + 4).toBeLessThanOrEqual(
        dialogBounds.y + dialogBounds.height,
      );
    }
    await expect(refresh).toHaveCSS('box-shadow', /0px 0px 0px 4px/);
    await page.screenshot({ path: info.outputPath('github-refresh-focus.png') });
    await expect(repository).not.toBeChecked();
    await expect(approve).toBeDisabled();
    expect(decisions).toEqual([]);
    expect(reads).toHaveLength(2);
    expect(reads[1]).toEqual(reads[0]);

    await repository.check();
    await approve.click();
    await expect(card.getByText(/Approved, waiting to apply · Work GitHub.*sitory/)).toBeVisible();
    await expect(
      card.getByText('The current GitHub connection could not be confirmed.'),
    ).toBeVisible();
    expect(decisions).toHaveLength(1);
    expect(decisions[0]).toMatchObject({
      github_connection: {
        sandbox_id: request.github_approval.sandbox_id,
        user_service_id: 'grant-repository',
        scope_revision: 3,
        credential_generation: 7,
      },
    });
    expect(boundary.writes).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  },
);

operationsAccessibilityTest(
  'GitHub task recovery explicitly continues the original task',
  async ({ page, baseURL }, info) => {
    const boundary = new RepositoryTaskFixture();
    boundary.preflight = true;
    boundary.connection = 'missing';
    await boundary.route(page, baseURL!);
    const target = {
      type: 'sandbox_profile',
      profile: { id: 'sbp_route', revision: 3 },
    } as const;
    await page.route('**/api/agent-manager/v1/agent-lifecycle/*', (route) =>
      route.fulfill({
        json: {
          id: boundary.operationId,
          status: 'waiting_for_connection',
          phase: 'connections',
          events: [],
          connection: {
            services: ['api-github'],
            target,
            repository_access: 'insufficient_scope',
            repository_scope_repair: {
              operation: 'private_repository_read',
              connection_id: 'grant-profile',
              required_scope: 'repo',
              manage_url: `${manageUrl}/grant-profile`,
            },
          },
        },
      }),
    );
    const reads: unknown[] = [];
    await page.route('**/auth/connections/repository-access', (route) => {
      const body = route.request().postDataJSON();
      reads.push(body);
      return route.fulfill({
        json: githubProjection(
          target,
          { state: 'unknown' },
          body.github_connection_id
            ? {
                connection_id: 'grant-repository',
                operation: 'private_repository_read',
                scope_status: 'satisfied',
                missing_capabilities: [],
                accepted_scope_sets: [['repo']],
                repository_status: 'not_checked',
                reference_status: 'not_checked',
                checked_at: checkedAt,
              }
            : undefined,
        ),
      });
    });
    await submitRepository(page);
    const card = page.getByRole('region', { name: 'GitHub connections' });
    const resume = page.getByRole('button', { name: 'Recheck and continue original task' });
    const refresh = card.getByRole('button', { name: 'Refresh GitHub connections' });
    await expect(card.getByText('Reported scopes: repo, read:user')).toBeVisible();
    await expect(page.getByText('Your original task, repository and ref are saved.')).toBeVisible();
    await expect(resume).toBeEnabled();
    await card.scrollIntoViewIfNeeded();
    await page.screenshot({ path: info.outputPath('github-recovery.png') });
    const original = await retainedTask(page);
    expect(reads).toEqual([{ target }]);
    await card.getByRole('button', { name: /Check permissions · Work GitHub.*sitory/ }).click();
    await expect(card.getByText('Required GitHub scopes verified.')).toBeVisible();
    await expect(card.getByText('Repository access · Not checked')).toBeVisible();
    await expect(card.getByText('Ref access · Not checked')).toBeVisible();
    await page.screenshot({ path: info.outputPath('github-assessment.png') });
    await refresh.click();
    await expect(card.getByText('Reported scopes: repo, read:user')).toBeVisible();
    await expect(card.getByText('Required GitHub scopes verified.')).toHaveCount(0);
    expect(reads).toEqual([
      { target },
      {
        target,
        github_operation: 'private_repository_read',
        github_connection_id: 'grant-repository',
      },
      { target },
    ]);
    expect(boundary.submissions).toHaveLength(1);
    expect(await retainedTask(page)).toBe(original);
    await resume.click();
    await expect.poll(() => boundary.submissions.length).toBe(2);
    expect(boundary.submissions[1]).toEqual(boundary.submissions[0]);
    expect(boundary.writes).toEqual([]);
    expect(boundary.unexpected).toEqual([]);
    expect(boundary.errors).toEqual([]);
  },
);
