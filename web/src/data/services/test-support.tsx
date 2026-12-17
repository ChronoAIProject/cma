import { notifyManager } from '@tanstack/react-query';
import type { ReactElement } from 'react';
import { afterEach } from 'vitest';
import { renderWithQueryClient } from '../../test/query';

afterEach(() => notifyManager.setScheduler((task) => setTimeout(task, 0)));

export function renderServiceWithQueryClient(view: ReactElement) {
  // Settle query observer updates inside the fixture's act(), including when
  // fake timers are used to advance the service poll independently.
  notifyManager.setScheduler(queueMicrotask);
  return renderWithQueryClient(view);
}
