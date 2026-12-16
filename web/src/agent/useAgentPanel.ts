import { useCallback, useEffect, useRef, useState, type RefObject } from 'react';
import { focusable, isFocusAvailable, recoverFocus } from '../ui/plate';
import type { AgentPanel } from './AgentSidePanel';

export function normalizePanel(panel: AgentPanel, desktop: boolean): AgentPanel {
  return panel === 'browser' && !desktop ? 'files' : panel;
}

export function useAgentPanel(
  viewerId: string,
  agentId: string | undefined,
  conversation?: RefObject<HTMLElement | null>,
  desktop = false,
) {
  const scope = JSON.stringify([viewerId, agentId]);
  const [selection, setSelection] = useState<{
    scope: string;
    desktop: boolean;
    panel: AgentPanel;
    expanded?: boolean;
    computerOpener?: WeakRef<HTMLButtonElement>;
  }>({
    scope,
    desktop,
    panel: undefined,
  });
  if (selection.scope !== scope) {
    setSelection({ scope, desktop, panel: undefined });
  } else if (selection.desktop !== desktop) {
    setSelection({ ...selection, desktop, panel: normalizePanel(selection.panel, desktop) });
  }
  const panel = selection.scope === scope ? normalizePanel(selection.panel, desktop) : undefined;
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
              ...current,
              panel: normalizePanel(panel, current.desktop),
              expanded: panel !== undefined && current.expanded,
              computerOpener: panel !== undefined ? current.computerOpener : undefined,
            }
          : current,
      ),
    [scope],
  );
  const openComputerView = useCallback(
    (view: 'activity' | 'files' | 'browser', opener?: HTMLButtonElement) => {
      const computerOpener = opener ? new WeakRef(opener) : undefined;
      setSelection((current) =>
        current.scope === scope && (view !== 'browser' || current.desktop)
          ? { ...current, panel: view, computerOpener }
          : current,
      );
    },
    [scope],
  );
  const openOperations = useCallback(
    (opener?: HTMLButtonElement) => openComputerView('activity', opener),
    [openComputerView],
  );
  const openFiles = useCallback(
    (opener: HTMLButtonElement) => openComputerView('files', opener),
    [openComputerView],
  );
  const setComputerExpanded = useCallback(
    (expanded: boolean) =>
      setSelection((current) =>
        current.scope === scope && current.panel !== undefined ? { ...current, expanded } : current,
      ),
    [scope],
  );
  const closePanel = () => {
    if (panel !== undefined)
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
  const setScreenOpen = useCallback(
    (open: boolean, opener: HTMLButtonElement) =>
      open ? openComputerView('browser', opener) : setPanel(undefined, 'browser'),
    [openComputerView, setPanel],
  );
  return {
    panel,
    setPanel,
    openOperations,
    openFiles,
    setScreenOpen: desktop ? setScreenOpen : undefined,
    computerExpanded,
    setComputerExpanded,
    closePanel,
    dismissDetails,
  };
}
