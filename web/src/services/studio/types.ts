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
}>;

export type StudioIssue = Readonly<{
  message: string;
  field?: FieldRef;
}>;
