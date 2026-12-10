import type { ResolvedConfig } from './config.js';
import type { OperationOptions } from './http.js';
import { input, query, read } from './resources.js';
import { closedObject, parseSandboxStanding, standingNumber } from './sandbox-funding.js';
import { boolean, record } from './schema.js';

const disabled = closedObject({ enabled: () => false as const });
const enabled = closedObject({ enabled: () => true as const, standing: parseSandboxStanding });

function standingResponse(value: unknown) {
  return boolean(record(value).enabled) ? enabled(value) : disabled(value);
}

export class SandboxStandings {
  constructor(private readonly config: ResolvedConfig) {}

  read(options: OperationOptions & { readonly minStandingRevision?: string } = {}) {
    const { minStandingRevision, ...request } = options;
    const path = query('/api/v1/account/sandbox-standing', {
      min_standing_revision:
        minStandingRevision === undefined ? undefined : input(standingNumber, minStandingRevision),
    });
    return read(this.config, path, standingResponse, {
      ...request,
      cache: 'no-store',
      redirect: 'error',
      requireJson: true,
      rejectDuplicateKeys: true,
    });
  }
}
