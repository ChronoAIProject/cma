import { act, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { Menu } from './Menu';

afterEach(() => vi.unstubAllGlobals());

it('updates the measured trigger width and disconnects the observer when the menu closes', () => {
  const callbacks = new Map<Element, ResizeObserverCallback>();
  const unobserve = vi.fn();
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(private callback: ResizeObserverCallback) {}
      observe(element: Element) {
        callbacks.set(element, this.callback);
      }
      unobserve = unobserve;
      disconnect() {}
    },
  );
  const props = {
    anchor: <button>Choices</button>,
    items: [{ id: 'all', label: 'Everyone' }],
    matchAnchorWidth: true,
    onSelect: vi.fn(),
    onClose: vi.fn(),
  };
  const view = render(<Menu {...props} open />);
  const popover = screen.getByRole('menu').closest<HTMLElement>('[data-trigger="MenuTrigger"]')!;
  const anchor = screen.getByRole('button', { name: 'Choices' }).parentElement!;
  anchor.getBoundingClientRect = () => DOMRect.fromRect({ x: 200, y: 100, width: 240, height: 44 });
  expect(popover).toHaveAttribute('data-match-anchor');
  expect(popover.style.getPropertyValue('--trigger-width')).toBe('');
  const entry: ResizeObserverEntry = {
    target: anchor,
    contentRect: anchor.getBoundingClientRect(),
    borderBoxSize: [],
    contentBoxSize: [],
    devicePixelContentBoxSize: [],
  };
  act(() => callbacks.get(anchor)!([entry], {} as ResizeObserver));
  expect(popover.style.getPropertyValue('--trigger-width')).toBe('240px');
  expect(screen.getByRole('menuitem', { name: 'Everyone' })).toHaveFocus();
  view.rerender(<Menu {...props} open={false} />);
  expect(unobserve).toHaveBeenCalledWith(anchor);
  expect(popover).not.toBeInTheDocument();
  expect(screen.getByRole('button', { name: 'Choices' })).toHaveFocus();
});
