import { useCallback, useEffect, useRef, useState, type RefObject } from 'react';
import { focusable, isFocusAvailable, recoverFocus } from '../ui/plate';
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
    computerOpener?: WeakRef<HTMLButtonElement>;
  }>({
    scope,
    panel: undefined,
  });
  if (selection.scope !== scope) setSelection({ scope, panel: undefined });
  const panel = selection.scope === scope ? selection.panel : undefined;
  const returnComputerFocus = useRef<
    | {
        scope: string;
        computerOpener?: WeakRef<HTMLButtonElement>;
      }
    | undefined
  >(undefined);
  const computerExpanded = selection.scope === scope && selection.expanded === true;
  const setPanel = useCallback(
    (panel: AgentPanel, expected?: AgentPanel) =>
      setSelection((current) =>
        current.scope === scope && (expected === undefined || current.panel === expected)
          ? {
              scope,
              panel,
              expanded: panel !== undefined && panel !== 'details' && current.expanded,
              computerOpener:
                panel !== undefined && panel !== 'details' ? current.computerOpener : undefined,
            }
          : current,
      ),
    [scope],
  );
  const openComputerView = useCallback(
    (view: 'activity' | 'files' | 'browser', opener?: HTMLButtonElement) => {
      const computerOpener = opener ? new WeakRef(opener) : undefined;
      setSelection((current) =>
        current.scope === scope ? { ...current, panel: view, computerOpener } : current,
      );
    },
    [scope],
  );
  const openOperations = useCallback(
    (opener?: HTMLButtonElement) => openComputerView('activity', opener),
    [openComputerView],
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
    if (panel !== undefined && panel !== 'details')
      returnComputerFocus.current = { scope, computerOpener: selection.computerOpener };
    setPanel(undefined);
  };
  useEffect(() => {
    const closing = returnComputerFocus.current;
    returnComputerFocus.current = undefined;
    if (closing?.scope !== scope || panel !== undefined) return;
    const main = conversation?.current;
    if (!main || main.closest('[hidden], [inert]')) return;
    // Wait for the compact drawer to release the conversation from inert.
    const toolbar = main.querySelector<HTMLElement>('.agent-toolbar');
    const controls = toolbar ? focusable(toolbar) : [];
    const opener = controls.find(
      (element) => element.getAttribute('aria-controls') === 'agent-files-panel',
    );
    const more = controls.find((element) => element.getAttribute('aria-haspopup') === 'menu');
    const command = closing.computerOpener?.deref();
    const returnTarget =
      command && main.contains(command) && isFocusAvailable(command)
        ? command
        : (opener ?? more ?? main);
    recoverFocus(returnTarget);
  }, [scope, panel, conversation]);
  const dismissDetails = () => {
    if (computerExpanded) setComputerExpanded(false);
    else closePanel();
  };
  return {
    panel,
    setPanel,
    openOperations,
    openFiles: (opener: HTMLButtonElement) => openComputerView('files', opener),
    setScreenOpen: (open: boolean, opener: HTMLButtonElement) =>
      open ? openComputerView('browser', opener) : setPanel(undefined),
    setComputerOpen,
    computerExpanded,
    setComputerExpanded,
    closePanel,
    dismissDetails,
    detailsOpen: panel === 'details',
    setDetailsOpen: (open: boolean) => setPanel(open ? 'details' : undefined),
  };
}
