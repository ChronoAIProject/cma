import { useContext, useEffect, useId, useLayoutEffect, useRef, type RefObject } from 'react';
import { useOperationsTab } from './useOperationsTab';
import { PageHeader } from '../ui/PageHeader';
import { focusLostToDocument } from '../ui/focus';
import { focusElement } from '../ui/focus/focusElement';
import { Tab, TabList, TabPanel, Tabs, resolveTabSelection } from '../ui/Tabs';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import type { Capability } from '../auth/types';
import type { NotificationsClient } from '../data/notifications/queries';
import type { OperatorClient } from './client';
import { Sandboxes } from './Sandboxes';
import { RuntimeDiagnostics } from './RuntimeDiagnostics';
import { PlatformSettingsPage } from './PlatformSettingsPage';
import { Activity } from './Activity';
import { activityView, operatorViews } from './capabilities';
import { defaultSelection, type MetricsClient } from '../usage/metrics/model';
import { QueryIdentity, type QueryAuthority } from '../data/queryIdentity';
import { prefetchUsageReport } from '../data/usageReport';
import {
  anonymousReportOwner,
  UsageReportOwnerContext,
  type UsageReportOwner,
} from '../usage/metrics/reportOwner';
import './Operations.css';
import styles from './Operations.module.css';

export { canOpenOperations } from './capabilities';
const operationsTabOrder = operatorViews.map((view) => view.id);

export function Operations({
  client,
  capabilities,
  notifications,
  principal = anonymousReportOwner,
  bindingDiagnostics = false,
}: {
  readonly client: OperatorClient;
  readonly capabilities: readonly Capability[];
  readonly notifications?: NotificationsClient;
  readonly principal?: UsageReportOwner;
  readonly bindingDiagnostics?: boolean;
}) {
  const authority = useContext(QueryIdentity);
  const available = operatorViews.filter((view) => capabilities.includes(view.capability));
  const canReadAudit = capabilities.includes(activityView.capability);
  const [selected, setSelected, section, item] = useOperationsTab(
    canReadAudit && !available.length,
  );
  const activeTab = resolveTabSelection(
    selected,
    available.map((view) => view.id),
    operationsTabOrder,
  );
  const selectedView =
    canReadAudit && selected === activityView.id
      ? activityView
      : available.find((view) => view.id === activeTab);
  const id = useId();
  const tabButtons = useRef(new Map<string, HTMLButtonElement>());
  const heading = useRef<HTMLHeadingElement>(null);
  const focusedControl = useRef<HTMLElement | null>(null);
  const hasSandboxes = available.some((view) => view.id === 'sandboxes');
  const prefetchDefault = hasSandboxes && selectedView?.id === 'settings';
  const prefetchRelease = useRef<(() => void) | undefined>(undefined);
  const warmDefault = () => {
    if (prefetchDefault)
      retainDefaultReport(prefetchRelease, client.adminUsageMetrics, principal, authority);
  };
  useDocumentTitle('Operations');
  useEffect(() => {
    // The visible dashboard owns its selected report. Keeping a second default
    // owner here would continue polling it after the user changes filters.
    if (prefetchDefault)
      retainDefaultReport(prefetchRelease, client.adminUsageMetrics, principal, authority);
    return () => {
      const release = prefetchRelease.current;
      prefetchRelease.current = undefined;
      // Let the newly mounted dashboard subscribe in this commit before
      // releasing the prefetch owner; leaving Operations still cancels it.
      queueMicrotask(() => release?.());
    };
  }, [authority, client.adminUsageMetrics, prefetchDefault, principal]);
  useLayoutEffect(() => {
    const focused = focusedControl.current;
    if (!focused || focused.isConnected) return;
    focusedControl.current = null;
    if (selectedView && focusLostToDocument())
      focusElement(tabButtons.current.get(selectedView.id) ?? heading.current);
  }, [selectedView, principal.cacheKey]);
  if (selectedView === undefined) return null;
  const canControl = capabilities.includes('control_any_sandbox');
  const returnView = selectedView.id === 'activity' ? available[0] : undefined;
  return (
    <UsageReportOwnerContext value={principal}>
      <section
        className="operator"
        aria-labelledby={`${id}-heading`}
        onFocusCapture={(event) => {
          focusedControl.current = event.target;
        }}
      >
        <div className="operator-header">
          <PageHeader
            breadcrumb={[
              returnView
                ? {
                    label: 'Operations',
                    href: returnView.id === 'settings' ? '/operations?tab=settings' : '/operations',
                    onSelect: () => setSelected(returnView.id),
                  }
                : { label: 'Operations' },
              { label: selectedView.label },
            ]}
            title={selectedView.id === 'settings' ? selectedView.label : 'Operations'}
            headingId={`${id}-heading`}
            headingRef={heading}
            actions={
              selectedView.id === 'sandboxes' &&
              bindingDiagnostics &&
              principal.principal !== undefined ? (
                <RuntimeDiagnostics key={principal.cacheKey} client={client} />
              ) : undefined
            }
          />
        </div>
        {selectedView.id === 'activity' ? (
          <div className="operator-scroll">
            <Activity
              key={principal.cacheKey}
              client={client}
              canSearchActors={capabilities.includes('read_user_directory')}
            />
          </div>
        ) : (
          <Tabs selected={selected} onSelect={setSelected} order={operationsTabOrder}>
            <TabList className={`operator-tabs ${styles.tabs}`} label="Operations views">
              {available.map((view) => (
                <Tab
                  key={view.id}
                  id={view.id}
                  reveal
                  ref={(element) => {
                    if (element === null) tabButtons.current.delete(view.id);
                    else tabButtons.current.set(view.id, element);
                  }}
                  onHover={view.id === 'sandboxes' ? warmDefault : undefined}
                  onFocus={view.id === 'sandboxes' ? warmDefault : undefined}
                >
                  {view.label}
                </Tab>
              ))}
            </TabList>
            <TabPanel id={selectedView.id} className={`operator-scroll ${styles.panel}`}>
              {selectedView.id === 'sandboxes' ? (
                <Sandboxes
                  key={`usage-${principal.cacheKey}`}
                  client={client}
                  canControl={canControl}
                  principal={principal}
                  capabilities={capabilities}
                />
              ) : null}
              {selectedView.id === 'settings' ? (
                <PlatformSettingsPage
                  section={section}
                  item={item}
                  key={principal.cacheKey}
                  client={client}
                  canReadAudit={canReadAudit}
                  notifications={notifications}
                  canSearchRecipients={canReadAudit && capabilities.includes('read_user_directory')}
                />
              ) : null}
            </TabPanel>
          </Tabs>
        )}
      </section>
    </UsageReportOwnerContext>
  );
}

function retainDefaultReport(
  owner: RefObject<(() => void) | undefined>,
  api: MetricsClient,
  principal: UsageReportOwner,
  authority: QueryAuthority,
) {
  const release = prefetchUsageReport(api, defaultSelection, true, principal, authority);
  // Replace ownership without cancelling a request adopted by the dashboard.
  owner.current?.();
  owner.current = release;
}
