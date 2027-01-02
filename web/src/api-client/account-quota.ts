import type { ResolvedConfig } from './config.js';
import type { OperationOptions } from './http.js';
import { read } from './resources.js';
import {
  array,
  boolean,
  enumeration,
  integer,
  nullable,
  optional,
  object,
  positiveInteger,
  tagged,
  text,
  type Output,
} from './schema.js';

const quota = object({
  sandbox_creation_services: optional(array(text)),
  sandboxes: nullable(
    object({ limit: positiveInteger, used: integer, available: integer, observed_at: text }),
  ),
  daily_model_budget: tagged(
    {
      active: object({
        status: enumeration('active'),
        limit_units: positiveInteger,
        available_units: nullable(integer),
        reset_at: text,
      }),
      inactive: object({ status: enumeration('inactive') }),
      unavailable: object({ status: enumeration('unavailable') }),
    },
    'status',
  ),
  request_rates: object({
    default_per_minute: positiveInteger,
    create_per_minute: positiveInteger,
    input_per_minute: positiveInteger,
    response_input_tier: boolean,
  }),
});

export type AccountQuota = Output<typeof quota>;

export class AccountQuotas {
  constructor(private readonly config: ResolvedConfig) {}

  read(options: OperationOptions = {}) {
    return read(this.config, '/api/v1/account/quota', quota, { ...options, cache: 'no-store' });
  }
}
