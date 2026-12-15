import { act, fireEvent, render, renderHook, screen } from '@testing-library/react';
import { useRef, useState } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { useAgentPanel } from './useAgentPanel';

afterEach(() => vi.restoreAllMocks());

it('normalizes an injected Standard Screen selection to Files', () => {
  const { result, rerender } = renderHook(() => useAgentPanel('owner', 'agent-one'));
  expect(result.current.setScreenOpen).toBeUndefined();
  act(() => result.current.setPanel('browser'));
  expect(result.current.panel).toBe('files');
  rerender();
  expect(result.current.panel).toBe('files');
});

it('keeps Files on a Desktop downgrade and rejects a captured Screen opener', () => {
  const { result, rerender } = renderHook(
    ({ desktop }) => useAgentPanel('owner', 'agent-one', undefined, desktop),
    { initialProps: { desktop: true } },
  );
  const openScreen = result.current.setScreenOpen;
  if (!openScreen) throw new Error('Desktop Screen opener unavailable');
  const opener = document.createElement('button');
  const select = result.current.setPanel;
  const operations = result.current.openOperations;
  act(() => openScreen(true, opener));
  expect(result.current.panel).toBe('browser');
  rerender({ desktop: false });
  expect(result.current.panel).toBe('files');
  expect(result.current.setScreenOpen).toBeUndefined();
  expect(result.current.setPanel).toBe(select);
  expect(result.current.openOperations).toBe(operations);
  act(() => select(undefined));
  act(() => openScreen(true, opener));
  act(() => select('files', 'activity'));
  expect(result.current.panel).toBeUndefined();
  rerender({ desktop: true });
  expect(result.current.panel).toBeUndefined();
});

function viewport(wide: boolean) {
  const query = new EventTarget() as MediaQueryList;
  Object.defineProperty(query, 'matches', { configurable: true, value: wide });
  vi.spyOn(window, 'matchMedia').mockReturnValue(query);
  return (next: boolean) => {
    Object.defineProperty(query, 'matches', { configurable: true, value: next });
    act(() => query.dispatchEvent(new Event('change')));
  };
}

it.each([false, true])('starts closed and never opens on resize (wide=%s)', (wide) => {
  const resize = viewport(wide);
  const { result, rerender } = renderHook(() => useAgentPanel('owner', 'agent-one'));
  expect(result.current.panel).toBeUndefined();
  resize(!wide);
  resize(wide);
  rerender();
  expect(result.current.panel).toBeUndefined();
});

it('retains explicit choices within one conversation, including closing after a tool jump', () => {
  const resize = viewport(true);
  const { result, rerender } = renderHook(() =>
    useAgentPanel('owner', 'agent-one', undefined, true),
  );
  act(() => result.current.setPanel('browser'));
  const select = result.current.setPanel;
  rerender();
  resize(false);
  expect(result.current.panel).toBe('browser');
  expect(result.current.setPanel).toBe(select);
  act(() => result.current.setPanel('files'));
  expect(result.current.panel).toBe('files');
  act(() => result.current.setPanel('activity'));
  expect(result.current.panel).toBe('activity');
  act(() => result.current.setPanel(undefined));
  resize(true);
  rerender();
  expect(result.current.panel).toBeUndefined();
});

it.each([
  { viewer: 'owner', agent: 'agent-two' },
  { viewer: 'other-owner', agent: 'agent-one' },
  { viewer: 'owner', agent: undefined },
])('closes on scope change to $viewer/$agent and ignores a previous viewer callback', (next) => {
  viewport(true);
  const initial = { viewer: 'owner', agent: 'agent-one' as string | undefined };
  const { result, rerender } = renderHook(
    ({ viewer, agent }) => useAgentPanel(viewer, agent, undefined, true),
    {
      initialProps: initial,
    },
  );
  act(() => result.current.setPanel('files'));
  const oldSelection = result.current.setPanel;
  rerender(next);
  expect(result.current.panel).toBeUndefined();
  act(() => result.current.setPanel('browser'));
  act(() => oldSelection('activity'));
  expect(result.current.panel).toBe('browser');
  rerender(initial);
  expect(result.current.panel).toBeUndefined();
});

it('selects Screen explicitly and ignores a fallback for a different tab', () => {
  const { result } = renderHook(() => useAgentPanel('owner', 'agent-one', undefined, true));
  const opener = document.createElement('button');
  const { setScreenOpen, setPanel } = result.current;
  if (!setScreenOpen) throw new Error('Desktop Screen opener unavailable');
  act(() => setScreenOpen(true, opener));
  expect(result.current.panel).toBe('browser');
  act(() => setPanel('files'));
  act(() => setPanel('browser', 'activity'));
  expect(result.current.panel).toBe('files');
  act(() => setScreenOpen(true, opener));
  expect(result.current.panel).toBe('browser');

  act(() => setPanel('activity'));
  act(() => setPanel('browser', 'activity'));
  expect(result.current.panel).toBe('browser');

  act(() => setScreenOpen(false, opener));
  expect(result.current.panel).toBeUndefined();
  act(() => setScreenOpen(true, opener));
  expect(result.current.panel).toBe('browser');
});

it('returns to the toolbar when the invoking command is removed while Operations is open', () => {
  function Conversation() {
    const main = useRef<HTMLElement>(null);
    const [showCommand, setShowCommand] = useState(true);
    const { panel, openOperations, closePanel } = useAgentPanel('owner', 'agent', main);
    return (
      <main ref={main}>
        <header className="agent-toolbar">
          <button aria-controls="agent-files-panel">Computer</button>
        </header>
        {showCommand && (
          <button onClick={(event) => openOperations(event.currentTarget)}>
            View in Operations
          </button>
        )}
        {panel === 'activity' && (
          <>
            <button onClick={() => setShowCommand(false)}>Remove command</button>
            <button onClick={closePanel}>Close computer</button>
          </>
        )}
      </main>
    );
  }
  render(<Conversation />);
  fireEvent.click(screen.getByRole('button', { name: 'View in Operations' }));
  fireEvent.click(screen.getByRole('button', { name: 'Remove command' }));
  expect(screen.queryByRole('button', { name: 'View in Operations' })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole('button', { name: 'Close computer' }));
  expect(screen.getByRole('button', { name: 'Computer' })).toHaveFocus();
});

it.each([true, false])(
  'returns focus after the Computer button disappears (toolbar menu=%s)',
  (hasMenu) => {
    function Conversation() {
      const main = useRef<HTMLElement>(null);
      const [showOpener, setShowOpener] = useState(true);
      const { panel, closePanel, setScreenOpen } = useAgentPanel('owner', 'agent', main, true);
      return (
        <>
          <main ref={main} tabIndex={-1}>
            <header className="agent-toolbar">
              <button aria-controls="agent-files-panel" hidden={panel === undefined}>
                Computer
              </button>
              {hasMenu && <button aria-haspopup="menu">More Agent actions</button>}
              {showOpener && setScreenOpen && (
                <button
                  onClick={(event) => {
                    setScreenOpen(true, event.currentTarget);
                    setShowOpener(false);
                  }}
                >
                  Open Screen
                </button>
              )}
            </header>
          </main>
          {panel && <button onClick={closePanel}>Close computer</button>}
        </>
      );
    }
    render(<Conversation />);
    fireEvent.click(screen.getByRole('button', { name: 'Open Screen' }));
    const close = screen.getByRole('button', { name: 'Close computer' });
    close.focus();
    fireEvent.click(close);
    const fallback = hasMenu
      ? screen.getByRole('button', { name: 'More Agent actions' })
      : screen.getByRole('main');
    expect(fallback).toHaveFocus();
  },
);
