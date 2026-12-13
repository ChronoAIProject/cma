import { SectionNavigation } from '../ui/SectionNavigation';
import type { OperatorClient } from './client';
import { RuntimeSwitches } from './RuntimeSwitches';
import { EffectiveConfig } from './EffectiveConfig';
import { usePlatformSettings } from '../data/operator';
import { supportsSetting } from './scalarSettings';
import { PlatformSettingsView } from './PlatformSettings';
import {
  settingsItemHref,
  settingsLinkTitle,
  settingsSectionHref,
  settingsSectionItems,
  settingsSections,
  showsSettingsItem,
  type SettingsItemId,
  type SettingsSection,
} from './settingsSections';
import { navigateAppPath } from '../routing/navigationGuard';
import { WarmPools } from './WarmPools';

export function PlatformSettingsPage({
  client,
  canReadAudit,
  section,
  item,
}: {
  readonly client: OperatorClient;
  readonly canReadAudit: boolean;
  readonly section: SettingsSection;
  readonly item?: SettingsItemId;
}) {
  const read = usePlatformSettings(client, section !== 'warm-pools');
  const shows = (id: SettingsItemId) => showsSettingsItem(section, item, id);
  return (
    <section aria-label="Platform settings" className="operator-settings-layout">
      <SectionNavigation
        label="Platform settings sections"
        current={item ?? section}
        items={settingsSections.map(({ id, label }) => ({
          id,
          label,
          href: settingsSectionHref(id),
          children: settingsSectionItems(id)
            .filter((child) => supportsSetting(child.id, read.data?.settings))
            .map((child) => ({
              ...child,
              label: settingsLinkTitle(child.label),
              href: settingsItemHref(child.id),
            })),
        }))}
        onNavigate={navigateAppPath}
      />
      <div className="operator-settings-content">
        {section === 'warm-pools' ? (
          <WarmPools client={client} />
        ) : (
          <PlatformSettingsView
            read={read}
            client={client}
            canReadAudit={canReadAudit}
            section={section}
            item={item}
          />
        )}
        {shows('runtime-switches') && <RuntimeSwitches client={client} />}
        {shows('startup-snapshot') && <EffectiveConfig client={client} />}
      </div>
    </section>
  );
}
