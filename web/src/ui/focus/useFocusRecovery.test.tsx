import { StrictMode, useRef, type ReactNode } from 'react';
import { act, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { Modal } from '../Modal';
import { recoveryOrder } from './recoveryPolicy';
import { useFocusRecovery } from './useFocusRecovery';

interface FixtureProps {
  readonly keys?: readonly string[];
  readonly disabled?: boolean;
  readonly unavailable?: boolean;
  readonly hideRowControl?: boolean;
  readonly hidden?: boolean;
  readonly active?: boolean;
  readonly missingFallback?: boolean;
  readonly loading?: boolean;
  readonly rootKey?: string;
  readonly autofocusKey?: string;
}

function List({
  keys = ['Alpha', 'Beta', 'Gamma'],
  disabled,
  unavailable,
  hideRowControl,
  hidden,
  active = true,
  missingFallback,
  loading,
  rootKey,
  autofocusKey,
}: FixtureProps) {
  const rootRef = useRef<HTMLDivElement>(null);
  const fallbackRef = useRef<HTMLButtonElement>(null);
  const { itemRef } = useFocusRecovery({ rootRef, keys, fallbackRef, active });
  if (loading) return <p>Loading</p>;
  return (
    <div key={rootKey} ref={rootRef} tabIndex={-1} hidden={hidden} aria-label="List">
      {keys.map((key) => (
        <div ref={itemRef(key)} key={key}>
          <button autoFocus={key === autofocusKey}>{key} name</button>
          {!hideRowControl && (
            <button disabled={disabled} aria-disabled={unavailable}>
              {key} remove
            </button>
          )}
        </div>
      ))}
      {!missingFallback && <button ref={fallbackRef}>Add</button>}
      <button>Finish</button>
    </div>
  );
}

const button = (name: string) => screen.getByRole('button', { name });

function Page({ children }: { readonly children: ReactNode }) {
  return (
    <StrictMode>
      <button>Outside</button>
      {children}
    </StrictMode>
  );
}

describe('recoveryOrder', () => {
  it('prefers the surviving row or old following rows before old preceding rows', () => {
    expect(recoveryOrder('b', ['a', 'b', 'c', 'd'], ['d', 'c', 'a'])).toEqual(['c', 'd', 'a']);
    expect(recoveryOrder('d', ['a', 'b', 'c', 'd'], ['a', 'b', 'c'])).toEqual(['c', 'b', 'a']);
    expect(recoveryOrder('c', ['a', 'b', 'c', 'd'], ['a', 'c'])).toEqual(['c']);
    expect(recoveryOrder('b', ['a', 'b'], ['new'])).toEqual([]);
    expect(recoveryOrder('missing', ['a', 'b'], ['b'])).toEqual([]);
  });
});

describe('useFocusRecovery', () => {
  it('keeps focus through replacement of a fallback and yields to a new focus owner', () => {
    function Surface({ title }: { readonly title?: string }) {
      const rootRef = useRef<HTMLDivElement>(null);
      useFocusRecovery({
        rootRef,
        keys: [],
        findFallback: () => rootRef.current?.querySelector('main') ?? undefined,
      });
      return (
        <div ref={rootRef}>
          {title && <main key={title} aria-label={title} tabIndex={-1} />}
          <button>Next</button>
        </div>
      );
    }
    const { rerender } = render(<Surface title="Loading" />);
    screen.getByRole('main', { name: 'Loading' }).focus();
    rerender(<Surface />);
    expect(document.body).toHaveFocus();
    rerender(<Surface title="Ready" />);
    expect(screen.getByRole('main', { name: 'Ready' })).toHaveFocus();
    button('Next').focus();
    rerender(<Surface title="Updated" />);
    expect(button('Next')).toHaveFocus();
  });

  it('tracks focus when an item autofocuses as it mounts', () => {
    const { rerender } = render(<List keys={[]} />);
    rerender(<List keys={['Alpha']} autofocusKey="Alpha" />);
    expect(button('Alpha name')).toHaveFocus();
    rerender(<List keys={[]} />);
    expect(button('Add')).toHaveFocus();
  });

  it('recovers first, middle, last, and only removals at their next keyboard positions', async () => {
    const keyboard = userEvent.setup();
    const { rerender } = render(
      <Page>
        <List />
      </Page>,
    );
    button('Alpha remove').focus();
    rerender(
      <Page>
        <List keys={['Beta', 'Gamma']} />
      </Page>,
    );
    expect(button('Beta name')).toHaveFocus();
    await keyboard.tab();
    expect(button('Beta remove')).toHaveFocus();

    rerender(
      <Page>
        <List keys={['Left', 'Beta', 'Gamma']} />
      </Page>,
    );
    rerender(
      <Page>
        <List keys={['Left', 'Gamma']} />
      </Page>,
    );
    expect(button('Gamma name')).toHaveFocus();
    await keyboard.tab();
    expect(button('Gamma remove')).toHaveFocus();
    rerender(
      <Page>
        <List keys={['Left']} />
      </Page>,
    );
    expect(button('Left name')).toHaveFocus();
    await keyboard.tab();
    expect(button('Left remove')).toHaveFocus();
    rerender(
      <Page>
        <List keys={[]} />
      </Page>,
    );
    expect(button('Add')).toHaveFocus();
    await keyboard.tab();
    expect(button('Finish')).toHaveFocus();
  });

  it('binds a root mounted after loading and tracks the next Tab', async () => {
    const keyboard = userEvent.setup();
    const { rerender } = render(<List loading />);
    rerender(<List />);
    button('Alpha remove').focus();
    rerender(<List keys={['Beta', 'Gamma']} />);
    expect(button('Beta name')).toHaveFocus();
    await keyboard.tab();
    expect(button('Beta remove')).toHaveFocus();
  });

  it('clears the old owner and tracks focus on a replacement root', async () => {
    const keyboard = userEvent.setup();
    const { rerender } = render(<List rootKey="first" />);
    const first = screen.getByLabelText('List');
    button('Alpha remove').focus();

    rerender(<List rootKey="replacement" keys={['Beta', 'Gamma']} />);
    expect(first).not.toBeInTheDocument();
    expect(document.body).toHaveFocus();

    button('Beta remove').focus();
    rerender(<List rootKey="replacement" keys={['Gamma']} />);
    expect(button('Gamma name')).toHaveFocus();
    await keyboard.tab();
    expect(button('Gamma remove')).toHaveFocus();
  });

  it('disconnects each observer and document listener on replacement or removal', () => {
    const observe = vi.spyOn(MutationObserver.prototype, 'observe');
    const disconnect = vi.spyOn(MutationObserver.prototype, 'disconnect');
    const add = vi.spyOn(document, 'addEventListener');
    const remove = vi.spyOn(document, 'removeEventListener');
    try {
      const { rerender, unmount } = render(<List rootKey="first" />);
      const first = screen.getByLabelText('List');
      rerender(<List rootKey="first" />);
      expect(observe.mock.calls.map(([target]) => target)).toEqual([first]);

      rerender(<List rootKey="replacement" />);
      const replacement = screen.getByLabelText('List');
      expect(observe.mock.calls.map(([target]) => target)).toEqual([first, replacement]);
      expect(disconnect.mock.contexts).toEqual([observe.mock.contexts[0]]);
      const listeners = add.mock.calls.filter(([name]) => name === 'focusin');
      expect(listeners).toHaveLength(2);
      expect(remove).toHaveBeenCalledWith('focusin', listeners[0]?.[1]);

      rerender(<List loading />);
      expect(disconnect.mock.contexts).toEqual(observe.mock.contexts);
      expect(remove).toHaveBeenCalledWith('focusin', listeners[1]?.[1]);
      rerender(<List rootKey="returned" />);
      const latest = add.mock.calls.filter(([name]) => name === 'focusin').at(-1);
      unmount();
      expect(disconnect.mock.contexts).toEqual(observe.mock.contexts);
      expect(remove).toHaveBeenCalledWith('focusin', latest?.[1]);
    } finally {
      observe.mockRestore();
      disconnect.mockRestore();
      add.mockRestore();
      remove.mockRestore();
    }
  });

  it('leaves focus on a guarded ARIA-disabled control and recovers a native-disabled control', () => {
    const { rerender } = render(<List keys={['Alpha']} />);
    button('Alpha remove').focus();
    rerender(<List keys={['Alpha']} unavailable />);
    expect(button('Alpha remove')).toHaveFocus();
    rerender(<List keys={['Alpha']} disabled />);
    expect(button('Alpha name')).toHaveFocus();

    rerender(<List keys={['Alpha']} />);
    button('Alpha remove').focus();
    rerender(<List keys={['Alpha']} hideRowControl />);
    expect(button('Alpha name')).toHaveFocus();
  });

  it('recovers changes to registered controls made outside a React commit', async () => {
    render(<List keys={['Alpha']} />);
    const remove = button('Alpha remove');
    remove.focus();
    await act(async () => remove.setAttribute('hidden', ''));
    expect(button('Alpha name')).toHaveFocus();
  });

  it('preserves deliberate outside focus, including before a delayed change', () => {
    const { rerender } = render(
      <Page>
        <List />
      </Page>,
    );
    expect(document.body).toHaveFocus();
    button('Beta remove').focus();
    button('Outside').focus();
    rerender(
      <Page>
        <List keys={['Alpha', 'Gamma']} />
      </Page>,
    );
    expect(button('Outside')).toHaveFocus();
  });

  it('does not send focus into a hidden or inactive region', () => {
    const { rerender } = render(
      <Page>
        <List />
      </Page>,
    );
    button('Beta remove').focus();
    rerender(
      <Page>
        <List keys={[]} hidden />
      </Page>,
    );
    expect(document.body).toHaveFocus();
    rerender(
      <Page>
        <List keys={['Alpha']} />
      </Page>,
    );
    button('Alpha remove').focus();
    rerender(
      <Page>
        <List keys={[]} active={false} />
      </Page>,
    );
    expect(document.body).toHaveFocus();
  });

  it('restores a removed item inside a modal and preserves its next Tab and opener', async () => {
    const keyboard = userEvent.setup();
    const view = (open: boolean, keys: readonly string[]) => (
      <>
        <button>Open</button>
        <Modal open={open} title="Picker" onClose={() => {}}>
          <List keys={keys} />
        </Modal>
      </>
    );
    const { rerender } = render(view(false, ['Beta']));
    button('Open').focus();
    rerender(view(true, ['Beta']));
    button('Beta remove').focus();
    rerender(view(true, []));
    expect(button('Add')).toHaveFocus();
    await keyboard.tab();
    expect(button('Finish')).toHaveFocus();
    rerender(view(false, []));
    expect(button('Open')).toHaveFocus();
  });

  it('preserves the foreground modal when a background row disappears', () => {
    const view = (open: boolean, keys: readonly string[]) => (
      <>
        <List keys={keys} />
        <Modal open={open} title="Foreground" onClose={() => {}}>
          <button>Foreground action</button>
        </Modal>
      </>
    );
    const { rerender } = render(view(false, ['Beta']));
    button('Beta remove').focus();
    rerender(view(true, ['Beta']));
    const foreground = button('Foreground action');
    foreground.focus();
    rerender(view(true, []));
    expect(foreground).toHaveFocus();
  });

  it('uses the in-scope root when a production fallback is unavailable', () => {
    vi.stubEnv('DEV', false);
    try {
      const { rerender } = render(<List keys={['Beta']} missingFallback />);
      button('Beta remove').focus();
      rerender(<List keys={[]} missingFallback />);
      expect(screen.getByLabelText('List')).toHaveFocus();
    } finally {
      vi.unstubAllEnvs();
    }
  });
});
