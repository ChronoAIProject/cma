import { pixelBrand } from '../assets/brand/pixel/identity';
import { useBrandTheme } from '../brand/AgentMascot';
import { ThemeButton } from '../theme/ThemeButton';
import { useId, useState } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import { Button } from '../ui/Button';
import { IconLoadingOutline16, IconPlusOutline16, IconWarningOutline16 } from '../ui/icons';

export function HomeMasthead({ action }: { readonly action?: NewAgentAction }) {
  const appearance = useBrandTheme();
  return (
    <>
      {action ? (
        <div className="frame__title frame__title--home">
          <img src={pixelBrand.mark[appearance]} alt="" width={24} height={24} />
          <NewAgentEntry {...action} />
        </div>
      ) : (
        <span className="frame__title frame__title--home">
          <img src={pixelBrand.mark[appearance]} alt="" width={24} height={24} />
          New agent
        </span>
      )}
      <ThemeButton placement="frame__theme" />
    </>
  );
}

export interface NewAgentAction {
  readonly onCreate: () => void;
  readonly checking?: boolean;
  readonly unavailableReason?: string;
}

const checkingMessage = 'Checking access.';

export function NewAgentEntry({
  onCreate,
  checking,
  unavailableReason,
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
  const message = checking
    ? checkingMessage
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
    ? 'sidebar__agent-button' + (active ? ' sidebar__new--active' : '')
    : undefined;
  return (
    <div className={sidebar ? 'sidebar__agent-entry' : 'frame__agent-entry'}>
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
      {collapsed ? (
        <span id={reasonId} hidden>
          {reason}
        </span>
      ) : (
        <p id={reasonId} className={sidebar ? 'sidebar__reason' : 'frame__agent-reason'}>
          {reason}
        </p>
      )}
    </div>
  );
}
