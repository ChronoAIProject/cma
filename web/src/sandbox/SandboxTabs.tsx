import styles from './SandboxTabs.module.css';
import { useState, type ReactNode } from 'react';
import { Tab, TabList, TabPanel, Tabs } from '../ui/Tabs';
import type { SearchOf } from '../routing/addressSearch';
import type { sandboxRoute } from '../routing/routes';

export type SandboxTab = SearchOf<typeof sandboxRoute>['tab'];

export interface SandboxTabPanel {
  readonly id: SandboxTab;
  readonly label: string;
  readonly content: ReactNode;
  /**
   * Render only after the tab is first selected.
   *
   * For a panel whose content starts its own reads, so a tab nobody opens
   * costs nothing; once opened it stays mounted like the others.
   */
  readonly lazy?: boolean;
}

/**
 * The Sandbox page's tablist and panels — the shared style contracts
 *
 * Every panel stays mounted while hidden, so a scope selection that has not
 * been saved, or a connection check in flight, survives a look at another
 * tab. Arrow keys move and select (automatic activation: switching a panel
 * costs nothing here), Home and End go to the ends, and only the selected tab
 * is in the tab order.
 */
export function SandboxTabs({
  label,
  tabs,
  selected,
  onSelect,
}: {
  readonly label: string;
  readonly tabs: readonly SandboxTabPanel[];
  readonly selected: SandboxTab;
  readonly onSelect: (tab: SandboxTab) => void;
}) {
  const [visited, setVisited] = useState<ReadonlySet<SandboxTab>>(() => new Set([selected]));
  // A selection can also arrive from outside, such as View progress.
  if (!visited.has(selected)) setVisited(new Set([...visited, selected]));
  return (
    <Tabs className={styles['sandbox-tabs']} selected={selected} onSelect={onSelect}>
      <TabList className={styles['sandbox-tabs__list'] ?? ''} label={label}>
        {tabs.map((tab) => (
          <Tab key={tab.id} id={tab.id} reveal>
            {tab.label}
          </Tab>
        ))}
      </TabList>
      {tabs.map((tab) => (
        <TabPanel key={tab.id} id={tab.id} className={styles['sandbox-tabs__panel']} keepMounted>
          {tab.lazy === true && !visited.has(tab.id) ? null : tab.content}
        </TabPanel>
      ))}
    </Tabs>
  );
}
