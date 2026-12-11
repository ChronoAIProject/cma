export type ReadIdentity = readonly [
  viewer: string | null,
  epoch: number,
  service: string,
  resourceKind: string,
  resourceId: string,
  operation: string,
  ...parameters: (string | number | boolean | null)[],
];

export function scheduledReadKey(identity: ReadIdentity) {
  return [identity[0], identity[1], 'scheduled-read', ...identity.slice(2)] as const;
}
