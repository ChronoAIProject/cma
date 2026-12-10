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

export function settingsSection(url: URL): SettingsSection {
  const tab = url.searchParams.get('tab');
  if (tab === 'warm_pools') return 'warm-pools';
  if (tab === 'effective_config') return 'service-configuration';
  if (url.hash.startsWith('#setting-'))
    return storedSettingSection(url.hash.slice('#setting-'.length));
  if (!url.searchParams.has('section')) return settingsSections[0].id;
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
