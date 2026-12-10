import { SectionNavigation } from '../ui/SectionNavigation';
import type { OperatorClient } from './client';
import { RuntimeSwitches } from './RuntimeSwitches';
import { EffectiveConfig } from './EffectiveConfig';
import { PlatformSettings } from './PlatformSettings';
import { settingsSectionHref, settingsSections, type SettingsSection } from './settingsSections';
import { navigateAppPath } from '../routing/navigationGuard';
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
        onNavigate={navigateAppPath}
      />
      <div className="operator-settings-content">
        {section === 'warm-pools' ? (
          <WarmPools client={client} />
        ) : (
          <PlatformSettings client={client} canReadAudit={canReadAudit} section={section} />
        )}
        {section === 'feature-switches' && <RuntimeSwitches client={client} />}
        {section === 'service-configuration' && <EffectiveConfig client={client} />}
      </div>
    </section>
  );
}
