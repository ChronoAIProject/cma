import { expect, it } from 'vitest';
import { ApiError, ProtocolError } from '../../errors.js';
import { transport } from '../resource-fixtures.js';
import { context, type ContractCase, type Dispatch } from './context.js';
import { expectedProjection, problemBody } from './expectations.js';

const ownerReads: ReadonlyArray<{
  fixtureId: string;
  invoke: Dispatch;
}> = [
  { fixtureId: 'agent-list', invoke: ({ client, options }) => client.agents.list(options) },
  { fixtureId: 'agent-read', invoke: ({ client, param }) => client.agents.read(param('id')) },
  { fixtureId: 'sandbox-list', invoke: ({ client, options }) => client.sandboxes.list(options) },
  { fixtureId: 'sandbox-read', invoke: ({ client, param }) => client.sandboxes.read(param('id')) },
  {
    fixtureId: 'workspace-read',
    invoke: ({ client, param }) => client.workspaces.read(param('id')),
  },
];

export function registerOwnerReads(corpus: readonly ContractCase[]) {
  for (const { fixtureId, invoke } of ownerReads) {
    const success = corpus.find((fixture) => fixture.id === fixtureId);
    if (success === undefined) throw new Error(`Missing owner fixture ${fixtureId}`);
    const problem = corpus.find(
      (fixture) =>
        fixture.operation === success.operation &&
        fixture.response.status === 403 &&
        typeof problemBody(fixture).code === 'string',
    );
    if (problem === undefined) throw new Error(`Missing owner refusal for ${success.operation}`);

    it(`replays the owner-specific projection for ${success.operation}`, async () => {
      const test = transport();
      const call = () => invoke(context(test.client, success));
      test.answer(success.response.body);
      expect(await call()).toEqual(expectedProjection(success));
      test.answer(problem.response.body, problem.response.status);
      const error: unknown = await Promise.resolve()
        .then(call)
        .catch((cause: unknown) => cause);
      expect(error).toBeInstanceOf(ApiError);
      expect(error).toMatchObject({
        status: problem.response.status,
        code: problemBody(problem).code,
      });
      test.answer({ unrelated: true });
      await expect(Promise.resolve().then(call)).rejects.toBeInstanceOf(ProtocolError);
      expect(test.calls.map(({ url, init }) => [new URL(url).pathname, init.method])).toEqual(
        Array.from({ length: 3 }, () => [
          new URL(success.request.path, 'https://contract.example').pathname,
          success.request.method,
        ]),
      );
    });
  }
}
