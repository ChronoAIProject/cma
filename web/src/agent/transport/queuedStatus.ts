export interface QueuedMessageControl {
  readonly message?: string;
  readonly notice?: string;
  readonly error?: string;
  readonly canCancel: boolean;
  readonly needsRecovery: boolean;
  readonly busy: boolean;
  readonly cancel: () => Promise<void>;
  readonly recover: () => Promise<void>;
}
