import { useEffect, useLayoutEffect, useRef, useState } from 'react';

const ELLIPSIS = '…';
const LEFT_GUTTER = 4;

/** Conservative fallback width estimate (px at 12px sans-serif) when SVG metrics are unavailable. */
export function estimateAllocationLabelWidth(text: string): number {
  let width = 0;
  for (const char of text) {
    const code = char.codePointAt(0) ?? 0;
    if (code > 0x2e7f) width += 12.5;
    else if (/[WMmw@%#]/.test(char)) width += 11.5;
    else if (/[A-HJ-LN-VX-Z]/.test(char)) width += 9;
    else if (/[ilI1.,:;!|'` ]/.test(char)) width += 4.5;
    else if (char === ELLIPSIS) width += 12;
    else width += 7.8;
  }
  return width;
}

function truncateToFit(text: string, fits: (candidate: string) => boolean): string {
  if (fits(text)) return text;
  const chars = Array.from(text);
  let low = 0;
  let high = Math.max(0, chars.length - 1);
  while (low < high) {
    const mid = Math.ceil((low + high) / 2);
    const prefix = chars.slice(0, mid).join('').trimEnd();
    const candidate = prefix ? `${prefix}${ELLIPSIS}` : ELLIPSIS;
    if (fits(candidate)) low = mid;
    else high = mid - 1;
  }
  while (low > 0) {
    const prefix = chars.slice(0, low).join('').trimEnd();
    const candidate = prefix ? `${prefix}${ELLIPSIS}` : ELLIPSIS;
    if (fits(candidate)) return candidate;
    low -= 1;
  }
  return fits(ELLIPSIS) ? ELLIPSIS : '';
}

/**
 * Fit a Sandbox label into at most two lines using `fits`, preserving a readable
 * leading prefix and at most one intentional trailing ellipsis.
 */
export function fitAllocationLabel(
  name: string,
  fits: (candidate: string) => boolean,
): readonly string[] {
  const normalized = name.trim().replace(/\s+/g, ' ');
  if (!normalized) return [''];
  if (fits(normalized)) return [normalized];

  const words = normalized.split(' ');
  // A single long token (such as a Sandbox ID) or an overflowing first word stays
  // on one line with a single trailing ellipsis so its leading prefix stays intact.
  if (words.length === 1 || !fits(words[0]!)) {
    return [truncateToFit(normalized, fits)];
  }

  let firstLine = words[0]!;
  let splitIndex = 1;
  while (splitIndex < words.length) {
    const next = `${firstLine} ${words[splitIndex]!}`;
    if (!fits(next)) break;
    firstLine = next;
    splitIndex += 1;
  }

  const remainder = words.slice(splitIndex).join(' ');
  if (!remainder) return [firstLine];
  return [firstLine, truncateToFit(remainder, fits)];
}

function sameLines(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((line, index) => line === b[index]);
}

function measureWithSvg(
  textEl: SVGTextElement,
  x: number,
  y: number,
  name: string,
): readonly string[] | null {
  const svg = textEl.ownerSVGElement;
  const parent = textEl.parentNode;
  if (!svg || !parent || typeof textEl.getBoundingClientRect !== 'function') return null;
  const svgRect = svg.getBoundingClientRect();
  if (!(svgRect.width > 0)) return null;

  const probe = document.createElementNS('http://www.w3.org/2000/svg', 'text');
  probe.setAttribute('x', String(x));
  probe.setAttribute('y', String(y));
  probe.setAttribute('text-anchor', 'end');
  probe.setAttribute('font-size', '12');
  probe.setAttribute('visibility', 'hidden');
  probe.setAttribute('aria-hidden', 'true');
  const style = getComputedStyle(textEl);
  probe.style.fontFamily = style.fontFamily;
  probe.style.fontSize = style.fontSize;
  probe.style.fontWeight = style.fontWeight;
  probe.style.fontStyle = style.fontStyle;
  probe.style.letterSpacing = style.letterSpacing;
  probe.textContent = 'W';
  parent.appendChild(probe);
  try {
    const sampleRect = probe.getBoundingClientRect();
    if (!(sampleRect.width > 0)) return null;
    const minLeft = svgRect.left + LEFT_GUTTER;
    const maxRight = svgRect.right;
    const fits = (candidate: string) => {
      if (!candidate) return true;
      probe.textContent = candidate;
      const rect = probe.getBoundingClientRect();
      return rect.left >= minLeft && rect.right <= maxRight;
    };
    return fitAllocationLabel(name, fits);
  } finally {
    probe.remove();
  }
}

/** Two readable lines sized to stay inside the chart SVG; the SVG title retains the full name. */
export function AllocationLabel({
  x,
  y,
  name,
}: {
  readonly x: number;
  readonly y: number;
  readonly name: string;
}) {
  const textRef = useRef<SVGTextElement>(null);
  const [fontEpoch, setFontEpoch] = useState(0);
  const maxWidth = Math.max(0, x - LEFT_GUTTER);
  const fallbackLines = fitAllocationLabel(
    name,
    (candidate) => estimateAllocationLabelWidth(candidate) <= maxWidth,
  );
  const layoutKey = `${name}\0${x}\0${y}\0${fontEpoch}`;
  const [measured, setMeasured] = useState<{
    readonly key: string;
    readonly lines: readonly string[];
  } | null>(null);
  const lines = measured?.key === layoutKey ? measured.lines : fallbackLines;

  useEffect(() => {
    const fonts = typeof document !== 'undefined' ? document.fonts : undefined;
    if (!fonts || fonts.status === 'loaded') return;
    let active = true;
    void fonts.ready.then(() => {
      if (active) setFontEpoch((count) => count + 1);
    });
    return () => {
      active = false;
    };
  }, []);

  useLayoutEffect(() => {
    const element = textRef.current;
    if (!element) return;
    const sync = () => {
      const fitted = measureWithSvg(element, x, y, name);
      if (!fitted) return;
      setMeasured((previous) =>
        previous?.key === layoutKey && sameLines(previous.lines, fitted)
          ? previous
          : { key: layoutKey, lines: fitted },
      );
    };
    sync();
  }, [layoutKey, name, x, y]);

  return (
    <text
      ref={textRef}
      x={x}
      y={y}
      textAnchor="end"
      fill="var(--dsw-alias-label-secondary)"
      fontSize={12}
    >
      <title>{name}</title>
      {lines.map((line, index) => (
        <tspan x={x} dy={index === 0 ? (lines.length === 1 ? 4 : -3) : 14} key={index}>
          {line}
        </tspan>
      ))}
    </text>
  );
}
