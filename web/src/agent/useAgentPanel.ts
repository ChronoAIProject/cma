import { useCallback, useEffect, useRef, useState, type RefObject } from 'react';
import { focusable } from '../ui/plate';
import type { AgentPanel } from './AgentSidePanel';

export function useAgentPanel(
  viewerId: string,
  agentId: string | undefined,
  conversation?: RefObject<HTMLElement | null>,
) {
  const scope = JSON.stringify([viewerId, agentId]);
  const [selection, setSelection] = useState<{
    scope: string;
    panel: AgentPanel;
    expanded?: boolean;
  }>({
    scope,
    panel: undefined,
  });
  if (selection.scope !== scope) setSelection({ scope, panel: undefined });
  const panel = selection.scope === scope ? selection.panel : undefined;
  const returnComputerFocus = useRef<string | undefined>(undefined);
  const computerExpanded = selection.scope === scope && selection.expanded === true;
  const setPanel = useCallback(
    (panel: AgentPanel, expected?: AgentPanel) =>
      setSelection((current) =>
        current.scope === scope && (expected === undefined || current.panel === expected)
          ? {
              scope,
              panel,
              expanded: panel !== undefined && panel !== 'details' && current.expanded,
            }
          : current,
      ),
    [scope],
  );
  const setComputerOpen = useCallback(
    (open: boolean) =>
      setSelection((current) => {
        if (current.scope !== scope) return current;
        const computerOpen = current.panel !== undefined && current.panel !== 'details';
        if (computerOpen === open) return current;
        return { scope, panel: open ? 'browser' : undefined };
      }),
    [scope],
  );
  const setComputerExpanded = useCallback(
    (expanded: boolean) =>
      setSelection((current) =>
        current.scope === scope && current.panel !== undefined && current.panel !== 'details'
          ? { ...current, expanded }
          : current,
      ),
    [scope],
  );
  const closePanel = () => {
    if (panel !== undefined && panel !== 'details') returnComputerFocus.current = scope;
    setPanel(undefined);
  };
  useEffect(() => {
    const closingScope = returnComputerFocus.current;
    returnComputerFocus.current = undefined;
    if (closingScope !== scope || panel !== undefined) return;
    const main = conversation?.current;
    if (!main || main.closest('[hidden], [inert]')) return;
    // Wait for the compact drawer to release the conversation from inert.
    const toolbar = main.querySelector<HTMLElement>('.agent-toolbar');
    const controls = toolbar ? focusable(toolbar) : [];
    const opener = controls.find(
      (element) => element.getAttribute('aria-controls') === 'agent-files-panel',
    );
    const more = controls.find((element) => element.getAttribute('aria-haspopup') === 'menu');
    const target = opener ?? more ?? main;
    target.focus();
  }, [scope, panel, conversation]);
  const dismissDetails = () => {
    if (computerExpanded) setComputerExpanded(false);
    else closePanel();
  };
  return {
    panel,
    setPanel,
    setComputerOpen,
    computerExpanded,
    setComputerExpanded,
    closePanel,
    dismissDetails,
    detailsOpen: panel === 'details',
    setDetailsOpen: (open: boolean) => setPanel(open ? 'details' : undefined),
  };
}
