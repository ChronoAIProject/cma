import { Picker } from '../ui/Picker';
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
import { usePageAddress } from '../routing/useRouter';
import { WarmPools } from './WarmPools';
import styles from './SettingsLayout.module.css';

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
  const address = usePageAddress('operations');
  const read = usePlatformSettings(client, section !== 'warm-pools');
  const shows = (id: SettingsItemId) => showsSettingsItem(section, item, id);
  // Reserve the full section until its initial editor read settles. Independent
  // panels keep fetching in parallel, including when the editor is unavailable.
  const pendingSection = !item && !read.editorBasis && read.isFetching && !read.error;
  const links = settingsSections.map(({ id, label }) => ({
    id,
    label,
    href: settingsSectionHref(id, address),
    children: settingsSectionItems(id)
      .filter((child) => supportsSetting(child.id, read.data?.settings))
      .map((child) => ({
        ...child,
        label: settingsLinkTitle(child.label),
        href: settingsItemHref(child.id, address),
      })),
  }));
  const choices = links.flatMap(({ id, label, href, children }) => [
    { id, label, href },
    ...children,
  ]);
  return (
    <section aria-label="Platform settings" className={styles.layout}>
      <div className={styles.rail}>
        <SectionNavigation
          label="Platform settings sections"
          current={item ?? section}
          items={links}
          onNavigate={navigateAppPath}
        />
      </div>
      <div className={styles.compact}>
        <Picker
          label="Find a setting or section"
          searchable
          wrapOptionLabels
          value={item ?? section}
          options={choices.map(({ id, label }) => ({ value: id, label }))}
          onChange={(id) => {
            const next = choices.find((choice) => choice.id === id);
            if (next && id !== (item ?? section)) navigateAppPath(next.href);
          }}
        />
      </div>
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
        {shows('runtime-switches') && (
          <div hidden={pendingSection}>
            <RuntimeSwitches client={client} />
          </div>
        )}
        {shows('startup-snapshot') && (
          <div hidden={pendingSection}>
            <EffectiveConfig client={client} />
          </div>
        )}
      </div>
    </section>
  );
}
