import {
  array,
  boolean,
  dictionary,
  enumeration,
  integer,
  nullable,
  object,
  text,
} from '../schema.js';

export const runtimeSwitches = object({
  source: enumeration('environment', 'platform'),
  freshness: enumeration('environment', 'fresh', 'stale', 'cold_fallback'),
  source_age_ms: nullable(integer),
  values: dictionary(boolean),
  overrides: nullable(dictionary(boolean)),
  editable: boolean,
  version: nullable(
    object({
      epoch: text,
      revision: text,
      document_schema_version: integer,
      registry_version: integer,
      defaults_hash: text,
    }),
  ),
  registry: array(
    object({
      key: text,
      service: text,
      default: boolean,
      description: text,
      failure_policy: text,
    }),
  ),
});
