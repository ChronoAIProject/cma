import { readSearch } from '../routing/addressSearch';
import { operationsRoute } from '../routing/routes';
import { afterEach, expect, it } from 'vitest';
import { settingsInventory } from './settingsInventory';
import {
  settingsItem,
  settingsItemHref,
  settingsSection,
  settingsSectionHref,
  settingsSections,
  storedSettingSection,
} from './settingsSections';
import { settings } from './testFixtures';

afterEach(() => window.history.replaceState(null, '', '/'));

it('lists every stored setting once, in card order, under the title of its card', () => {
  const inventory = settingsInventory({
    ...settings,
    concurrency: { ordinary_relay_requests: null, file_preview_concurrency: null },
  });
  const navigation = settingsSections.flatMap((section) => section.settings);
  expect(Object.fromEntries(navigation.map(({ id, label }) => [id, label]))).toEqual(
    Object.fromEntries(inventory.map(({ id, title }) => [id, title])),
  );
  expect(navigation).toHaveLength(inventory.length);
  for (const section of settingsSections)
    expect(section.settings.map(({ id }) => id)).toEqual(
      inventory.filter(({ id }) => storedSettingSection(id) === section.id).map(({ id }) => id),
    );
});

it.each([
  ['auto_pause', 'sandbox-limits'],
  ['idle_threshold', 'sandbox-limits'],
  ['sandboxes_per_user', 'sandbox-limits'],
  ['visitor_sandboxes', 'sandbox-limits'],
  ['visitor_launches', 'sandbox-limits'],
  ['measured_usage', 'feature-switches'],
  ['triggers_enabled', 'feature-switches'],
  ['trigger_orchestration', 'feature-switches'],
  ['marketplace', 'feature-switches'],
  ['spend_controls', 'service-configuration'],
  ['agent_log_retention', 'service-configuration'],
  ['runtime-switches', 'service-configuration'],
  ['unknown', 'service-configuration'],
])('places the stored setting %s in %s', (id, section) => {
  expect(storedSettingSection(id)).toBe(section);
});

it.each([
  ['section=sandbox-limits&item=auto_pause', 'sandbox-limits', 'auto_pause'],
  ['section=feature-switches&item=runtime-switches', 'feature-switches', 'runtime-switches'],
  ['section=service-configuration&item=spend-status', 'service-configuration', 'spend-status'],
  ['section=sandbox-limits', 'sandbox-limits', undefined],
  ['section=sandbox-limits&item=unknown', 'sandbox-limits', undefined],
  ['section=sandbox-limits&item=measured_usage', 'sandbox-limits', undefined],
  ['section=sandbox-limits&item=startup-snapshot', 'sandbox-limits', undefined],
  ['section=warm-pools&item=auto_pause', 'warm-pools', undefined],
  ['item=auto_pause', 'warm-pools', undefined],
  ['section=sandbox-limits&item=auto_pause#setting-auto_pause', 'sandbox-limits', undefined],
  ['item=auto_pause#setting-cloud_metering', 'service-configuration', undefined],
])('reads tab=settings&%s as section %s with item %s', (query, section, item) => {
  const url = new URL('/operations?tab=settings&' + query, 'http://localhost');
  const search = readSearch(operationsRoute, url);
  expect(settingsSection(search)).toBe(section);
  expect(settingsItem(search)).toBe(item);
});

it('links to a section or an item, keeping other parameters and dropping a setting anchor', () => {
  const at = new URL(
    '/operations?tab=settings&owner=o&section=sandbox-limits&item=auto_pause#setting-auto_pause',
    'http://localhost',
  );
  const href = (rest: string) => '/operations?tab=settings&owner=o&section=' + rest;
  expect(settingsSectionHref('feature-switches', at)).toBe(href('feature-switches'));
  expect(settingsItemHref('runtime-switches', at)).toBe(
    href('feature-switches&item=runtime-switches'),
  );
  expect(settingsItemHref('idle_threshold', at)).toBe(href('sandbox-limits&item=idle_threshold'));
  expect(settingsItemHref('spend-status', at)).toBe(
    href('service-configuration&item=spend-status'),
  );
});
