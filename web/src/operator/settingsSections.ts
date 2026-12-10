import type { EffectiveConfigRow } from '@cma/client';

export const settingsSections = [
  { id: 'warm-pools', label: 'Warm pools' },
  { id: 'sandbox-limits', label: 'Sandbox limits' },
  { id: 'feature-switches', label: 'Feature switches' },
  { id: 'service-configuration', label: 'Service configuration and spend' },
] as const;

export type SettingsSection = (typeof settingsSections)[number]['id'];

export function storedSettingSection(id: string): SettingsSection {
  switch (id) {
    case 'auto_pause':
    case 'idle_threshold':
    case 'sandboxes_per_user':
    case 'visitor_sandboxes':
    case 'visitor_launches':
      return 'sandbox-limits';
    case 'measured_usage':
    case 'triggers_enabled':
    case 'trigger_orchestration':
    case 'marketplace':
      return 'feature-switches';
    default:
      return 'service-configuration';
  }
}

export function startupSettingSection(row: EffectiveConfigRow): SettingsSection {
  if (
    row.name.includes('WARM_POOL') ||
    row.name.startsWith('CHRONO_NATIVE_POOL_') ||
    row.name.includes('_POOL_PREWARM_') ||
    row.name === 'CHRONO_FIXED_PIN_COLD_POOL_DISCOVERY_ENABLED'
  )
    return 'warm-pools';
  if (
    row.name.startsWith('CHRONO_PUBLIC_OWNER_SANDBOX_LIMIT') ||
    row.name === 'CHRONO_SANDBOX_GLOBAL_LIMIT'
  )
    return 'sandbox-limits';
  if (
    row.kind === 'bool' ||
    row.kind === 'optional_bool' ||
    row.name === 'CHRONO_FEATURE_SWITCHES' ||
    row.bundle === 'CHRONO_FEATURE_SWITCHES'
  )
    return 'feature-switches';
  return 'service-configuration';
}

export function settingsSection(url: URL): SettingsSection {
  const tab = url.searchParams.get('tab');
  if (tab === 'warm_pools') return 'warm-pools';
  if (tab === 'effective_config') return 'service-configuration';
  if (url.hash.startsWith('#setting-'))
    return storedSettingSection(url.hash.slice('#setting-'.length));
  return (
    settingsSections.find(({ id }) => id === url.searchParams.get('section'))?.id ??
    'service-configuration'
  );
}

export function settingsSectionHref(section: SettingsSection) {
  const url = new URL(window.location.href);
  url.searchParams.set('tab', 'settings');
  url.searchParams.set('section', section);
  if (url.hash.startsWith('#setting-')) url.hash = '';
  return url.pathname + url.search + url.hash;
}
