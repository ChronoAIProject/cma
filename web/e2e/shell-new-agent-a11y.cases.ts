import { expect, test, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import { rail, routePolicy, settleShell } from './shell-layout.fixture';

interface AXValue {
  readonly type: string;
  readonly value?: unknown;
}

interface AXProperty {
  readonly name: string;
  readonly value: AXValue;
}

interface AXNode {
  readonly nodeId: string;
  readonly ignored?: boolean;
  readonly role?: AXValue;
  readonly name?: AXValue;
  readonly properties?: readonly AXProperty[];
  readonly childIds?: readonly string[];
}

export async function assertNewAgentCommandSemantics(page: Page, chromium = true) {
  const sidebar = page.getByRole('complementary', { name: 'Application navigation' });
  const newAgent = sidebar.getByRole('button', { name: 'New agent', exact: true });
  await expect(newAgent).toBeVisible();
  await expect(newAgent).toHaveAttribute('type', 'button');
  await expect(newAgent).not.toHaveAttribute('aria-current');
  await expect(newAgent).toHaveClass(/\bsidebar__new--active\b/);
  await expect(sidebar.locator('button[aria-current]')).toHaveCount(0);

  const domState = await newAgent.evaluate((node) => ({
    tagName: node.tagName,
    type: node.getAttribute('type'),
    ariaCurrent: node.getAttribute('aria-current'),
    hasAriaCurrent: node.hasAttribute('aria-current'),
    background: getComputedStyle(node).backgroundColor,
  }));
  expect(domState.tagName).toBe('BUTTON');
  expect(domState.type).toBe('button');
  expect(domState.ariaCurrent).toBeNull();
  expect(domState.hasAriaCurrent).toBe(false);
  expect(domState.background).not.toBe('rgba(0, 0, 0, 0)');

  if (!chromium) return;
  const cdp = await page.context().newCDPSession(page);
  try {
    const { nodes } = (await cdp.send('Accessibility.getFullAXTree')) as {
      readonly nodes: readonly AXNode[];
    };
    const byId = new Map(nodes.map((node) => [node.nodeId, node]));
    const navLandmark = nodes.find(
      (node) =>
        !node.ignored &&
        node.role?.value === 'complementary' &&
        node.name?.value === 'Application navigation',
    );
    expect(navLandmark).toBeDefined();

    const descendants: AXNode[] = [];
    const stack = [...(navLandmark?.childIds ?? [])];
    while (stack.length > 0) {
      const next = byId.get(stack.pop()!);
      if (!next) continue;
      descendants.push(next);
      if (next.childIds) stack.push(...next.childIds);
    }

    const newAgentNodes = descendants.filter(
      (node) => !node.ignored && node.role?.value === 'button' && node.name?.value === 'New agent',
    );
    expect(newAgentNodes).toHaveLength(1);
    const currentProperty = newAgentNodes[0]!.properties?.find((prop) => prop.name === 'current');
    expect(currentProperty).toBeUndefined();

    const buttonsWithCurrent = descendants.filter(
      (node) =>
        !node.ignored &&
        node.role?.value === 'button' &&
        node.properties?.some((prop) => prop.name === 'current'),
    );
    expect(buttonsWithCurrent).toEqual([]);
  } finally {
    await cdp.detach();
  }
}

export function registerNewAgentAccessibilityCases() {
  for (const [width, height] of [
    [1440, 900],
    [390, 844],
  ] as const) {
    for (const theme of ['light', 'dark'] as const) {
      test(`LOCAL disabled New agent help leaves navigation reachable at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }) => {
        await page.setViewportSize({ width, height });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        const boundary = new LocalStartup();
        await boundary.route(page, baseURL!);
        await page.route('**/api/v1/organizations', (route) =>
          route.fulfill({
            json: { items: [{ id: 'org', role: 'viewer', display_name: 'Research' }] },
          }),
        );
        await page.route('**/api/v1/agents/provenance?**', (route) =>
          route.fulfill({ json: { items: [] } }),
        );
        await page.goto('/organizations/org/agents');
        if (width === 390) {
          await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
        }
        const sidebar = page.getByRole('complementary', { name: 'Application navigation' });
        const home = sidebar.getByRole('link', { name: 'CMA home' });
        const hide = sidebar.getByRole('button', { name: 'Hide navigation', exact: true });
        const search = sidebar.getByRole('button', { name: 'Search', exact: true });
        const create = sidebar.getByRole('button', { name: 'New agent', exact: true });
        await expect(create).toHaveAccessibleDescription('Switch to Personal to create an Agent.');
        await hide.focus();
        await page.keyboard.press('Tab');
        await expect(create).toBeFocused();
        const tooltip = page.getByRole('tooltip');
        await expect(tooltip).toHaveText('Switch to Personal to create an Agent.');
        await expect(tooltip).toBeInViewport({ ratio: 1 });

        for (const [label, control] of [
          ['CMA home', home],
          ['Hide navigation', hide],
          ['Search', search],
        ] as const) {
          await expect(control).toBeVisible();
          await expect
            .poll(
              () =>
                control.evaluate((node) => {
                  const { x, y, width, height } = node.getBoundingClientRect();
                  return node.contains(document.elementFromPoint(x + width / 2, y + height / 2));
                }),
              label,
            )
            .toBe(true);
        }
        await expect(tooltip).toBeVisible();
      });
    }
  }

  for (const [label, width, height] of [
    ['desktop 2560px', 2560, 1318],
    ['desktop 1280px', 1280, 900],
    ['mobile 375px', 375, 812],
  ] as const) {
    test(`LOCAL New agent is a command without aria-current on /agent-manager at ${label}`, async ({
      page,
      baseURL,
    }) => {
      await page.setViewportSize({ width, height });
      const boundary = new LocalStartup();
      await boundary.route(page, baseURL!);
      await routePolicy(page);
      await page.goto('/agent-manager');
      await expect(
        page.getByRole('heading', { name: /^Good (morning|afternoon|evening)\.$/ }),
      ).toBeVisible();

      if (width < 640) {
        await settleShell(page, width, 0);
        await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
        await expect(page.getByRole('dialog', { name: 'Navigation', exact: true })).toBeVisible();
        await assertNewAgentCommandSemantics(page);
        await page
          .getByRole('complementary', { name: 'Application navigation' })
          .getByRole('button', { name: 'New agent', exact: true })
          .click();
        await expect(page.getByRole('dialog', { name: 'Navigation', exact: true })).toBeHidden();
        await expect(page.getByRole('textbox', { name: 'Your task', exact: true })).toBeFocused();
        await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
        await assertNewAgentCommandSemantics(page);
        await page.keyboard.press('Escape');
        await expect(page.getByRole('dialog', { name: 'Navigation', exact: true })).toBeHidden();
      } else {
        await settleShell(page, width, 272);
        await assertNewAgentCommandSemantics(page);
        await page.getByRole('button', { name: 'Hide navigation', exact: true }).click();
        await settleShell(page, width, rail(width));
        await assertNewAgentCommandSemantics(page);
        await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
        await settleShell(page, width, 272);
        await page
          .getByRole('complementary', { name: 'Application navigation' })
          .getByRole('button', { name: 'New agent', exact: true })
          .click();
        await assertNewAgentCommandSemantics(page);
      }

      expect(boundary.writes).toEqual([]);
      expect(boundary.unexpected).toEqual([]);
      expect(boundary.errors).toEqual([]);
    });
  }

  for (const width of [390, 1600]) {
    for (const theme of ['light', 'dark'] as const) {
      test(`LOCAL New agent moves keyboard focus from Agents to the composer at ${width}px in ${theme}`, async ({
        page,
        baseURL,
      }) => {
        await page.setViewportSize({ width, height: width === 390 ? 844 : 1000 });
        await page.emulateMedia({ colorScheme: theme, reducedMotion: 'reduce' });
        await page.addInitScript((value) => localStorage.setItem('cma:appearance', value), theme);
        const boundary = new LocalStartup();
        await boundary.route(page, baseURL!);
        await routePolicy(page);
        await page.route('**/api/v1/agents/provenance?*', (route) =>
          route.fulfill({ json: { items: [] } }),
        );
        await page.goto('/agents');
        const inventory = page.getByRole('region', { name: 'Agents', exact: true });
        await expect(
          inventory.getByText('No Agents match this scope and these filters.'),
        ).toBeVisible();
        await expect(page.locator('body')).toHaveCSS('color-scheme', theme);

        const drawer = page.getByRole('dialog', { name: 'Navigation', exact: true });
        if (width === 390) {
          await page.getByRole('button', { name: 'Show navigation', exact: true }).press('Enter');
          await expect(drawer).toBeVisible();
        }
        const sidebar = page.getByRole('complementary', { name: 'Application navigation' });
        await sidebar.getByRole('button', { name: 'Hide navigation', exact: true }).focus();
        await page.keyboard.press('Tab');
        await expect(sidebar.getByRole('button', { name: 'New agent', exact: true })).toBeFocused();
        await page.keyboard.press('Enter');

        await expect(page).toHaveURL(new URL('/agent-manager', baseURL).href);
        await expect(drawer).toHaveCount(0);
        const composer = page.getByRole('textbox', { name: 'Your task', exact: true });
        await expect(composer).toBeFocused();
        await page.keyboard.type('Draft task');
        await expect(composer).toHaveValue('Draft task');
        expect(boundary.writes).toEqual([]);
        expect(boundary.unexpected).toEqual([]);
        expect(boundary.errors).toEqual([]);
      });
    }
  }
}
