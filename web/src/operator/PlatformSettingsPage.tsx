import { SectionNavigation } from '../ui/SectionNavigation';
import type { OperatorClient } from './client';
import { RuntimeSwitches } from './RuntimeSwitches';
import { EffectiveConfig } from './EffectiveConfig';
import { PlatformSettings } from './PlatformSettings';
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
  const shows = (id: SettingsItemId) => showsSettingsItem(section, item, id);
  return (
    <section aria-label="Platform settings" className="operator-settings-layout">
      <SectionNavigation
        label="Platform settings sections"
        current={item ?? section}
        items={settingsSections.map(({ id, label }) => ({
          id,
          label: settingsLinkTitle(label),
          href: settingsSectionHref(id),
          children: settingsSectionItems(id).map((child) => ({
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
          <PlatformSettings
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
