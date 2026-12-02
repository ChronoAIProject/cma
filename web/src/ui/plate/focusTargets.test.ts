import { expect, it, vi } from 'vitest';
import { focusable, isFocusAvailable, nextAfterAnchor } from './focusTargets';

it('honors browser visibility when it is available', () => {
  const element = document.createElement('button');
  const visibility = vi.fn().mockReturnValue(false);
  Object.defineProperty(element, 'checkVisibility', { value: visibility });
  document.body.append(element);
  try {
    expect(isFocusAvailable(element)).toBe(false);
    expect(visibility).toHaveBeenCalledWith({ visibilityProperty: true });
    visibility.mockReturnValue(true);
    expect(isFocusAvailable(element)).toBe(true);
  } finally {
    element.remove();
  }
});

it('uses DOM position on both sides of an unavailable trigger', () => {
  const root = document.createElement('section');
  root.innerHTML =
    '<button>Before</button><span><button disabled>Trigger</button></span><button>After</button>';
  document.body.append(root);
  try {
    const [before, after] = focusable(root);
    const anchor = root.querySelector('span')!;
    const trigger = root.querySelector<HTMLButtonElement>('button:disabled');
    expect(nextAfterAnchor([before!, after!], anchor, trigger, false)).toBe(after);
    expect(nextAfterAnchor([before!, after!], anchor, null, true)).toBe(before);
  } finally {
    root.remove();
  }
});
