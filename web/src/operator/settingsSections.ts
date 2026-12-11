// The one table of Platform settings sections and their items. A stored setting's label is
// also its card title; panels are the tools shown beside the stored settings.
const table = [
  { id: 'warm-pools', label: 'Warm pools', settings: [], panels: [] },
  {
    id: 'sandbox-limits',
    label: 'Sandbox limits',
    settings: [
      { id: 'auto_pause', label: 'Automatic pause' },
      { id: 'idle_threshold', label: 'Idle threshold' },
      { id: 'sandboxes_per_user', label: 'Sandboxes per user' },
      { id: 'visitor_sandboxes', label: 'Visitor Sandboxes' },
      { id: 'visitor_launches', label: 'Visitor launches per day' },
    ],
    panels: [],
  },
  {
    id: 'feature-switches',
    label: 'Feature switches',
    settings: [
      { id: 'measured_usage', label: 'Measured usage' },
      { id: 'triggers_enabled', label: 'Triggers' },
      { id: 'trigger_orchestration', label: 'Trigger orchestration' },
      { id: 'marketplace', label: 'Marketplace' },
    ],
    panels: [{ id: 'runtime-switches', label: 'Runtime switches' }],
  },
  {
    id: 'service-configuration',
    label: 'Service configuration and spend',
    settings: [
      { id: 'spend_controls', label: 'Spend controls' },
      { id: 'platform_period', label: 'Platform period' },
      { id: 'cloud_metering', label: 'Cloud metering' },
      { id: 'default_owner_policy', label: 'Default owner policy' },
      { id: 'owner_overrides', label: 'Owner overrides' },
      { id: 'request_models', label: 'Request models' },
      { id: 'sandbox_profile', label: 'Default Sandbox Profile' },
      { id: 'workspace_profile', label: 'Default Workspace Profile' },
      { id: 'agent_profile', label: 'Default Agent Profile' },
      { id: 'agent_log_retention', label: 'Agent log retention' },
    ],
    panels: [
      { id: 'spend-status', label: 'Spend status' },
      { id: 'startup-snapshot', label: 'Startup snapshot' },
    ],
  },
] as const;

type Entry = (typeof table)[number];
export type SettingsSection = Entry['id'];
export type StoredSettingId = Entry['settings'][number]['id'];
export type SettingsPanel = Entry['panels'][number]['id'];
export type SettingsItemId = StoredSettingId | SettingsPanel;

interface Item<Id extends string> {
  readonly id: Id;
  readonly label: string;
}

export interface SettingsSectionEntry {
  readonly id: SettingsSection;
  readonly label: string;
  readonly settings: readonly Item<StoredSettingId>[];
  readonly panels: readonly Item<SettingsPanel>[];
}

export const settingsSections: readonly SettingsSectionEntry[] = table;

export function settingsLinkTitle(label: string) {
  return label.replace(/\b[a-z]\w*/g, (word) =>
    word === 'and' || word === 'per' ? word : word[0]!.toUpperCase() + word.slice(1),
  );
}

/** A section's items in navigation order: its stored settings, then its panels. */
export function settingsSectionItems(section: SettingsSection): readonly Item<SettingsItemId>[] {
  const entry = settingsSections.find(({ id }) => id === section);
  return entry ? [...entry.settings, ...entry.panels] : [];
}

/** The id and card title of a stored setting. */
export function storedSetting(id: StoredSettingId) {
  const settings = settingsSections.flatMap((section) => section.settings);
  return { id, title: settings.find((setting) => setting.id === id)?.label ?? id };
}

export function isStoredSetting(id: string): id is StoredSettingId {
  return settingsSections.some(({ settings }) => settings.some((setting) => setting.id === id));
}

export function storedSettingSection(id: string): SettingsSection {
  return (
    settingsSections.find(({ settings }) => settings.some((setting) => setting.id === id))?.id ??
    'service-configuration'
  );
}

function itemSection(id: string): SettingsSection {
  return (
    settingsSections.find(({ panels }) => panels.some((panel) => panel.id === id))?.id ??
    storedSettingSection(id)
  );
}

/** Whether a view shows an item: as part of its whole section, or as the selected item. */
export function showsSettingsItem(
  section: SettingsSection,
  item: SettingsItemId | undefined,
  id: string,
): boolean {
  return item === undefined ? itemSection(id) === section : item === id;
}

export function settingsSection(url: URL): SettingsSection {
  const tab = url.searchParams.get('tab');
  if (tab === 'warm_pools') return 'warm-pools';
  if (tab === 'effective_config') return 'service-configuration';
  if (url.hash.startsWith('#setting-'))
    return storedSettingSection(url.hash.slice('#setting-'.length));
  if (!url.searchParams.has('section')) return table[0].id;
  return (
    settingsSections.find(({ id }) => id === url.searchParams.get('section'))?.id ??
    'service-configuration'
  );
}

/** The selected item of the URL's section. A setting anchor shows its whole section. */
export function settingsItem(url: URL): SettingsItemId | undefined {
  if (url.hash.startsWith('#setting-')) return undefined;
  const id = url.searchParams.get('item');
  return settingsSectionItems(settingsSection(url)).find((item) => item.id === id)?.id;
}

function settingsHref(section: SettingsSection, item?: SettingsItemId) {
  const url = new URL(window.location.href);
  url.searchParams.set('tab', 'settings');
  url.searchParams.set('section', section);
  if (item === undefined) url.searchParams.delete('item');
  else url.searchParams.set('item', item);
  if (url.hash.startsWith('#setting-')) url.hash = '';
  return url.pathname + url.search + url.hash;
}

export function settingsSectionHref(section: SettingsSection) {
  return settingsHref(section);
}

export function settingsItemHref(item: SettingsItemId) {
  return settingsHref(itemSection(item), item);
}
