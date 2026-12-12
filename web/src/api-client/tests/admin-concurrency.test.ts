// @vitest-environment node
import { expect, it } from 'vitest';
import { settings, transport } from './resource-fixtures.js';
it('reads startup concurrency separately and preserves nullable overrides on PUT and PATCH', async () => {
  const t = transport();
  const admin = t.client.admin;
  for (const [relay, preview] of [
    [null, null],
    [1, 1],
    [4096, 8],
  ] as const) {
    const concurrency = { ordinary_relay_requests: relay, file_preview_concurrency: preview };
    const snapshot = {
      revision: 3,
      settings: { ...settings, concurrency: { ...concurrency, future_limit: 11 } },
      concurrency_defaults: { ordinary_relay_requests: 137, file_preview_concurrency: 8 },
    };
    t.answer(snapshot);
    const read = await admin.readSettings();
    expect(read.concurrency_defaults).toEqual(snapshot.concurrency_defaults);
    t.answer(snapshot);
    await admin.replaceSettings({ expected_revision: 3, settings: read.settings });
    expect(JSON.parse(String(t.calls.at(-1)!.init.body))).toEqual({
      expected_revision: 3,
      settings: snapshot.settings,
    });
    t.answer(snapshot);
    await admin.patchSettings({ expected_revision: 3, concurrency });
    expect(JSON.parse(String(t.calls.at(-1)!.init.body))).toEqual({
      expected_revision: 3,
      concurrency,
    });
  }
});

it.each([
  { ordinary_relay_requests: 5 },
  { file_preview_concurrency: null },
  { ordinary_relay_requests: 0, file_preview_concurrency: 8 },
  { ordinary_relay_requests: 5, file_preview_concurrency: 9 },
])(
  'refuses an incomplete or out-of-range concurrency replacement before HTTP: %j',
  (concurrency) => {
    const t = transport();
    const invalid = concurrency as {
      ordinary_relay_requests: number | null;
      file_preview_concurrency: number | null;
    };
    expect(() =>
      t.client.admin.patchSettings({ expected_revision: 2, concurrency: invalid }),
    ).toThrow();
    expect(() =>
      t.client.admin.replaceSettings({
        expected_revision: 2,
        settings: { ...settings, concurrency: invalid },
      }),
    ).toThrow();
    expect(t.calls).toHaveLength(0);
  },
);
