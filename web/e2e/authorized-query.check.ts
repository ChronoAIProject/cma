import { expect, test } from '@playwright/test';

const fixture = '/e2e/authorized-query.fixture.html';
const start = Date.UTC(2030, 0, 1);

for (const duration of [5000, 120_000]) {
  test(`withdraws browser data at the earlier deadline with a ${duration} ms server lease`, async ({
    page,
  }) => {
    await page.clock.install({ time: start });
    await page.clock.pauseAt(start + 1000);
    await page.route('**/fixture-authorized-read?*', (route) =>
      route.fulfill({
        json: { value: 'Fixture A result', revalidateAt: new Date(start + 1000 + duration) },
      }),
    );
    await page.goto(fixture);
    await expect(page.getByRole('status')).toHaveText('Fixture A result');
    // Move only the wall clock to simulate a suspended tab before timers run.
    await page.clock.setSystemTime(start + 1000 + Math.min(duration, 55_000));
    await page.getByRole('button', { name: 'Render again' }).click();
    await expect(page.getByRole('status')).toHaveText('Loading');
  });
}

test('remount and identity changes withhold earlier data while the latest read is pending', async ({
  page,
}) => {
  let release = () => {};
  const pending = new Promise<void>((resolve) => {
    release = resolve;
  });
  let readsA = 0;
  await page.route('**/fixture-authorized-read?*', async (route) => {
    const user = new URL(route.request().url()).searchParams.get('user');
    if (user !== 'fixture-a' || ++readsA > 1) await pending;
    const value = user === 'fixture-a' ? 'Fixture A result' : 'Fixture B result';
    await route.fulfill({
      json: { value, revalidateAt: new Date(Date.now() + 60_000) },
    });
  });
  await page.goto(fixture);
  const status = page.getByRole('status');
  const toggle = page.getByRole('button', { name: 'Toggle resource' });
  try {
    await expect(status).toHaveText('Fixture A result');
    await toggle.click();
    await expect(status).toHaveCount(0);
    await toggle.click();
    await expect(status).toHaveText('Loading');
    await expect.poll(() => readsA).toBe(2);

    await page.getByRole('button', { name: 'Switch account' }).click();
    await expect(status).toHaveText('Loading');
    release();
    await expect(status).toHaveText('Fixture B result');
    await page.getByRole('button', { name: 'Sign out' }).click();
    await expect(status).toHaveCount(0);
  } finally {
    release();
  }
});
