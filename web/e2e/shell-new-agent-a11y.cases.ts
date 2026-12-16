import { writeFile } from 'node:fs/promises';
import { expect, test, type Locator, type Page } from '@playwright/test';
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

const interactiveControls = [
  'a[href]',
  'area[href]',
  'button',
  'input:not([type="hidden"])',
  'select',
  'textarea',
  'summary',
  'audio[controls]',
  'video[controls]',
  '[contenteditable]:not([contenteditable="false"])',
  '[tabindex]',
  ...[
    'button',
    'checkbox',
    'combobox',
    'link',
    'menuitem',
    'menuitemcheckbox',
    'menuitemradio',
    'option',
    'radio',
    'scrollbar',
    'searchbox',
    'slider',
    'spinbutton',
    'switch',
    'tab',
    'textbox',
    'treeitem',
  ].map((role) => `[role~="${role}"]`),
].join(', ');

function visibleBounds(elements: Locator) {
  return elements.evaluateAll((nodes) =>
    nodes.flatMap((node) => {
      if (!node.checkVisibility({ visibilityProperty: true, opacityProperty: true })) return [];
      const { x, y, width, height } = node.getBoundingClientRect();
      if (width <= 0 || height <= 0) return [];
      const labelledBy = (node.getAttribute('aria-labelledby') ?? '')
        .split(/\s+/)
        .map((id) => document.getElementById(id)?.textContent?.trim())
        .filter(Boolean)
        .join(' ');
      const name = node.getAttribute('aria-label') || labelledBy || node.textContent?.trim();
      return [{ name: name || node.tagName, bounds: { x, y, width, height } }];
    }),
  );
}

type Bounds = NonNullable<Awaited<ReturnType<Locator['boundingBox']>>>;

function intersection(first: Bounds, second: Bounds) {
  const x = Math.max(first.x, second.x);
  const y = Math.max(first.y, second.y);
  const width = Math.min(first.x + first.width, second.x + second.width) - x;
  const height = Math.min(first.y + first.height, second.y + second.height) - y;
  return width > 0 && height > 0 ? { x, y, width, height } : null;
}

export function registerNewAgentAccessibilityCases() {
  for (const viewport of [
    { width: 1440, height: 900 },
    { width: 390, height: 844 },
  ] as const) {
    for (const theme of ['light', 'dark'] as const) {
      for (const input of ['keyboard', 'touch'] as const) {
        test.describe(`${viewport.width}px ${theme} ${input}`, () => {
          test.use({
            viewport,
            colorScheme: theme,
            hasTouch: input === 'touch',
            contextOptions: { reducedMotion: 'reduce' },
          });
          test('LOCAL disabled New agent help keeps every sidebar control reachable', async ({
            page,
            baseURL,
          }, info) => {
            await page.addInitScript(
              (value) => localStorage.setItem('cma:appearance', value),
              theme,
            );
            const boundary = new LocalStartup();
            await boundary.route(page, baseURL!);
            await page.route('**/api/v1/organizations', (route) =>
              route.fulfill({
                json: { items: [{ id: 'org', role: 'viewer', display_name: 'Research' }] },
              }),
            );
            await page.route('**/api/v1/agents/provenance?**', (route) =>
              route.fulfill({
                json: {
                  items: [
                    {
                      agent_id: boundary.agent.id,
                      title: 'Project review',
                      status: 'ready',
                      creation_origin: 'manual',
                      created_at: boundary.agent.created_at,
                      updated_at: boundary.agent.created_at,
                    },
                  ],
                },
              }),
            );
            await page.goto('/organizations/org/agents');
            const inventory = page.locator('section[aria-labelledby="inventory-title"]');
            await expect(
              inventory
                .getByRole('list', { name: 'Agents in this scope' })
                .getByRole('link', { name: 'Project review', exact: true }),
            ).toBeVisible();
            const header = inventory.locator('header');
            const heading = header.locator('h1');
            const description = header.getByText(/^Find an Agent by how it was created,/);
            const sidebar = page.getByRole('complementary', { name: 'Application navigation' });
            const drawer = page.getByRole('dialog', { name: 'Navigation', exact: true });
            const surface = viewport.width === 390 ? drawer : sidebar;
            if (viewport.width === 390) {
              await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
              await expect(drawer).toBeVisible();
            }
            const create = sidebar.getByRole('button', { name: 'New agent', exact: true });
            await expect(create).toHaveAccessibleDescription(
              'Switch to Personal to create an Agent.',
            );
            const requiredSidebarControls = [
              sidebar.getByRole('link', { name: 'CMA home', exact: true }),
              ...['Hide navigation', 'New agent', 'Search', 'Tasks', 'Environments', 'Filter'].map(
                (name) => sidebar.getByRole('button', { name, exact: true }),
              ),
            ];
            const requiredPageElements = [
              heading,
              description,
              header.getByRole('link', { name: 'Agent Manager', exact: true, includeHidden: true }),
              ...[
                'Refresh',
                'Resource scope',
                'Creation origin',
                'Agent status',
                'Channel activity',
              ].map((name) =>
                inventory.getByRole('button', { name, exact: true, includeHidden: true }),
              ),
            ];
            const protectedElements = surface
              .locator(interactiveControls)
              .or(inventory.locator(interactiveControls))
              .or(heading)
              .or(description);
            const measure = async () => {
              for (const control of requiredSidebarControls) {
                await expect(control).toBeInViewport({ ratio: 1 });
              }
              await expect(heading).toHaveText('Agents');
              for (const element of [...requiredSidebarControls, ...requiredPageElements]) {
                await expect(element).toBeVisible();
                expect(await visibleBounds(element)).toHaveLength(1);
              }
              return visibleBounds(protectedElements);
            };
            const helper = sidebar
              .getByText('Switch to Personal to create an Agent.', { exact: true })
              .and(sidebar.locator('p'));
            await expect(helper).toBeVisible();
            const before = await measure();
            const search = sidebar.getByRole('button', { name: 'Search', exact: true });

            if (input === 'touch') {
              const bounds = await create.boundingBox();
              if (!bounds) throw new Error('The New agent button has no bounding box.');
              await page.touchscreen.tap(bounds.x + bounds.width / 2, bounds.y + bounds.height / 2);
            } else {
              await sidebar.getByRole('button', { name: 'Hide navigation', exact: true }).focus();
              await page.keyboard.press('Tab');
              await expect(create).toBeFocused();
            }
            await expect(helper).toBeInViewport({ ratio: 1 });
            await expect(create).toHaveAttribute('aria-disabled', 'true');
            await expect(page).toHaveURL(/\/organizations\/org\/agents$/);
            await expect(page.getByRole('tooltip')).toHaveCount(0);
            const after = await measure();
            const helperBounds = await helper.boundingBox();
            const createBounds = await create.boundingBox();
            const searchBounds = await search.boundingBox();
            if (!helperBounds || !createBounds || !searchBounds)
              throw new Error('Missing New agent, helper or Search bounds.');
            expect(helperBounds.y).toBeGreaterThanOrEqual(createBounds.y + createBounds.height);
            expect(searchBounds.y).toBeGreaterThanOrEqual(helperBounds.y + helperBounds.height);
            const focusRing = await create.evaluate((button) => {
              const { boxShadow, outlineStyle, outlineWidth, outlineOffset } =
                getComputedStyle(button);
              return {
                shadow: boxShadow,
                style: outlineStyle,
                width: Number.parseFloat(outlineWidth),
                offset: Number.parseFloat(outlineOffset),
              };
            });
            const exposedElements =
              viewport.width === 390
                ? await visibleBounds(surface.locator(interactiveControls))
                : after;
            const sidebarBounds = await sidebar.boundingBox();
            expect(sidebarBounds && intersection(sidebarBounds, helperBounds)).toEqual(
              helperBounds,
            );
            if (input === 'keyboard') {
              expect(focusRing.shadow).toBe('none');
              expect(focusRing.style).toBe('solid');
              expect(focusRing.width).toBeGreaterThan(0);
              const outset = Math.max(0, focusRing.width + focusRing.offset);
              const outline = {
                x: createBounds.x - outset,
                y: createBounds.y - outset,
                width: createBounds.width + 2 * outset,
                height: createBounds.height + 2 * outset,
              };
              expect(
                sidebarBounds && intersection(sidebarBounds, outline),
                'The keyboard focus outline fits inside the sidebar',
              ).toEqual(outline);
              const coveredControls = exposedElements.filter(
                ({ name, bounds }) => name !== 'New agent' && intersection(outline, bounds),
              );
              expect(coveredControls, 'The keyboard focus outline clears other controls').toEqual(
                [],
              );
            }
            const overlaps = exposedElements.flatMap(({ name, bounds }) => {
              const overlap = intersection(helperBounds, bounds);
              return overlap ? [{ name, bounds, overlap }] : [];
            });
            expect(after, 'Sidebar interaction preserves control bounds').toEqual(before);
            expect(overlaps, 'Inline helper clears protected elements').toEqual([]);

            const measurements = info.outputPath('sidebar-helper-bounds.json');
            await writeFile(
              measurements,
              JSON.stringify({
                viewport,
                theme,
                input,
                create: createBounds,
                helper: helperBounds,
                search: searchBounds,
                focusRing,
                helperColor: await helper.evaluate((element) => getComputedStyle(element).color),
                secondaryColor: await helper.evaluate((element) =>
                  getComputedStyle(element).getPropertyValue('--dsw-alias-label-secondary').trim(),
                ),
                overlaps,
              }),
            );
            await page.screenshot({ path: info.outputPath('sidebar-helper.png') });
            await search.click();
            await expect(
              page.getByRole('dialog', { name: 'Command menu', exact: true }),
            ).toBeVisible();
            await page.keyboard.press('Escape');
            if (viewport.width === 390 && (await drawer.isVisible()))
              await sidebar.getByRole('button', { name: 'Hide navigation', exact: true }).click();
            await inventory.getByRole('button', { name: 'Resource scope', exact: true }).click();
            await page.getByRole('option', { name: 'Personal', exact: true }).click();
            await expect(page).toHaveURL(/\/agents$/);
            if (viewport.width === 390) {
              await page.getByRole('button', { name: 'Show navigation', exact: true }).click();
              await expect(drawer).toBeVisible();
            }
            await expect(create).toBeEnabled();
            await expect(helper).toHaveCount(0);
            expect(await search.boundingBox(), 'Search stays fixed when the helper clears').toEqual(
              searchBounds,
            );
            await page.screenshot({ path: info.outputPath('sidebar-personal.png') });
          });
        });
      }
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
