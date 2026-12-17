import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { testBudget } from '../test/spendTestFixtures';
import { validateSpendBudget } from './spendValidation';

describe('owner day-boundary timezones', () => {
  it('uses the advertised catalogue exclusively for default and override validation', () => {
    const policy = { ...testBudget.default_policy!, day_timezone: 'sYsTeMaLiAs' };
    const budget = {
      ...testBudget,
      default_policy: policy,
      owners: [{ owner: 'fixture', policy }],
    };
    expect(validateSpendBudget(budget, ['UTC', 'Etc/Unknown', 'SystemAlias'])).toEqual({});
    expect(validateSpendBudget(budget)).toHaveProperty('default_policy.day_timezone');

    policy.day_timezone = 'Asia/Singapore';
    const unavailable = validateSpendBudget(budget, ['UTC', 'Etc/Unknown', 'SystemAlias']);
    expect(Object.keys(unavailable)).toEqual([
      'default_policy.day_timezone',
      'owners.0.policy.day_timezone',
    ]);
    expect(validateSpendBudget(budget)).toEqual({});
  });

  it('pins the catalog to the backend timezone dependency versions', () => {
    const packages = readFileSync('../api/Cargo.lock', 'utf8').split('[[package]]');
    for (const [name, version] of [
      ['jiff', '0.2.38'],
      ['jiff-tzdb', '0.1.9'],
    ]) {
      expect(
        packages.find((entry) => entry.includes(`\nname = "${name}"\n`)),
        'Refresh the owner timezone catalog when the backend timezone dependencies change.',
      ).toContain(`\nversion = "${version}"\n`);
    }
  });

  it.each([
    'Etc/Unknown',
    'eTc/UnKnOwN',
    'Factory',
    'Asia/Singapore',
    'asia/SINGAPORE',
    'America/Los_Angeles',
    'America/Coyhaique',
    'America/Argentina/Buenos_Aires',
    'Europe/Kyiv',
    'UTC',
    'utc',
    'GMT',
    'Etc/UTC',
    'Etc/GMT+12',
    'Etc/GMT-14',
    'US/Pacific',
    'Asia/Calcutta',
    'CET',
    'EST5EDT',
    'PST8PDT',
  ])('accepts the backend timezone %j for defaults and overrides', (day_timezone) => {
    const policy = { ...testBudget.default_policy!, day_timezone, turn_limit: 80 };
    expect(
      validateSpendBudget({
        ...testBudget,
        default_policy: policy,
        owners: [{ owner: 'fixture-owner', policy }],
      }),
    ).toEqual({});
    expect(policy.day_timezone).toBe(day_timezone);
  });

  it.each([
    'US/Pacific-New',
    'us/pacific-new',
    '',
    'Invalid/Zone',
    '+01:00',
    '-08:00',
    'Z',
    'GMT+01:00',
    'EST5EDT,M3.2.0,M11.1.0',
    'Etc/GMT+13',
    'Etc/GMT-15',
    ' UTC',
    'UTC ',
    'UTC\n',
    'Asia//Singapore',
    '/Asia/Singapore',
    'Asia/Singapore/',
    ':Asia/Singapore',
    'Asia/../Asia/Singapore',
    'Asia/Singapore\0',
    'Asia/Kolkata',
    'A'.repeat(128),
    'A'.repeat(129),
    '界'.repeat(43),
  ])('rejects the backend-invalid timezone %j for defaults and overrides', (day_timezone) => {
    const policy = { ...testBudget.default_policy!, day_timezone };
    expect(
      validateSpendBudget({
        ...testBudget,
        default_policy: policy,
        owners: [{ owner: 'fixture-owner', policy }],
      }),
    ).toEqual({
      'default_policy.day_timezone': 'Enter a valid IANA timezone name.',
      'owners.0.policy.day_timezone': 'Enter a valid IANA timezone name.',
    });
  });
});
