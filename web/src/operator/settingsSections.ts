import {
  readSearch,
  writeSearch,
  type AddressSearch,
  type SearchOf,
} from '../routing/addressSearch';
import { operationsRoute, routePath } from '../routing/routes';
import { scalarDefinitions } from './scalarSettings';

export const warmPoolsLabel = 'Warm Pools';

// The one table of Platform settings sections and their items. A stored setting's label is
// also its card title; panels are the tools shown beside the stored settings.
const table = [
  { id: 'warm-pools', label: warmPoolsLabel, settings: [], panels: [] },
  {
    id: 'sandbox-limits',
    label: 'Sandbox Limits',
    settings: scalarDefinitions.filter((field) => field.category === 'sandbox-limits'),
    panels: [],
  },
  {
    id: 'feature-switches',
    label: 'Feature Switches',
    settings: [
      ...scalarDefinitions.filter((field) => field.category === 'feature-switches'),
      { id: 'marketplace', label: 'Marketplace' },
    ],
    panels: [{ id: 'runtime-switches', label: 'Runtime switches' }],
  },
  {
    id: 'service-configuration',
    label: 'Service Configuration and Spend',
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
      ...scalarDefinitions.filter((field) => field.category === 'service-configuration'),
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

type Place = Pick<SearchOf<typeof operationsRoute>, 'section' | 'item' | 'hash'>;

const anchor = 'setting-';
export const isSettingAnchor = (hash: string) => hash.startsWith(anchor);

export function settingsSection({ section, hash }: Place): SettingsSection {
  if (isSettingAnchor(hash)) return storedSettingSection(hash.slice(anchor.length));
  if (!section) return table[0].id;
  return settingsSections.find(({ id }) => id === section)?.id ?? 'service-configuration';
}

/** The selected item of the section. A setting anchor shows its whole section. */
export function settingsItem(place: Place): SettingsItemId | undefined {
  if (isSettingAnchor(place.hash)) return undefined;
  return settingsSectionItems(settingsSection(place)).find(({ id }) => id === place.item)?.id;
}

/** A link within Operations. It keeps the filters and drops a setting anchor. */
function settingsHref(at: AddressSearch, section: SettingsSection, item: SettingsItemId | '' = '') {
  const anchored = isSettingAnchor(readSearch(operationsRoute, at).hash);
  const place = { tab: 'settings', section, item, ...(anchored && { hash: '' }) } as const;
  const { search, hash } = writeSearch(operationsRoute, place, at);
  return routePath({ kind: 'operations' }) + search + hash;
}

export function settingsSectionHref(section: SettingsSection, at: AddressSearch) {
  return settingsHref(at, section);
}

export function settingsItemHref(item: SettingsItemId, at: AddressSearch) {
  return settingsHref(at, itemSection(item), item);
}
