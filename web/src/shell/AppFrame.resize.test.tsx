import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { render, screen } from '@testing-library/react';
import { act } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { AppFrame } from './AppFrame';
import { SIDEBAR_COLLAPSED, SIDEBAR_DEFAULT } from './columns';

let observed: (() => void) | undefined;

class FakeResizeObserver {
  constructor(callback: () => void) {
    observed = callback;
  }
  observe() {
    /* driven by the test */
  }
  disconnect() {
    observed = undefined;
  }
}

function tracks(): string {
  return (document.querySelector('.frame') as HTMLElement).style.gridTemplateColumns;
}

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal('ResizeObserver', FakeResizeObserver);
  vi.stubGlobal('requestAnimationFrame', (callback: FrameRequestCallback) =>
    setTimeout(() => {
      callback(0);
    }, 0),
  );
  vi.stubGlobal('cancelAnimationFrame', (handle: number) => {
    clearTimeout(handle);
  });
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  observed = undefined;
});

function renderTaskFrame() {
  return render(
    <AppFrame
      taskLayout
      detailsOpen={false}
      sidebar={({ collapsed, onToggle }) => (
        <button type="button" onClick={onToggle}>
          {collapsed ? 'Show navigation' : 'Hide navigation'}
        </button>
      )}
      center={<p>Access</p>}
    />,
  );
}

describe('AppFrame live viewport resize transitions', () => {
  it('resolves desktop-to-mobile resize cycles without easing fixed tracks across the viewport', () => {
    const resolved: { tracks: string; measuring: boolean }[] = [];
    let width = 1280;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this.classList.contains('frame'))
        resolved.push({
          tracks: this.style.gridTemplateColumns,
          measuring: this.hasAttribute('data-measuring'),
        });
      return { width, height: 812 } as DOMRect;
    });

    renderTaskFrame();
    const frame = document.querySelector('.frame');
    const desktopTracks = `${SIDEBAR_DEFAULT}px ${1280 - SIDEBAR_DEFAULT}px 0px`;
    expect(tracks()).toBe(desktopTracks);
    expect(frame).not.toHaveAttribute('data-measuring');

    for (let cycle = 0; cycle < 2; cycle += 1) {
      resolved.length = 0;
      width = 375;
      act(() => {
        window.dispatchEvent(new Event('resize'));
      });
      expect(tracks()).toBe('0px 375px 0px');
      expect(resolved).toContainEqual({ tracks: '0px 375px 0px', measuring: true });
      expect(frame).not.toHaveAttribute('data-measuring');

      resolved.length = 0;
      width = 1280;
      act(() => {
        window.dispatchEvent(new Event('resize'));
      });
      expect(tracks()).toBe(desktopTracks);
      expect(resolved).toContainEqual({ tracks: desktopTracks, measuring: true });
      expect(frame).not.toHaveAttribute('data-measuring');
    }

    const css = readFileSync(resolve(process.cwd(), 'src/shell/AppFrame.css'), 'utf8');
    expect(css).toMatch(/\.frame\[data-measuring\]\s*\{[^}]*transition: none/);
    expect(css).toMatch(/\.frame\[data-measuring\] \.frame__handle\s*\{[^}]*transition: none/);
  });

  it('resolves ResizeObserver width changes without easing', () => {
    const resolved: { tracks: string; measuring: boolean }[] = [];
    let width = 1280;
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this.classList.contains('frame'))
        resolved.push({
          tracks: this.style.gridTemplateColumns,
          measuring: this.hasAttribute('data-measuring'),
        });
      return { width, height: 812 } as DOMRect;
    });

    renderTaskFrame();
    resolved.length = 0;
    width = 375;
    act(() => {
      observed?.();
      vi.advanceTimersByTime(20);
    });
    expect(tracks()).toBe('0px 375px 0px');
    expect(resolved).toContainEqual({ tracks: '0px 375px 0px', measuring: true });
    expect(document.querySelector('.frame')).not.toHaveAttribute('data-measuring');
  });

  it('keeps column transitions enabled when toggling the sidebar at a steady desktop width', () => {
    const resolved: { tracks: string; measuring: boolean }[] = [];
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this.classList.contains('frame'))
        resolved.push({
          tracks: this.style.gridTemplateColumns,
          measuring: this.hasAttribute('data-measuring'),
        });
      return { width: 1280, height: 812 } as DOMRect;
    });

    renderTaskFrame();
    resolved.length = 0;

    act(() => {
      screen.getByRole('button', { name: 'Hide navigation' }).click();
    });
    expect(tracks()).toBe(`${SIDEBAR_COLLAPSED}px ${1280 - SIDEBAR_COLLAPSED}px 0px`);
    expect(resolved).toEqual([]);
    expect(document.querySelector('.frame')).not.toHaveAttribute('data-measuring');
  });
});
