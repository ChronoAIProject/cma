import { render, screen, within } from '@testing-library/react';
import { describe, expect, it } from 'vitest';
import { Alert } from './Alert';
import { Badge, StatusBadge } from './Badge';
import { ShellLoading, Skeleton, SkeletonRows } from './Skeleton';
import { statusLabel, statusTone } from '../vocabulary/status';
import { sandboxTone } from '../sandbox/lifecycle';
import { sandboxFixture } from '../test/hierarchy';

const STATUSES = [
  'provisioning',

  'active',
  'pausing',
  'paused',
  'reviving',

  'rotating',
  'failed',
  'retiring',
  'retired',
  'preparing',
  'ready',
  'removing',
  'removed',
  'creating',
  'starting',
  'working',
  'waiting_approval',
  'stopping',
  'stopped',
  'restarting',
  'deleting',
  'deleted',
] as const;

describe('statusTone', () => {
  it.each([
    ['working', 'active'],
    ['starting', 'active'],
    ['pausing', 'active'],
    ['reviving', 'active'],
    ['rotating', 'active'],

    ['active', 'neutral'],
    ['ready', 'neutral'],
    ['waiting_approval', 'warning'],
    ['failed', 'error'],
    ['paused', 'muted'],
    ['stopped', 'muted'],
    ['deleted', 'muted'],
  ] as const)('draws %s as %s', (status, tone) => {
    expect(statusTone(status)).toBe(tone);
  });

  it('gives the same word the same tone wherever it comes from', () => {
    const toneByWord = new Map<string, string>();
    for (const status of STATUSES) {
      const word = statusLabel(status);
      const tone = statusTone(status);
      expect(toneByWord.get(word) ?? tone, word).toBe(tone);
      toneByWord.set(word, tone);
    }
  });
});

describe('sandboxTone', () => {
  it('is active while a lifecycle operation is in flight', () => {
    const sandbox = sandboxFixture();
    expect(sandboxTone(sandbox)).toBe('neutral');
    expect(
      sandboxTone({
        ...sandbox,
        lifecycle: {
          ...sandbox.lifecycle!,
          operation: { opId: 'op', opKind: 'pause_sandbox', phase: 'executing' },
        },
      }),
    ).toBe('active');
    expect(sandboxTone(sandboxFixture('paused'))).toBe('muted');
    expect(sandboxTone(sandboxFixture('failed'))).toBe('error');
    expect(sandboxTone(sandboxFixture('retiring'))).toBe('active');
  });
});

describe('Badge', () => {
  it.each(STATUSES)('pairs the %s word with the dot its tone draws', (status) => {
    render(<StatusBadge status={status} />);
    const badge = screen.getByText(statusLabel(status)).closest('[data-tone]');
    expect(badge).toHaveAttribute('data-tone', statusTone(status));
    const dot = badge?.querySelector('[data-state]');
    if (statusTone(status) === 'muted') expect(dot).toBeNull();
    else expect(dot).toHaveAttribute('aria-hidden', 'true');
  });

  it('maps tones to dots: active pings, neutral is quiet, warning and error colour', () => {
    const { container } = render(
      <>
        <Badge tone="active">a</Badge>
        <Badge tone="neutral">b</Badge>
        <Badge tone="warning">c</Badge>
        <Badge tone="error">d</Badge>
      </>,
    );
    expect(
      [...container.querySelectorAll('[data-tone]')].map((badge) => [
        badge.textContent,
        badge.querySelector('[data-state]')?.getAttribute('data-state'),
      ]),
    ).toEqual([
      ['a', 'ongoing'],
      ['b', 'neutral'],
      ['c', 'warning'],
      ['d', 'error'],
    ]);
  });

  it('announces politely only when asked to', () => {
    const { rerender } = render(<StatusBadge status="working" />);
    expect(screen.queryByRole('status')).toBeNull();
    rerender(<StatusBadge status="working" live />);
    expect(screen.getByRole('status')).toHaveTextContent('Working');
  });
});

describe('Alert', () => {
  it.each([
    ['info', 'status'],
    ['success', 'status'],
    ['warning', 'alert'],
    ['error', 'alert'],
  ] as const)('gives %s the %s role', (tone, role) => {
    render(<Alert tone={tone}>Something happened.</Alert>);
    expect(screen.getByRole(role)).toHaveAttribute('data-tone', tone);
    expect(screen.getByRole(role)).toHaveTextContent('Something happened.');
  });

  it('draws a title, the words and actions, and forwards attributes a parent adds', () => {
    render(
      <Alert tone="warning" title="Pausing" actions={<button type="button">Retry</button>} inert>
        Messages cannot be sent while the Sandbox is changing state.
      </Alert>,
    );
    const alert = screen.getByRole('alert');
    expect(alert).toHaveAttribute('inert');
    const message = 'Messages cannot be sent while the Sandbox is changing state.';
    expect(within(alert).getByText('Pausing')).toBeInTheDocument();
    expect(within(alert).getByText(message)).toBeInTheDocument();
    expect(within(alert).getByRole('button', { name: 'Retry' })).toBeInTheDocument();
    expect(alert.textContent).toBe(`Pausing${message}Retry`);
  });

  it('draws no empty body or action row', () => {
    render(<Alert tone="info" title="Only a title" />);
    const alert = screen.getByRole('status');
    expect(alert).toHaveTextContent(/^Only a title$/);
    expect(alert.querySelectorAll('div:empty, p:empty, span:empty')).toHaveLength(0);
  });
});

describe('Skeleton', () => {
  it('is decorative and reserves the size it is given', () => {
    const { container } = render(<Skeleton width={120} height={20} radius={8} />);
    const block = container.firstElementChild;
    expect(block).toHaveAttribute('aria-hidden', 'true');
    expect(block).toHaveStyle({ width: '120px', height: '20px', borderRadius: '8px' });
  });

  it('gives a loading list one polite status named for what is loading', () => {
    render(<SkeletonRows rows={3} label="Loading Agents" />);
    const rows = [...screen.getByRole('status', { name: 'Loading Agents' }).children];
    // A short line over a shorter one, three times.
    expect(rows.map((row) => row.childElementCount)).toEqual([2, 2, 2]);
  });

  it('outlines the console while identity is checked', () => {
    render(<ShellLoading label="Signing you in" />);
    const status = screen.getByRole('status', { name: 'Signing you in' });
    // The sidebar and the page, both decorative, and no picture in either.
    const outline = [...status.children];
    expect(outline).toHaveLength(2);
    for (const part of outline) {
      expect(part).toHaveAttribute('aria-hidden', 'true');
      expect(part).not.toBeEmptyDOMElement();
    }
    expect(status.querySelector('img, svg, canvas')).toBeNull();
  });
});
