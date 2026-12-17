import { pixelBrand } from '../assets/brand/pixel/identity';
import { useBrandTheme } from '../brand/AgentMascot';
import { ThemeButton } from '../theme/ThemeButton';
import { useId, useState } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { IconLoadingOutline16, IconPlusOutline16, IconWarningOutline16 } from '../ui/icons';
import styles from './HomeMasthead.module.css';
import sidebarStyles from './Sidebar.module.css';

export function HomeMasthead({ action }: { readonly action?: NewAgentAction }) {
  const appearance = useBrandTheme();
  return (
    <>
      <span className={`frame__title frame__title--home ${styles.mastheadIdentity}`}>
        <img src={pixelBrand.mark[appearance]} alt="" width={24} height={24} />
        Home
      </span>
      {action ? <NewAgentEntry {...action} /> : null}
      <ThemeButton placement={`frame__theme ${styles.mastheadTheme}`} />
    </>
  );
}

export interface NewAgentAction {
  readonly onCreate: () => void;
  readonly checking?: boolean;
  readonly unavailableReason?: string;
  readonly inlineGuidance?: string;
}

const checkingMessage = 'Checking access.';

export function NewAgentEntry({
  onCreate,
  checking,
  unavailableReason,
  inlineGuidance,
  collapsed = false,
  sidebar = false,
  active = false,
}: NewAgentAction & {
  readonly collapsed?: boolean;
  readonly sidebar?: boolean;
  readonly active?: boolean;
}) {
  const statusId = useId();
  const reasonId = useId();
  const [settlement, setSettlement] = useState({ checking, readyAfterCheck: false });
  if (settlement.checking !== checking) {
    setSettlement({ checking, readyAfterCheck: settlement.checking === true && !checking });
  }
  const reason = checking ? undefined : unavailableReason;
  const guidance = checking ? unavailableReason : reason ? (inlineGuidance ?? reason) : undefined;
  const message = checking
    ? (unavailableReason ?? checkingMessage)
    : (reason ?? (settlement.readyAfterCheck ? 'You can now create an agent.' : ''));
  const unavailable = checking || reason !== undefined;
  const icon = checking ? (
    <IconLoadingOutline16 />
  ) : reason ? (
    <IconWarningOutline16 size={16} />
  ) : (
    <IconPlusOutline16 />
  );
  const placement = sidebar
    ? `sidebar__agent-button ${sidebarStyles.sidebarEntryButton} ${collapsed ? sidebarStyles.sidebarEntryButtonCollapsed : ''}${active ? ` sidebar__new--active ${sidebarStyles.sidebarAgentActive}` : ''}`
    : styles.mastheadEntryButton;
  return (
    <div className={sidebar ? undefined : styles.mastheadEntry}>
      <Button
        variant="quiet"
        size="responsive"
        icon={icon}
        placement={placement}
        aria-label="New agent"
        title={collapsed ? 'New agent' : undefined}
        aria-busy={checking || undefined}
        aria-disabled={unavailable || undefined}
        aria-describedby={checking ? statusId : reason ? reasonId : undefined}
        onClick={unavailable ? undefined : onCreate}
      >
        {collapsed ? undefined : 'New agent'}
      </Button>
      <AsyncStatus id={statusId} className="sr-only" live="polite">
        {message}
      </AsyncStatus>
      {collapsed || (reason && guidance !== reason) ? (
        <span id={reasonId} hidden>
          {reason}
        </span>
      ) : null}
      {collapsed ? null : (
        <p
          id={guidance === reason ? reasonId : undefined}
          aria-hidden={guidance !== reason || undefined}
          className={sidebar ? sidebarStyles.sidebarEntryReason : styles.mastheadReason}
        >
          {guidance}
        </p>
      )}
    </div>
  );
}
