import { type ReactNode } from 'react';
import { SelectedResourceScope } from '../../data/usage/selectedLabel';

export function SelectedResourceLabels({
  scope,
  children,
}: {
  readonly scope: object;
  readonly children: ReactNode;
}) {
  return <SelectedResourceScope value={scope}>{children}</SelectedResourceScope>;
}

export function resourceLabelKey(kind: 'sandbox' | 'agent', id: string, sandbox = '') {
  return JSON.stringify([kind, sandbox, id]);
}

export { useSelectedResourceLabel } from '../../data/usage/selectedLabel';
