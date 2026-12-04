import { renderWithQueryClient as render } from '../../test/query';
import { afterEach, expect, it, vi } from 'vitest';
import { allocationYAxisWidth } from './AllocationChart';
import {
  AllocationLabel,
  estimateAllocationLabelWidth,
  fitAllocationLabel,
} from './AllocationLabel';

afterEach(() => {
  vi.restoreAllMocks();
});

it('keeps short Sandbox names intact on one line without an ellipsis', () => {
  const fits = (text: string) => estimateAllocationLabelWidth(text) <= 156;
  expect(fitAllocationLabel('Research Sandbox', fits)).toEqual(['Research Sandbox']);
  expect(fitAllocationLabel('  Alpha Box  ', fits)).toEqual(['Alpha Box']);
});

it('wraps multi-word names across two lines and uses at most one trailing ellipsis', () => {
  const fits = (text: string) => text.length * 8 <= 120;
  expect(fitAllocationLabel('Production Research Sandbox', fits)).toEqual([
    'Production',
    'Research Sandb…',
  ]);
  expect(fitAllocationLabel('Build Sandbox East', fits)).toEqual(['Build Sandbox', 'East']);
});

it('shortens long unspaced Sandbox IDs and wide-glyph names to fit within the pixel budget', () => {
  const maxWidth = 124;
  const fits = (text: string) => estimateAllocationLabelWidth(text) <= maxWidth;

  const longId = 'sbx_019d7e3c9f8a4b21a9e0f4c12345';
  const idLines = fitAllocationLabel(longId, fits);
  expect(idLines).toHaveLength(1);
  expect(idLines[0]!.startsWith('sbx_019d')).toBe(true);
  expect(idLines[0]!.endsWith('…')).toBe(true);
  expect(estimateAllocationLabelWidth(idLines[0]!)).toBeLessThanOrEqual(maxWidth);

  const wideName = 'WWWWWWWWWWWWWWWWWWWWWWWWWWWWWW';
  const wideLines = fitAllocationLabel(wideName, fits);
  expect(wideLines).toHaveLength(1);
  expect(wideLines[0]!.startsWith('WWWW')).toBe(true);
  expect(wideLines[0]!.endsWith('…')).toBe(true);
  expect(estimateAllocationLabelWidth(wideLines[0]!)).toBeLessThanOrEqual(maxWidth);

  // Wide glyphs must truncate to fewer characters than narrow glyphs for the same pixel width.
  const narrowName = 'iiiiiiiiiiiiiiiiiiiiiiiiiiiiii';
  const narrowLines = fitAllocationLabel(narrowName, fits);
  expect(wideLines[0]!.length).toBeLessThan(narrowLines[0]!.length);
});

it('keeps an overflowing first word on one line with a single trailing ellipsis', () => {
  const fits = (text: string) => estimateAllocationLabelWidth(text) <= 100;
  const lines = fitAllocationLabel('WWWWWWWWWWWWWWWWWWWWWWWW Staging', fits);
  expect(lines).toHaveLength(1);
  expect(lines[0]!.startsWith('WWWW')).toBe(true);
  expect(lines[0]!.endsWith('…')).toBe(true);
  expect(lines[0]!.match(/…/g)).toHaveLength(1);
  expect(estimateAllocationLabelWidth(lines[0]!)).toBeLessThanOrEqual(100);
});

it('never splits surrogate pairs when truncating Unicode names', () => {
  const name = '🚀'.repeat(20);
  const lines = fitAllocationLabel(name, (text) => Array.from(text).length * 14 <= 90);
  expect(lines).toEqual(['🚀🚀🚀🚀🚀…']);
  expect(() => encodeURIComponent(lines[0]!)).not.toThrow();
});

it('handles empty names and extreme narrow budgets cleanly', () => {
  expect(fitAllocationLabel('   ', () => true)).toEqual(['']);
  expect(fitAllocationLabel('Sandbox', () => false)).toEqual(['']);
  expect(fitAllocationLabel('Sandbox', (text) => text === '…')).toEqual(['…']);
});

it('re-measures against real SVG bounds when layout metrics are available and preserves full title', () => {
  const svgLeft = 842;
  const svgWidth = 876;
  const tickX = 160;
  const wideCharPx = 14;
  const regularCharPx = 9;
  const measureWidth = (text: string) =>
    Array.from(text).reduce(
      (total, char) => total + (char === 'W' || char === '…' ? wideCharPx : regularCharPx),
      0,
    );

  vi.spyOn(SVGElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: SVGElement,
  ) {
    if (this.tagName.toLowerCase() === 'svg') {
      return new DOMRect(svgLeft, 0, svgWidth, 300);
    }
    const text = this.textContent ?? '';
    const width = measureWidth(text);
    const anchorX = svgLeft + Number(this.getAttribute('x') ?? tickX);
    return new DOMRect(anchorX - width, 20, width, 14);
  });

  const name = 'WWWWWWWWWWWWWWWWWWWWWWWWWWWWWW';
  const { container } = render(
    <svg width={svgWidth} height={300}>
      <g>
        <AllocationLabel x={tickX} y={32} name={name} />
      </g>
    </svg>,
  );

  const svg = container.querySelector('svg')!;
  const text = container.querySelector('text')!;
  const title = container.querySelector('title')!;
  const tspans = Array.from(container.querySelectorAll('tspan'));

  expect(title).toHaveTextContent(name);
  expect(tspans).toHaveLength(1);
  expect(tspans[0]!.textContent?.startsWith('WWWW')).toBe(true);
  expect(tspans[0]!.textContent?.endsWith('…')).toBe(true);

  const renderedWidth = measureWidth(tspans[0]!.textContent ?? '');
  const renderedLeft = svgLeft + tickX - renderedWidth;
  expect(renderedLeft).toBeGreaterThanOrEqual(svg.getBoundingClientRect().left + 4);
  expect(text.getAttribute('text-anchor')).toBe('end');
  // Temporary probe element must be cleaned up immediately after measurement.
  expect(container.querySelectorAll('text')).toHaveLength(1);
});

it('sizes the y-axis label column responsively across desktop and narrow chart widths', () => {
  expect(allocationYAxisWidth(undefined)).toBe(136);
  expect(allocationYAxisWidth(876)).toBe(168);
  expect(allocationYAxisWidth(640)).toBe(168);
  expect(allocationYAxisWidth(375)).toBe(142);
  expect(allocationYAxisWidth(310)).toBe(117);
  expect(allocationYAxisWidth(240)).toBe(96);
});
