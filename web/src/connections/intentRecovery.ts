import {
  decodeConnectionIntent,
  openConnectionIntentStore,
  type ConnectionIntentRecord,
} from '../state/connections';
import type { ActiveConnection, ConnectionReport, StartedConnection } from './client';

export class ConnectionIntentRecovery {
  private store: ReturnType<typeof openConnectionIntentStore> | undefined;
  private running = false;

  constructor(
    private readonly scope: string,
    private readonly enabled: boolean,
  ) {}

  private get record() {
    return this.store?.getState().record;
  }

  get pending() {
    return this.record?.pending;
  }

  get needsResume() {
    return !this.running && this.record?.needsResume === true;
  }

  bind(report: ConnectionReport, legacy?: StartedConnection) {
    if (!this.enabled || this.store !== undefined) return;
    this.store = openConnectionIntentStore(report.owner, this.scope, legacy);
    const record = this.record;
    if (
      !record ||
      (record.pending && !report.services.some((row) => row.service === record.pending?.service_id))
    ) {
      this.save({ owner: report.owner, needsResume: true });
    }
  }

  prepare(service: string, force: boolean): ActiveConnection & { readonly force: boolean } {
    const pending = this.pending ?? { service_id: service, intent_id: crypto.randomUUID(), force };
    if (this.record) {
      // A reload before acknowledgement must require another explicit action.
      this.save({ ...this.record, needsResume: true, pending });
      this.running = true;
    }
    return { service_id: pending.service_id, intent_id: pending.intent_id, force: pending.force };
  }

  acknowledge(started: StartedConnection) {
    if (!this.record || !this.pending) return;
    const record = decodeConnectionIntent(
      { ...this.record, needsResume: this.needsResume, pending: { ...this.pending, started } },
      this.record.owner,
    );
    if (!record) throw new Error('The sign-in link is unavailable. Please try again.');
    this.save(record);
  }

  interrupt(clearPending: boolean, needsResume = true) {
    this.running = false;
    if (this.record) {
      this.save({
        ...this.record,
        needsResume,
        pending: clearPending ? undefined : this.pending,
      });
    }
  }

  settle() {
    if (this.record) this.save({ ...this.record, pending: undefined });
  }

  confirm() {
    if (this.record) this.save({ ...this.record, needsResume: false });
  }

  close() {
    this.running = false;
    this.store?.close();
    this.store = undefined;
  }

  private save(record: ConnectionIntentRecord) {
    const store = this.store;
    if (!store) return;
    store.getState().save(record);
    if (!store.isDurable())
      throw new Error(
        'The sign-in could not be saved for recovery. Keep this tab open and try again.',
      );
  }
}
