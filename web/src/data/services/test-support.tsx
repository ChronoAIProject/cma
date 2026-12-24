import { notifyManager } from '@tanstack/react-query';
import type { ReactElement } from 'react';
import { afterEach } from 'vitest';
import { renderPageWithQueryClient, renderWithQueryClient } from '../../test/query';

afterEach(() => notifyManager.setScheduler((task) => setTimeout(task, 0)));

export function renderServiceWithQueryClient(
  view: ReactElement,
  renderView = renderWithQueryClient,
) {
  // Settle query observer updates inside the fixture's act(), including when
  // fake timers are used to advance the service poll independently.
  notifyManager.setScheduler(queueMicrotask);
  return renderView(view);
}

export const renderServicePageWithQueryClient = (view: ReactElement) =>
  renderServiceWithQueryClient(view, renderPageWithQueryClient);
