import { useContext, useEffect, useId, useLayoutEffect, useRef, type RefObject } from 'react';
import { useOperationsTab } from './useOperationsTab';
import { PageHeader } from '../ui/PageHeader';
import { focusLostToDocument } from '../ui/focus';
import { revealHorizontalItem, useRevealHorizontalItem } from '../ui/revealHorizontalItem';
import { useDocumentTitle } from '../ui/useDocumentTitle';
import type { Capability } from '../auth/types';
import type { OperatorClient } from './client';
import { Sandboxes } from './Sandboxes';
import { BindingHolds } from './BindingHolds';
import { PlatformSettings } from './PlatformSettings';
import { WarmPools } from './WarmPools';
import { Activity } from './Activity';
import { EffectiveConfig } from './EffectiveConfig';
import { operatorViews } from './capabilities';
import { defaultSelection, type MetricsClient } from '../usage/metrics/model';
import { QueryIdentity, type QueryAuthority } from '../data/queryIdentity';
import { prefetchUsageReport } from '../data/usageReport';
import {
  anonymousReportOwner,
  UsageReportOwnerContext,
  type UsageReportOwner,
} from '../usage/metrics/reportOwner';
import './Operations.css';

export { canOpenOperations } from './capabilities';

export function Operations({
  client,
  capabilities,
  principal = anonymousReportOwner,
  bindingDiagnostics = false,
}: {
  readonly client: OperatorClient;
  readonly capabilities: readonly Capability[];
  readonly principal?: UsageReportOwner;
  readonly bindingDiagnostics?: boolean;
}) {
  const authority = useContext(QueryIdentity);
  const available = operatorViews.filter((view) => capabilities.includes(view.capability));
  const [selected, setSelected] = useOperationsTab();
  const selectedView = available.find((view) => view.id === selected) ?? available[0];
  const id = useId();
  const tabListRef = useRef<HTMLDivElement>(null);
  const tabButtons = useRef(new Map<string, HTMLButtonElement>());
  const focusedConfigurationControl = useRef<HTMLElement | null>(null);
  const availableIds = available.map((view) => view.id).join(',');
  const hasSandboxes = available.some((view) => view.id === 'sandboxes');
  const prefetchDefault = hasSandboxes && selectedView?.id !== 'sandboxes';
  const prefetchRelease = useRef<(() => void) | undefined>(undefined);
  const warmDefault = () => {
    if (prefetchDefault)
      retainDefaultReport(prefetchRelease, client.adminUsageMetrics, principal, authority);
  };
  useDocumentTitle('Operations');
  useRevealHorizontalItem({
    containerRef: tabListRef,
    itemsRef: tabButtons,
    activeKey: selectedView?.id,
    enabled: selectedView !== undefined,
    layoutKey: availableIds,
  });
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
    const focused = focusedConfigurationControl.current;
    if (!focused || focused.isConnected) return;
    focusedConfigurationControl.current = null;
    if (selectedView && focusLostToDocument()) tabButtons.current.get(selectedView.id)?.focus();
  }, [selectedView, principal.cacheKey]);
  if (selectedView === undefined) return null;
  const canControl = capabilities.includes('control_any_sandbox');
  return (
    <UsageReportOwnerContext value={principal}>
      <section className="operator" aria-labelledby={`${id}-heading`}>
        <div className="operator-header">
          <PageHeader
            breadcrumb={[{ label: 'Operations' }, { label: selectedView.label }]}
            title="Operations"
            headingId={`${id}-heading`}
          />
        </div>
        <div
          className="operator-tabs"
          role="tablist"
          aria-label="Operations views"
          ref={tabListRef}
        >
          {available.map((view, index) => (
            <button
              key={view.id}
              ref={(element) => {
                if (element === null) tabButtons.current.delete(view.id);
                else tabButtons.current.set(view.id, element);
              }}
              id={`${id}-${view.id}`}
              type="button"
              role="tab"
              aria-selected={selectedView.id === view.id}
              aria-controls={`${id}-panel`}
              tabIndex={selectedView.id === view.id ? 0 : -1}
              onClick={() => {
                setSelected(view.id);
                revealHorizontalItem(tabListRef.current, tabButtons.current.get(view.id));
              }}
              onMouseEnter={() => {
                if (view.id === 'sandboxes') warmDefault();
              }}
              onFocus={() => {
                if (view.id === 'sandboxes') warmDefault();
              }}
              onFocusCapture={(event) => {
                focusedConfigurationControl.current =
                  view.id === 'effective_config' ? event.currentTarget : null;
              }}
              onKeyDown={(event) => {
                const next =
                  event.key === 'ArrowRight'
                    ? (index + 1) % available.length
                    : event.key === 'ArrowLeft'
                      ? (index + available.length - 1) % available.length
                      : event.key === 'Home'
                        ? 0
                        : event.key === 'End'
                          ? available.length - 1
                          : undefined;
                if (next === undefined) return;
                event.preventDefault();
                const target = available[next];
                if (target !== undefined) {
                  setSelected(target.id);
                  const button =
                    tabButtons.current.get(target.id) ??
                    document.getElementById(`${id}-${target.id}`);
                  button?.focus();
                  revealHorizontalItem(tabListRef.current, button);
                }
              }}
            >
              {view.label}
            </button>
          ))}
        </div>
        <div
          className="operator-scroll"
          id={`${id}-panel`}
          role="tabpanel"
          aria-labelledby={`${id}-${selectedView.id}`}
          onFocus={(event) => {
            focusedConfigurationControl.current =
              selectedView.id === 'effective_config' && event.target instanceof HTMLElement
                ? event.target
                : null;
          }}
        >
          {selectedView.id === 'sandboxes' ? (
            <>
              {bindingDiagnostics && principal.principal !== undefined && (
                <BindingHolds key={principal.cacheKey} client={client} />
              )}
              <Sandboxes client={client} canControl={canControl} principal={principal} />
            </>
          ) : null}
          {selectedView.id === 'settings' ? (
            <PlatformSettings
              key={principal.cacheKey}
              client={client}
              canReadAudit={capabilities.includes('read_activity_log')}
            />
          ) : null}
          {selectedView.id === 'warm_pools' ? (
            <WarmPools key={principal.cacheKey} client={client} />
          ) : null}
          {selectedView.id === 'activity' ? (
            <Activity
              key={principal.cacheKey}
              client={client}
              canSearchActors={capabilities.includes('read_user_directory')}
            />
          ) : null}
          {selectedView.id === 'effective_config' ? (
            <EffectiveConfig key={principal.cacheKey} client={client} />
          ) : null}
        </div>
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
