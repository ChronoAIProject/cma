import type { ResolvedConfig } from '../config.js';
import { ProtocolError } from '../errors.js';
import type { OperationOptions } from '../http.js';
import { input, read } from '../resources.js';
import { integer, nullable, object, text, type Output } from '../schema.js';
import { u16 } from './settings.js';

const endpoint = '/api/v1/admin/settings/sandbox-quotas';
const ownerId = (value: unknown) => {
  const owner = text(value);
  if (
    !owner ||
    owner !== owner.trim() ||
    new TextEncoder().encode(owner).length > 256 ||
    /\p{Cc}/u.test(owner)
  )
    throw new ProtocolError('expected an owner');
  return owner;
};
const lookup = object({ owner_id: ownerId });
const change = object({ owner_id: ownerId, expected_revision: integer, limit: nullable(u16) });
const quota = object({
  owner_id: ownerId,
  revision: integer,
  default_limit: u16,
  override_limit: nullable(u16),
  effective_limit: u16,
});

export type OwnerSandboxQuota = Output<typeof quota>;
export type ChangeOwnerSandboxQuota = Output<typeof change>;

function forOwner(owner: string, value: unknown) {
  const result = quota(value);
  if (result.owner_id !== owner) throw new ProtocolError('quota owner did not match');
  if (result.effective_limit > (result.override_limit ?? result.default_limit))
    throw new ProtocolError('quota exceeds its configured limit');
  return result;
}

export function readOwnerSandboxQuota(
  config: ResolvedConfig,
  owner: string,
  options: OperationOptions,
) {
  return read(config, endpoint + '/lookup', (value) => forOwner(owner, value), {
    ...options,
    method: 'POST',
    cache: 'no-store',
    body: input(lookup, { owner_id: owner }),
  });
}

export function changeOwnerSandboxQuota(
  config: ResolvedConfig,
  request: ChangeOwnerSandboxQuota,
  options: OperationOptions,
) {
  const { owner_id, limit, expected_revision } = input(change, request);
  return read(
    config,
    endpoint,
    (value) => {
      const result = forOwner(owner_id, value);
      if (result.override_limit !== limit || result.revision !== expected_revision + 1)
        throw new ProtocolError('quota change was not confirmed');
      return result;
    },
    {
      ...options,
      method: 'PUT',
      cache: 'no-store',
      body: { owner_id, limit, expected_revision },
    },
  );
}
