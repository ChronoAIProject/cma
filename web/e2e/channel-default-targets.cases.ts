import { test, expect, type Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
import {
  channelCapabilities,
  cmaSession,
  gatewaySession,
  teamChannel,
} from '../build/fixtures/eventGateway';
import type { Channel } from '../src/services/ChannelEditor';

const reviewerId = 'csm_00000000000a';
const triageId = 'csm_00000000000b';
const pendingId = 'csm_00000000000c';
const unknownId = 'csm_0000000000ff';

function consumer(id: string, name: string, label: string, pending = false) {
  return {
    id,
    name,
    label,
    provider: { slug: 'nyxbot', binding_id: `binding-${name}` },
    pending,
  };
}

interface RoutingFixtureOptions {
  readonly defaultTargets?: readonly string[];
  readonly maxTargets?: number;
  readonly consumers?: readonly ReturnType<typeof consumer>[];
}

async function openChannelRouting(
  page: Page,
  baseURL: string,
  options: RoutingFixtureOptions = {},
) {
  const boundary = new LocalStartup();
  await boundary.route(page, baseURL);
  const consumers = options.consumers ?? [
    consumer(reviewerId, 'reviewer', 'Reviewer', false),
    consumer(triageId, 'triage', 'Triage', false),
    consumer(pendingId, 'pending_bot', 'Pending Bot', true),
  ];
  const channel: Channel = structuredClone({
    ...teamChannel,
    definition: {
      ...teamChannel.definition,
      routing: {
        version: 1,
        default_consumer: { name: 'assistant', label: 'CMA Agent' },
        default_targets: [...(options.defaultTargets ?? ['default'])],
        max_targets: options.maxTargets ?? 2,
        consumers: [...consumers],
        rules: [],
      },
    },
  });
  let rejectNextWith: { status: number; detail: string } | undefined;
  const writes: { body: Record<string, unknown>; key?: string }[] = [];

  await page.route('**/*', async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    if (url.origin !== baseURL) return route.fallback();
    if (request.method() === 'GET') {
      if (url.pathname === '/auth/session') return route.fulfill({ json: cmaSession });
      if (url.pathname === '/api/v1/bots')
        return route.fulfill({ json: { items: [], next_after: null } });
      if (url.pathname === '/api/event-gateway/auth/session')
        return route.fulfill({ json: gatewaySession });
      if (url.pathname === '/api/event-gateway/v1/channel-capabilities')
        return route.fulfill({ json: channelCapabilities });
      if (url.pathname === '/api/event-gateway/v1/connections')
        return route.fulfill({ json: { items: [] } });
      if (url.pathname === '/api/event-gateway/v1/channels')
        return route.fulfill({ json: { items: [channel], next_cursor: null } });
      if (url.pathname.endsWith('/activity/stream'))
        return route.fulfill({ contentType: 'text/event-stream', body: ': local fixture\n\n' });
    }
    if (
      request.method() === 'PUT' &&
      url.pathname === `/api/event-gateway/v1/channels/${channel.channel_id}/routing`
    ) {
      const body = request.postDataJSON() as Record<string, unknown>;
      writes.push({ body, key: request.headers()['idempotency-key'] });
      if (rejectNextWith) {
        const rejection = rejectNextWith;
        rejectNextWith = undefined;
        return route.fulfill({ status: rejection.status, json: { detail: rejection.detail } });
      }
      const nextRouting = body.routing as Record<string, unknown>;
      const existingRouting = channel.definition.routing as Record<string, unknown>;
      channel.definition = {
        ...channel.definition,
        routing: {
          ...existingRouting,
          ...nextRouting,
          consumers: existingRouting.consumers,
        },
      };
      channel.version++;
      return route.fulfill({ json: channel });
    }
    if (!url.pathname.startsWith('/api/event-gateway/')) return route.fallback();
    boundary.unexpected.push(`${request.method()} ${url.pathname}`);
    return route.fulfill({ status: 404, json: { detail: 'Unexpected local request' } });
  });

  await page.setViewportSize({ width: 1440, height: 1000 });
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await page.goto('/event-gateway');
  const open = async () => {
    await page
      .getByRole('region', { name: 'Channels', exact: true })
      .getByRole('treeitem', { name: /^Team workspace/ })
      .click();
    await page
      .getByRole('region', { name: 'Delivery map' })
      .getByRole('button', { name: /Channel: Team workspace/ })
      .click();
  };
  await open();
  return {
    boundary,
    writes,
    open,
    rejectNext: (detail: string, status = 400) => {
      rejectNextWith = { status, detail };
    },
  };
}

function checkBoundary(boundary: LocalStartup) {
  expect(boundary.errors).toEqual([]);
  expect(boundary.writes).toEqual([]);
  expect(boundary.unexpected).toEqual([]);
}

export function registerChannelDefaultTargetsCases() {
  test('LOCAL long Consumer labels fit the narrow routing inspector', async ({ page, baseURL }) => {
    const label = 'Regional incident review and escalation coordination team';
    const fixture = await openChannelRouting(page, baseURL!, {
      consumers: [consumer(reviewerId, 'reviewer', label)],
      defaultTargets: ['default', reviewerId],
    });
    await page.setViewportSize({ width: 390, height: 1000 });
    const dialog = page.getByRole('complementary', { name: 'Channel settings' });
    await dialog.getByRole('tab', { name: 'Agent & Replies' }).click();
    const group = dialog.getByRole('group', { name: 'Default consumer IDs', exact: true });
    const picker = group.getByRole('button', { name: 'Default consumer IDs 2', exact: true });
    const remove = group.getByRole('button', {
      name: 'Remove Default consumer IDs 2',
      exact: true,
    });
    const option = `${label} (${reviewerId})`;

    await expect(picker).toHaveText(option);
    await expect
      .poll(() => dialog.evaluate((panel) => panel.scrollWidth - panel.clientWidth))
      .toBeLessThanOrEqual(1);

    await picker.focus();
    await expect(picker).toBeFocused();
    await page.keyboard.press('Enter');
    const openedOption = page.getByRole('option', { name: option, exact: true });
    await expect(openedOption).toBeVisible();
    const optionLabel = openedOption.getByText(option, { exact: true });
    await expect
      .poll(() => optionLabel.evaluate((element) => element.scrollWidth - element.clientWidth))
      .toBeLessThanOrEqual(1);
    await page.keyboard.press('Escape');
    await expect(picker).toBeFocused();
    await page.keyboard.press('Tab');
    await expect(remove).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(picker).toHaveCount(0);
    await expect(
      group.getByRole('button', { name: 'Default consumer IDs 1', exact: true }),
    ).toHaveText('CMA Agent (default)');
    expect(fixture.writes).toEqual([]);
    checkBoundary(fixture.boundary);
  });

  test('LOCAL default consumer IDs enforce valid, empty, pending, duplicate, over-limit, and rejected-save preservation', async ({
    page,
    baseURL,
  }) => {
    const fixture = await openChannelRouting(page, baseURL!);
    const dialog = page.getByRole('complementary', { name: 'Channel settings', exact: true });
    await dialog.getByRole('tab', { name: 'Agent & Replies' }).click();
    const group = dialog.getByRole('group', { name: 'Default consumer IDs', exact: true });
    const save = dialog.getByRole('button', { name: 'Save routing', exact: true });

    // Valid default consumer uses a picker (no free-text inputs) and saves cleanly.
    await expect(group.getByRole('textbox')).toHaveCount(0);
    await expect(
      group.getByRole('button', { name: 'Default consumer IDs 1', exact: true }),
    ).toHaveText('CMA Agent (default)');
    await expect(save).toBeEnabled();
    await save.click();
    await expect(dialog.getByText('Changes saved.', { exact: true })).toBeVisible();
    expect(fixture.writes).toHaveLength(1);
    expect((fixture.writes[0]!.body.routing as Record<string, unknown>).default_targets).toEqual([
      'default',
    ]);

    // Empty default_targets shows a field-associated error and disables Save routing.
    await group.getByRole('button', { name: 'Remove Default consumer IDs 1', exact: true }).click();
    await expect(
      group.getByText('Select at least 1 target consumer.', { exact: true }),
    ).toBeVisible();
    const addButton = group.getByRole('button', { name: 'Add Default consumer IDs', exact: true });
    await expect(addButton).toHaveAccessibleDescription('Select at least 1 target consumer.');
    await expect(save).toBeDisabled();

    // Re-adding restores default, and adding a second row selects ready Reviewer (skipping pending).
    await addButton.click();
    await expect(save).toBeEnabled();
    await addButton.click();
    const second = group.getByRole('button', { name: 'Default consumer IDs 2', exact: true });
    await expect(second).toHaveText(`Reviewer (${reviewerId})`);
    await expect(addButton).toBeDisabled();

    // Picker menu disables already-targeted and pending consumers so duplicates and pending picks are prevented.
    await second.click();
    await expect(
      page.getByRole('option', { name: /CMA Agent \(default\).*Already targeted/ }),
    ).toHaveAttribute('aria-disabled', 'true');
    await expect(
      page.getByRole('option', {
        name: new RegExp(`Pending Bot \\(${pendingId}, pending\\).*Pending setup`),
      }),
    ).toHaveAttribute('aria-disabled', 'true');
    await page.keyboard.press('Escape');

    // Lowering max_targets below the current count flags overflow on row 2 and disables Save routing.
    const maxInput = dialog.getByRole('spinbutton', {
      name: 'Maximum consumers per event',
      exact: true,
    });
    await maxInput.fill('1');
    await expect(
      group.getByText('Select at most 1 target consumer (channel maximum is 1).', { exact: true }),
    ).toBeVisible();
    await expect(second).toHaveAttribute('aria-invalid', 'true');
    await expect(second).toHaveAccessibleDescription(
      'Select at most 1 target consumer (channel maximum is 1).',
    );
    await expect(save).toBeDisabled();

    // Restoring max_targets=2 saves the valid additional ready consumer.
    await maxInput.fill('2');
    await expect(save).toBeEnabled();
    await save.click();
    await expect(dialog.getByText('Changes saved.', { exact: true })).toBeVisible();
    expect(fixture.writes).toHaveLength(2);
    expect((fixture.writes[1]!.body.routing as Record<string, unknown>).default_targets).toEqual([
      'default',
      reviewerId,
    ]);

    // A rejected save maps the server error to the field and preserves the saved valid list on reload.
    fixture.rejectNext('/routing/default_targets: must name 1 to max_targets ready consumers');
    await second.click();
    await page.getByRole('option', { name: `Triage (${triageId})`, exact: true }).click();
    await save.click();
    await expect(dialog.getByRole('alert')).toContainText(
      'Default consumer IDs: must name 1 to max_targets ready consumers',
    );
    await expect(
      group.getByRole('button', { name: 'Default consumer IDs 1', exact: true }),
    ).toHaveAttribute('aria-invalid', 'true');
    await expect(dialog.getByText('Changes saved.', { exact: true })).toHaveCount(0);

    await page.reload();
    await fixture.open();
    await dialog.getByRole('tab', { name: 'Agent & Replies' }).click();
    const reloadedGroup = dialog.getByRole('group', { name: 'Default consumer IDs', exact: true });
    await expect(
      reloadedGroup.getByRole('button', { name: 'Default consumer IDs 1', exact: true }),
    ).toHaveText('CMA Agent (default)');
    await expect(
      reloadedGroup.getByRole('button', { name: 'Default consumer IDs 2', exact: true }),
    ).toHaveText(`Reviewer (${reviewerId})`);
    checkBoundary(fixture.boundary);
  });

  const invalidDrafts = [
    {
      name: 'blank',
      targets: [''],
      rowIndex: 0,
      visibleText: '(empty)',
      error: 'Use "default" or "csm_" followed by 12 lowercase hex characters.',
      repairByRemove: false,
    },
    {
      name: 'whitespace-only',
      targets: ['   '],
      rowIndex: 0,
      visibleText: '(empty)',
      error: 'Use "default" or "csm_" followed by 12 lowercase hex characters.',
      repairByRemove: false,
    },
    {
      name: 'malformed',
      targets: ['reviewer'],
      rowIndex: 0,
      visibleText: 'reviewer',
      error: 'Use "default" or "csm_" followed by 12 lowercase hex characters.',
      repairByRemove: false,
    },
    {
      name: 'unknown',
      targets: [unknownId],
      rowIndex: 0,
      visibleText: unknownId,
      error: 'Choose a consumer attached to this channel.',
      repairByRemove: false,
    },
    {
      name: 'pending',
      targets: [pendingId],
      rowIndex: 0,
      visibleText: `Pending Bot (${pendingId}, pending)`,
      error: 'Wait until this consumer finishes setup before routing events to it.',
      repairByRemove: false,
    },
    {
      name: 'duplicate',
      targets: ['default', 'default'],
      rowIndex: 1,
      visibleText: 'CMA Agent (default)',
      error: 'Each target consumer can only be listed once.',
      repairByRemove: true,
    },
  ] as const;

  for (const draft of invalidDrafts) {
    test(`LOCAL default consumer IDs reject ${draft.name} draft and recover cleanly`, async ({
      page,
      baseURL,
    }) => {
      const fixture = await openChannelRouting(page, baseURL!, { defaultTargets: draft.targets });
      const dialog = page.getByRole('complementary', { name: 'Channel settings', exact: true });
      await dialog.getByRole('tab', { name: 'Agent & Replies' }).click();
      const group = dialog.getByRole('group', { name: 'Default consumer IDs', exact: true });
      const save = dialog.getByRole('button', { name: 'Save routing', exact: true });
      const offending = group.getByRole('button', {
        name: `Default consumer IDs ${draft.rowIndex + 1}`,
        exact: true,
      });

      await expect(offending).toHaveText(draft.visibleText);
      await expect(offending).toHaveAttribute('aria-invalid', 'true');
      await expect(offending).toHaveAccessibleDescription(draft.error);
      await expect(group.getByText(draft.error, { exact: true })).toBeVisible();
      await expect(save).toBeDisabled();
      expect(fixture.writes).toHaveLength(0);

      if (draft.repairByRemove) {
        await group
          .getByRole('button', {
            name: `Remove Default consumer IDs ${draft.rowIndex + 1}`,
            exact: true,
          })
          .click();
      } else {
        await offending.click();
        await page.getByRole('option', { name: 'CMA Agent (default)', exact: true }).click();
      }
      await expect(group.getByText(draft.error, { exact: true })).toHaveCount(0);
      await expect(save).toBeEnabled();
      await save.click();
      await expect(dialog.getByText('Changes saved.', { exact: true })).toBeVisible();
      expect(fixture.writes).toHaveLength(1);
      expect((fixture.writes[0]!.body.routing as Record<string, unknown>).default_targets).toEqual([
        'default',
      ]);
      checkBoundary(fixture.boundary);
    });
  }

  test('LOCAL default consumer IDs enforce the global maximum of 8 targets', async ({
    page,
    baseURL,
  }) => {
    const sevenReady = Array.from({ length: 7 }, (_, i) =>
      consumer(`csm_00000000000${i}`, `ready_${i}`, `Ready ${i}`, false),
    );
    const nineTargets = ['default', ...sevenReady.map((item) => item.id), 'default'];
    const fixture = await openChannelRouting(page, baseURL!, {
      consumers: sevenReady,
      defaultTargets: nineTargets,
      maxTargets: 8,
    });
    const dialog = page.getByRole('complementary', { name: 'Channel settings', exact: true });
    await dialog.getByRole('tab', { name: 'Agent & Replies' }).click();
    const group = dialog.getByRole('group', { name: 'Default consumer IDs', exact: true });
    const save = dialog.getByRole('button', { name: 'Save routing', exact: true });
    const ninth = group.getByRole('button', { name: 'Default consumer IDs 9', exact: true });

    await expect(
      group.getByText('Select at most 8 target consumers (channel maximum is 8).', { exact: true }),
    ).toBeVisible();
    await expect(ninth).toHaveAttribute('aria-invalid', 'true');
    await expect(ninth).toHaveAccessibleDescription(
      /Select at most 8 target consumers \(channel maximum is 8\)\./,
    );
    await expect(save).toBeDisabled();

    await group.getByRole('button', { name: 'Remove Default consumer IDs 9', exact: true }).click();
    await expect(save).toBeEnabled();
    await save.click();
    await expect(dialog.getByText('Changes saved.', { exact: true })).toBeVisible();
    expect(fixture.writes).toHaveLength(1);
    expect((fixture.writes[0]!.body.routing as Record<string, unknown>).default_targets).toEqual(
      nineTargets.slice(0, 8),
    );
    checkBoundary(fixture.boundary);
  });
}
