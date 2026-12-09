import type { cmaeg } from '@cma/client';
import type { EditorSection, Fields } from '../channelForm/model';

export type ChannelFormValues = {
  draft: Fields;
  routing: Fields;
  credentials: Fields;
};

export type EntityKey = string & { readonly entityKey: unique symbol };
export type EntityPaths = Readonly<Record<string, EntityKey>>;
export type FieldRef = Readonly<{ entity: EntityKey; field: string }>;

export type PreparedSubmission = Readonly<{
  key: string;
  body: string;
  record: string;
  path: string;
  method: 'POST' | 'PUT';
  section: Readonly<EditorSection>;
  kind: 'channel' | 'routing';
  credentialKeys: readonly string[];
  entities: EntityPaths;
  managedAdmission: boolean;
  context?: Readonly<ReviewContext & { baselineVersion?: number }>;
}>;

export type StudioIssue = Readonly<{
  code: IssueCode;
  severity: 'error' | 'warning';
  message: string;
  field?: FieldRef;
}>;

export type IssueCode =
  | 'channel-name'
  | 'source-selection'
  | 'source-fields'
  | 'source-capability'
  | 'agent-provider'
  | 'agent-target'
  | 'agent-profile'
  | 'credentials'
  | 'grouping'
  | 'replies'
  | 'routing'
  | 'request-schema'
  | 'server-refusal';

export type SourceDraft = Readonly<{ entity: EntityKey }> &
  (
    | Readonly<{ kind: 'manual'; source: cmaeg.SourceRequest }>
    | Readonly<{
        kind: 'managed_telegram';
        connectionRef: string;
        admission?: cmaeg.AdmissionPolicy;
      }>
    | Readonly<{ kind: 'retained'; wire: Readonly<Fields> }>
  );

export type Target =
  | Readonly<{ type: 'existing_agent'; agentId: string }>
  | Readonly<{ type: 'profile'; profile: cmaeg.EventWorkerProfile }>;

export type SaveScope =
  | Readonly<{ kind: 'create' }>
  | Readonly<{ kind: 'definition' | 'routing'; selection: 'channel' | EntityKey }>;

export type ValidationScope = SaveScope | Readonly<{ kind: 'step'; step: 'connect' | 'agent' }>;

export type ReviewContext = Readonly<{
  owner: string;
  authEpoch: number;
  draftRevision: number;
  capabilityRevision: number;
}>;

export type StudioDraft = Readonly<{
  name: string;
  provider: string;
  target?: Target;
  sources: readonly SourceDraft[];
  partition: cmaeg.ChannelCreateRequest['partition'];
  reply: cmaeg.ReplyPolicy;
  routing: Fields;
  credentials: Fields;
  definitions: Fields;
}>;
