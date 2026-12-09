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
  const computerFocus = useRef<
    | {
        scope: string;
        panel?: 'browser';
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
      computerFocus.current = { scope, computerOpener: selection.computerOpener };
    setPanel(undefined);
  };
  useEffect(() => {
    const request = computerFocus.current;
    computerFocus.current = undefined;
    if (request?.scope !== scope || request.panel !== panel) return;
    const main = conversation?.current;
    // The compact drawer owns focus while the conversation is inert.
    if (!main || main.closest('[hidden], [inert]')) return;
    let target: HTMLElement | undefined = request.computerOpener?.deref();
    if (!target || !main.contains(target) || !isFocusAvailable(target)) {
      if (panel !== undefined) return;
      const toolbar = main.querySelector<HTMLElement>('.agent-toolbar');
      const controls = toolbar ? focusable(toolbar) : [];
      const opener = controls.find(
        (element) => element.getAttribute('aria-controls') === 'agent-files-panel',
      );
      const more = controls.find((element) => element.getAttribute('aria-haspopup') === 'menu');
      target = opener ?? more ?? main;
    }
    recoverFocus(target);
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
    setScreenOpen: (open: boolean, opener: HTMLButtonElement) => {
      if (!open) return setPanel(undefined);
      if (panel === 'details') {
        computerFocus.current = { scope, panel: 'browser', computerOpener: new WeakRef(opener) };
      }
      openComputerView('browser', opener);
    },
    computerExpanded,
    setComputerExpanded,
    closePanel,
    dismissDetails,
    detailsOpen: panel === 'details',
    setDetailsOpen: (open: boolean) => setPanel(open ? 'details' : undefined),
  };
}
