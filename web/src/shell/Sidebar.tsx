import { IconPanelLeftOutline16, IconPlusOutline16, IconSearchOutline16 } from '../ui/icons';
import type { ReactNode } from 'react';
import type { AppRoute } from '../routing/routes';
import { routePath } from '../routing/routes';
import { pixelBrand } from '../assets/brand/pixel/identity';
import { useBrandTheme } from '../brand/AgentMascot';
import { ThemeButton } from '../theme/ThemeButton';
import { NewAgentEntry, type NewAgentAction } from './HomeMasthead';
import './Sidebar.css';
import styles from './Sidebar.module.css';

/** A service destination in the sidebar footer. */
export interface SidebarLink {
  readonly id: string;
  readonly label: string;
  readonly icon: ReactNode;
  readonly route: AppRoute;
  readonly current: boolean;
}

/**
 * New agent, shown whenever the caller could ever create one.
 *
 * A reason makes it disabled rather than absent (§12.4): in Shared or
 * Organization scope the control used to vanish, which read as the feature
 * having gone away rather than as "switch scope first".
 */
export interface SidebarNewAgent extends NewAgentAction {
  /** Purely visual emphasis on the task-creation landing; never exposes aria-current. */
  readonly active?: boolean;
  readonly label?: string;
  readonly icon?: ReactNode;
}

interface SidebarProps {
  readonly collapsed: boolean;
  readonly onToggleCollapsed?: () => void;
  readonly account: ReactNode;
  readonly showTheme?: boolean;
  readonly navigation?: ReactNode;
  readonly newAgent?: SidebarNewAgent;
  readonly onNewAgentNavigate?: () => void;
  /** Opens the command menu. Absent where there is nothing to search. */
  readonly onSearch?: () => void;
  readonly links?: readonly SidebarLink[];
  readonly onHome?: () => void;
  readonly onNavigate?: (route: AppRoute) => void;
}

const SHORTCUT_HINT =
  typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.userAgent) ? '⌘K' : 'Ctrl K';

function plainClick(event: React.MouseEvent) {
  return !(event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey);
}

export function Sidebar({
  collapsed,
  onToggleCollapsed,
  account,
  showTheme = true,
  navigation,
  newAgent,
  onNewAgentNavigate,
  onSearch,
  links = [],
  onHome,
  onNavigate,
}: SidebarProps) {
  const appearance = useBrandTheme();
  const brand = collapsed ? pixelBrand.mark : pixelBrand.lockup;
  const unavailableId = 'sidebar-new-agent-reason';
  return (
    <aside
      className={`sidebar${collapsed ? ' sidebar--collapsed' : ''}`}
      aria-label="Application navigation"
    >
      <div className="sidebar__head">
        <a
          className="sidebar__brand"
          href="/"
          aria-label="CMA home"
          title="ChronoAI Managed Agent"
          onClick={(event) => {
            if (!plainClick(event)) return;
            if (!onHome && !onNavigate) return;
            event.preventDefault();
            if (onHome) onHome();
            else onNavigate?.({ kind: 'home' });
          }}
        >
          <img
            src={brand[appearance]}
            alt=""
            width={collapsed ? 32 : brand.width}
            height={collapsed ? 32 : brand.height}
          />
        </a>
        {onToggleCollapsed === undefined ? null : (
          <button
            type="button"
            className="sidebar__toggle"
            aria-label={collapsed ? 'Show navigation' : 'Hide navigation'}
            aria-expanded={!collapsed}
            onClick={onToggleCollapsed}
          >
            <IconPanelLeftOutline16 />
          </button>
        )}
      </div>
      {newAgent === undefined && onSearch === undefined ? null : (
        <div className={`sidebar__actions ${styles.sidebarActions}`}>
          {newAgent === undefined ? null : newAgent.label === undefined &&
            newAgent.icon === undefined ? (
            <NewAgentEntry
              {...newAgent}
              collapsed={collapsed}
              sidebar
              onCreate={() => {
                onNewAgentNavigate?.();
                newAgent.onCreate();
              }}
            />
          ) : (
            <>
              <button
                type="button"
                className={`sidebar__new ${newAgent.active ? `sidebar__new--active ${styles.sidebarLegacyButtonActive}` : ''}`}
                aria-label={newAgent.label ?? 'New agent'}
                title={collapsed ? (newAgent.label ?? 'New agent') : undefined}
                aria-disabled={newAgent.unavailableReason === undefined ? undefined : true}
                aria-describedby={
                  newAgent.unavailableReason === undefined ? undefined : unavailableId
                }
                onClick={() => {
                  if (newAgent.unavailableReason === undefined) newAgent.onCreate();
                }}
              >
                {newAgent.icon ?? <IconPlusOutline16 />}
                <span>{newAgent.label ?? 'New agent'}</span>
              </button>
              {newAgent.unavailableReason === undefined ? null : (
                <p id={unavailableId} className="sidebar__reason" hidden={collapsed}>
                  {newAgent.unavailableReason}
                </p>
              )}
            </>
          )}
          {onSearch === undefined ? null : (
            <button
              type="button"
              className="sidebar__search"
              aria-label="Search"
              aria-keyshortcuts="Meta+K Control+K"
              title={collapsed ? `Search (${SHORTCUT_HINT})` : undefined}
              onClick={onSearch}
            >
              <IconSearchOutline16 />
              <span>Search</span>
              <kbd className="sidebar__kbd">{SHORTCUT_HINT}</kbd>
            </button>
          )}
        </div>
      )}
      <div className="sidebar__navigation" hidden={collapsed}>
        {navigation}
      </div>
      {links.length === 0 ? null : (
        <nav className="sidebar__services" aria-label="Services">
          {links.map((link) => (
            <a
              key={link.id}
              className="sidebar__link"
              href={routePath(link.route)}
              aria-label={link.label}
              aria-current={link.current ? 'page' : undefined}
              title={link.label}
              onClick={(event) => {
                if (!plainClick(event) || onNavigate === undefined) return;
                event.preventDefault();
                onNavigate(link.route);
              }}
            >
              {link.icon}
              <span>{link.label}</span>
            </a>
          ))}
        </nav>
      )}
      <div className="sidebar__account">
        {account}
        {showTheme ? <ThemeButton placement="sidebar__theme" /> : null}
      </div>
    </aside>
  );
}
