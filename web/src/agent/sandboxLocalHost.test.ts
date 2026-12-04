import { expect, it } from 'vitest';
import { isSandboxLocalHost } from './sandboxLocalHost';

it.each(['::', '::1', '::ffff:192.168.1.1', 'fd00::1', 'fe80::1'])(
  'recognizes local IPv6 destination %s',
  (address) => {
    expect(isSandboxLocalHost(new URL(`http://[${address}]/`).hostname)).toBe(true);
  },
);

it.each(['2001:db8::1', '::ffff:192.0.2.1'])(
  'recognizes IPv6 destination %s outside local ranges',
  (address) => {
    expect(isSandboxLocalHost(new URL(`http://[${address}]/`).hostname)).toBe(false);
  },
);
