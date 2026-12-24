import { hashKey, useQueryClient, type QueryClient, type QueryKey } from '@tanstack/react-query';
import { useContext, useMemo } from 'react';
import type { CmaWebClient } from '../../api/client';
import { useCmaClient } from '../../api/context';
import { detailReadSource } from '../../api/detailReads';
import { QueryIdentity, useQuerySession, type QueryAuthority } from '../queryIdentity';
import { resourceScopeId } from '../sourceIdentity';
import type { ReadInput } from './spec';

/** The account that reads, and the cache and API client it reads with. */
export interface ReadAccount {
  readonly cache: QueryClient;
  readonly client: CmaWebClient;
  readonly authority: QueryAuthority;
  /** The start of every key of this account. */
  readonly key: QueryKey;
}

export function useReadAccount(): ReadAccount {
  const cache = useQueryClient();
  // Pages can wrap the client. The one underneath is the same in every part of the app.
  const client = detailReadSource(useCmaClient());
  const authority = useContext(QueryIdentity);
  const { epoch } = authority;
  const { subject } = useQuerySession();
  const key = useMemo(() => ['read', subject ?? null, epoch], [subject, epoch]);
  return useMemo(() => ({ cache, client, authority, key }), [cache, client, authority, key]);
}

/** What `defineRead` and `definePages` have in common. */
export interface Named {
  readonly name: string;
}

/** Matches every input of a spec. The spec's own identity keeps two specs with one name apart. */
export function specKey(key: QueryKey, spec: Named): QueryKey {
  return [...key, spec.name, resourceScopeId(spec)];
}

/** Matches one input, whichever client read it. As a string, because `{}` would match any object. */
export function inputKey(key: QueryKey, spec: Named, input: ReadInput): QueryKey {
  return [...specKey(key, spec), hashKey([input])];
}

/** One read. A replacement client reads again, even for the same account and input. */
export function readKey({ key, client }: ReadAccount, spec: Named, input: ReadInput): QueryKey {
  return [...inputKey(key, spec, input), resourceScopeId(client)];
}
