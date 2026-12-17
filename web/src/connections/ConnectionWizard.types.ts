import type { ConnectionClient, ConnectionReport, ConnectionTarget } from './client';

export interface WizardProps {
  readonly target: ConnectionTarget;
  readonly onReady: (report: ConnectionReport) => void;
  readonly onCancel?: () => void;
  readonly forceSubscription?: boolean;
  readonly expectedOwner?: string;
  readonly presentation?: 'inline' | 'dialog';
  readonly dialogTitle?: string;
  readonly description?: string;
  readonly repositoryRecovery?: boolean;
  readonly client?: ConnectionClient;
}
