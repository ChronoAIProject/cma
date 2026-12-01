import { focusRouteDestination } from '../routing/routeFocus';
import type { AgentPanel } from './AgentSidePanel';

const labels = { browser: 'Screen', activity: 'Operations', files: 'Files' } as const;
type ComputerTab = keyof typeof labels;

export function AgentComputerTabs({
  panel,
  showActivity,
  onSelect,
}: {
  readonly panel: AgentPanel;
  readonly showActivity: boolean;
  readonly onSelect?: (panel: ComputerTab) => void;
}) {
  const tabs: readonly ComputerTab[] = showActivity
    ? ['browser', 'activity', 'files']
    : ['browser', 'files'];
  return (
    <div className="agent-computer__tabs" role="tablist" aria-label="Agent computer views">
      {tabs.map((tab, index) => (
        <button
          key={tab}
          type="button"
          role="tab"
          id={`computer-tab-${tab}`}
          aria-controls={`computer-page-${tab}`}
          aria-selected={panel === tab}
          tabIndex={panel === tab ? 0 : -1}
          onClick={() => onSelect?.(tab)}
          onKeyDown={(event) => {
            if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
            event.preventDefault();
            const next =
              event.key === 'Home'
                ? 0
                : event.key === 'End'
                  ? tabs.length - 1
                  : (index + (event.key === 'ArrowRight' ? 1 : tabs.length - 1)) % tabs.length;
            const destination = tabs[next]!;
            onSelect?.(destination);
            focusRouteDestination(
              event.currentTarget.parentElement?.querySelector<HTMLElement>(
                `#computer-tab-${destination}`,
              ),
            );
          }}
        >
          {labels[tab]}
        </button>
      ))}
    </div>
  );
}
