import { SectionNavigation } from '../ui/SectionNavigation';
import type { OperatorClient } from './client';
import { EffectiveConfig } from './EffectiveConfig';
import { PlatformSettings } from './PlatformSettings';
import { settingsSectionHref, settingsSections, type SettingsSection } from './settingsSections';
import { openSettingsSection } from './useOperationsTab';
import { WarmPools } from './WarmPools';

export function PlatformSettingsPage({
  client,
  canReadAudit,
  section,
}: {
  readonly client: OperatorClient;
  readonly canReadAudit: boolean;
  readonly section: SettingsSection;
}) {
  return (
    <section aria-label="Platform settings" className="operator-settings-layout">
      <SectionNavigation
        label="Platform settings sections"
        current={section}
        items={settingsSections.map((item) => ({ ...item, href: settingsSectionHref(item.id) }))}
        onNavigate={openSettingsSection}
      />
      <div className="operator-settings-content">
        {section === 'warm-pools' ? (
          <WarmPools client={client} />
        ) : (
          <PlatformSettings client={client} canReadAudit={canReadAudit} section={section} />
        )}
        <EffectiveConfig client={client} section={section} />
      </div>
    </section>
  );
}
