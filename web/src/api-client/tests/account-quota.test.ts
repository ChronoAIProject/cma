import { expect, it } from 'vitest';
import { ProtocolError } from '../errors.js';
import { transport } from './resource-fixtures.js';

const quota = {
  sandboxes: null,
  daily_model_budget: { status: 'inactive' },
  request_rates: {
    default_per_minute: 75,
    create_per_minute: 8,
    input_per_minute: 55,
    response_input_tier: false,
  },
};

it('reads the default Sandbox services and accepts earlier quota responses', async () => {
  const fixture = transport();
  for (const services of [undefined, [], ['a', 'b']]) {
    fixture.answer({ ...quota, sandbox_creation_services: services });
    const result = await fixture.client.accountQuotas.read();
    expect(result.sandbox_creation_services).toEqual(services);
  }
  fixture.answer({ ...quota, sandbox_creation_services: ['a', 1] });
  await expect(fixture.client.accountQuotas.read()).rejects.toBeInstanceOf(ProtocolError);
});
