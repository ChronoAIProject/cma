import { useContext, type ReactNode } from 'react';
import { SidebarContext } from '../shell/sidebarContext';
import { Button } from '../ui/Button';
import { IconPanelLeftOutline16 } from '../ui/icons';
import frame from '../preparation/PreparationFrame.module.css';
import './AgentHeader.css';

export function AgentToolbarFrame({
  ownerLayout = false,
  identity,
  children,
}: {
  readonly ownerLayout?: boolean;
  readonly identity: ReactNode;
  readonly children?: ReactNode;
}) {
  const sidebar = useContext(SidebarContext);
  return (
    <header
      className={
        ownerLayout ? `agent-toolbar ${frame.taskHeader} ${frame.activeHeader}` : 'agent-toolbar'
      }
      data-agent-toolbar=""
    >
      <div
        className={
          ownerLayout ? `agent-toolbar__identity ${frame.identity}` : 'agent-toolbar__identity'
        }
      >
        {sidebar?.collapsed ? (
          <Button
            size="sm"
            icon={<IconPanelLeftOutline16 />}
            aria-label="Show sidebar"
            title="Show sidebar"
            onClick={sidebar.toggle}
          />
        ) : null}
        {identity}
      </div>
      {children}
    </header>
  );
}
