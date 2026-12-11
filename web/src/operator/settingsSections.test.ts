import { expect, it } from 'vitest';
import { settingsInventory } from './settingsInventory';
import { settingsSections, storedSettingSection } from './settingsSections';
import { settings } from './testFixtures';

it('lists every stored setting once, in card order, under the title of its card', () => {
  const inventory = settingsInventory(settings);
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
