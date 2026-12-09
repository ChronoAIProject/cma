import { Suspense, useState } from 'react';
import { act, render } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeAll, expect, it, vi } from 'vitest';
import { RouteBoundary } from '../routing/RouteBoundary';
import { RouteNavigation } from '../routing/RouteNavigation';
import { routePath, type AppRoute } from '../routing/routes';
import { DocsPage } from './DocsPage';

vi.mock('../../../api/crates/cmaeg/assets/docs/public/CMAEG_Integration.md?raw', () => ({
  default: '# Integration guide\n\n## Getting started\n\nSynthetic integration guidance.',
}));
vi.mock('../../../api/crates/cmaeg/assets/docs/public/CMAEG_Architecture.md?raw', () => ({
  default: '# Architecture\n\n## Overview\n\nSynthetic architecture guidance.',
}));
vi.mock('../../../api/crates/cmaeg/assets/docs/public/CMAEG_Protocol.md?raw', () => ({
  default:
    '# Protocol reference\n\n### Flow E: Use the Agent tools\n\n```mermaid\nflowchart LR\nA --> B\n```',
}));

type DocsRoute = Extract<AppRoute, { kind: 'docs' }>;
const gateway: DocsRoute = { kind: 'docs', view: 'event_gateway_protocol' };
const flowId = 'protocol-flow-e-use-the-agent-tools';
const originalUrl = window.location.href;

beforeAll(async () => {
  await Promise.all([import('./EventGatewayDocs'), import('./TaskDocs')]);
});

afterEach(() => {
  vi.useRealTimers();
  window.history.replaceState(null, '', originalUrl);
  vi.restoreAllMocks();
});

function Documentation({
  initialRoute,
  routed = true,
  fragment = '',
}: {
  readonly initialRoute: DocsRoute;
  readonly routed?: boolean;
  readonly fragment?: string;
}) {
  const [route, setRoute] = useState(initialRoute);
  const page = (
    <DocsPage
      view={route.view}
      onNavigate={(destination) => {
        if (destination.kind !== 'docs') return;
        window.history.pushState(null, '', `${routePath(destination)}${fragment}`);
        setRoute(destination);
      }}
    />
  );
  const content = (
    <>
      <a href="#main">Skip to main content</a>
      <main id="main">
        {routed ? (
          <RouteBoundary route={route}>{page}</RouteBoundary>
        ) : (
          <Suspense fallback={null}>{page}</Suspense>
        )}
      </main>
    </>
  );
  return routed ? <RouteNavigation route={route}>{content}</RouteNavigation> : content;
}

it.each([true, false])(
  'focuses Flow E on direct fragment arrival and tabs to its diagram (#5991, routed: %s)',
  async (routed) => {
    window.history.replaceState(null, '', `/docs/event-gateway#${flowId}`);
    const user = userEvent.setup();
    await act(async () => {
      render(<Documentation initialRoute={gateway} routed={routed} />);
      await vi.dynamicImportSettled();
    });

    const heading = document.getElementById(flowId)!;
    expect(heading.tagName).toBe('H4');
    expect(heading).toHaveFocus();
    expect(heading).toHaveAttribute('tabindex', '-1');
    await user.tab();
    expect(document.activeElement).toHaveAccessibleName(
      'Open full-size Flow E: Use the Agent tools — service flow diagram',
    );
  },
);

it.each([
  { routed: true, fragment: '' },
  { routed: false, fragment: '' },
  { routed: true, fragment: `#${flowId}` },
  { routed: false, fragment: `#${flowId}` },
])(
  'focuses the destination after Enter from Docs (#5380, routed: $routed, fragment: $fragment)',
  async ({ routed, fragment }) => {
    window.history.replaceState(null, '', '/docs');
    const user = userEvent.setup();
    await act(async () => {
      render(<Documentation initialRoute={{ kind: 'docs' }} routed={routed} fragment={fragment} />);
      await vi.dynamicImportSettled();
    });

    const link = document.querySelector('a[href="/docs/event-gateway"]')!;
    for (let index = 0; index < (routed ? 6 : 5); index++) await user.tab();
    expect(link).toHaveFocus();
    await user.keyboard('{Enter}');
    await act(async () => vi.dynamicImportSettled());

    const heading = fragment ? document.getElementById(flowId)! : document.querySelector('h1')!;
    expect(heading).toHaveTextContent(
      fragment ? 'Flow E: Use the Agent tools' : 'Event Gateway Protocol',
    );
    expect(heading).toHaveFocus();
    await user.tab();
    expect(document.activeElement).toHaveAccessibleName(
      fragment
        ? 'Open full-size Flow E: Use the Agent tools — service flow diagram'
        : 'Download document',
    );
    expect(window.location.pathname).toBe('/docs/event-gateway');
    if (routed) expect(document.title).toBe('Event Gateway Protocol · CMA');
  },
);

it.each([
  { events: ['popstate'] },
  { events: ['hashchange'] },
  { events: ['popstate', 'hashchange'] },
])('restores section focus and scroll after history traversal ($events)', async ({ events }) => {
  window.history.replaceState(null, '', '/docs/event-gateway');
  const user = userEvent.setup();
  await act(async () => {
    render(<Documentation initialRoute={gateway} />);
    await vi.dynamicImportSettled();
  });
  const heading = document.getElementById(flowId)!;
  const scroll = vi.fn();
  Object.defineProperty(heading, 'scrollIntoView', { value: scroll });
  const focus = vi.spyOn(heading, 'focus');
  vi.useFakeTimers();
  window.history.replaceState(null, '', `/docs/event-gateway#${flowId}`);
  for (const event of events) window.dispatchEvent(new Event(event));
  expect(scroll).not.toHaveBeenCalled();
  act(() => vi.runAllTimers());
  vi.useRealTimers();

  expect(scroll).toHaveBeenCalledExactlyOnceWith({ block: 'start' });
  expect(focus).toHaveBeenCalledExactlyOnceWith({ preventScroll: true });
  expect(heading).toHaveFocus();
  await user.tab();
  expect(document.activeElement).toHaveAccessibleName(
    'Open full-size Flow E: Use the Agent tools — service flow diagram',
  );
});
