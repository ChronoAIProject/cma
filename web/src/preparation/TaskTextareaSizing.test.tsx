import { act, render, screen } from '@testing-library/react';
import { useRef } from 'react';
import { afterEach, expect, it, vi } from 'vitest';
import { TaskComposer } from '../create/TaskComposer';
import { setTextSize } from '../theme/textSize';
import { PreparationDraft } from './PreparationDraft';

function Fields({
  text,
  template = false,
}: {
  readonly text: string;
  readonly template?: boolean;
}) {
  const input = useRef<HTMLTextAreaElement>(null);
  return (
    <>
      <TaskComposer
        text={text}
        input={input}
        errorId="task-error"
        disabled={false}
        template={template}
        repositoryControls={false}
        onChange={vi.fn()}
      >
        {null}
      </TaskComposer>
      <PreparationDraft draft={{ text, change: vi.fn() }} />
    </>
  );
}

afterEach(() => {
  setTextSize('medium');
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(document, 'fonts');
});

it.each(['Your task', 'Follow-up message'])(
  'sizes the %s from controlled content and shrinks it when cleared',
  (name) => {
    const measure = vi.fn(function (this: HTMLTextAreaElement) {
      return this.style.height === '0px' ? (this.value ? 128 : 40) : 500;
    });
    vi.spyOn(HTMLTextAreaElement.prototype, 'scrollHeight', 'get').mockImplementation(measure);
    const { rerender } = render(<Fields text="Restored draft" />);
    const field = screen.getByRole<HTMLTextAreaElement>('textbox', { name });
    expect(field.style.height).toBe('128px');
    vi.spyOn(field, 'offsetHeight', 'get').mockReturnValue(84);
    vi.spyOn(field, 'clientHeight', 'get').mockReturnValue(80);
    field.focus();
    rerender(<Fields text="" />);
    expect(field.style.height).toBe('44px');
    expect(field).toHaveFocus();
    expect(field).toHaveValue('');
  },
);

it('remeasures on width, text size and font changes', () => {
  let width = 600;
  let height = 120;
  const resizeCallbacks: (() => void)[] = [];
  const fonts = new EventTarget();
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(callback: () => void) {
        resizeCallbacks.push(callback);
      }
      observe() {}
      disconnect() {}
    },
  );
  vi.spyOn(HTMLTextAreaElement.prototype, 'getBoundingClientRect').mockImplementation(
    () => new DOMRect(0, 0, width, height),
  );
  Object.defineProperty(document, 'fonts', { configurable: true, value: fonts });
  const measure = vi.spyOn(HTMLTextAreaElement.prototype, 'scrollHeight', 'get');
  measure.mockImplementation(() => height);
  render(<Fields text="A paragraph that wraps when the field gets narrow" />);
  const field = screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Your task' });
  expect(field.style.height).toBe('120px');

  height = 160;
  act(() => resizeCallbacks.forEach((resize) => resize()));
  expect(field.style.height).toBe('120px');
  width = 320;
  act(() => resizeCallbacks.forEach((resize) => resize()));
  expect(field.style.height).toBe('160px');

  height = 190;
  act(() => setTextSize('large'));
  expect(field.style.height).toBe('190px');
  height = 200;
  act(() => fonts.dispatchEvent(new Event('loadingdone')));
  expect(field.style.height).toBe('200px');
});

it('sizes the editable field when it replaces a template preview at the same value', () => {
  vi.spyOn(HTMLTextAreaElement.prototype, 'scrollHeight', 'get').mockReturnValue(132);
  const { rerender } = render(<Fields text="Existing text" template />);
  expect(screen.getByRole('region', { name: 'Task preview · read-only' })).toBeVisible();
  expect(screen.queryByRole('textbox', { name: 'Your task' })).toBeNull();
  rerender(<Fields text="Existing text" />);
  expect(screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Your task' }).style.height).toBe(
    '132px',
  );
});
