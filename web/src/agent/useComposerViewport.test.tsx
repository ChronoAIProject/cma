import { act, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { useComposerViewport } from './useComposerViewport';

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function ComposerSurface() {
  const ref = useComposerViewport();
  return (
    <section aria-label="Conversation" ref={ref}>
      <div className="agent-composer">
        <textarea aria-label="Draft" />
      </div>
    </section>
  );
}

it('constrains the focused conversation to the visible area until the keyboard closes', () => {
  const viewport = Object.assign(new EventTarget(), { height: 844, offsetTop: 0, scale: 1 });
  vi.stubGlobal('visualViewport', viewport);
  vi.spyOn(document.documentElement, 'clientHeight', 'get').mockReturnValue(844);
  const view = render(<ComposerSurface />);
  const surface = screen.getByRole('region', { name: 'Conversation' });
  vi.spyOn(surface, 'getBoundingClientRect').mockReturnValue(DOMRect.fromRect({ y: 48 }));
  const height = () => surface.style.maxBlockSize;
  const field = screen.getByRole('textbox', { name: 'Draft' });
  const resize = (nextHeight: number) => {
    viewport.height = nextHeight;
    viewport.dispatchEvent(new Event('resize'));
  };

  resize(420);
  expect(height()).toBe('');
  act(() => field.focus());
  expect(height()).toBe('372px');
  expect(surface).toHaveAttribute('data-compact-composer');
  viewport.offsetTop = 20;
  viewport.dispatchEvent(new Event('scroll'));
  expect(height()).toBe('392px');
  act(() => field.blur());
  expect(height()).toBe('392px');
  expect(surface).toHaveAttribute('data-compact-composer');
  resize(844);
  expect(height()).toBe('');
  expect(surface).not.toHaveAttribute('data-compact-composer');
  resize(420);
  expect(height()).toBe('');

  act(() => field.focus());
  viewport.scale = 2;
  resize(350);
  expect(height()).toBe('');
  viewport.scale = 1;
  resize(420);
  expect(height()).toBe('392px');
  view.unmount();
  expect(height()).toBe('');
  resize(350);
  expect(height()).toBe('');
});

it('uses the layout viewport when VisualViewport is unavailable', () => {
  vi.stubGlobal('visualViewport', undefined);
  render(<ComposerSurface />);
  act(() => screen.getByRole('textbox', { name: 'Draft' }).focus());
  expect(screen.getByRole('region', { name: 'Conversation' })).not.toHaveAttribute('style');
});
