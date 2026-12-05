import {retainFailure} from '../failure.mjs';

export function createHeldCases({config, observations, record}) {
  async function heldCases(context, exercise, repetitions = 3) {
    const previousRecorder = context.api.router.record;
    context.api.router.record = async proof => { observations.push(proof); await previousRecorder(proof); };
    try {
      for (let iteration = 1; iteration <= repetitions; iteration++) {
        let activeRow;
        await exercise({...context, recordState: async (stage, state) => activeRow.states.push({stage, state}),
          runCase: async (name, operation) => {
            const start = performance.now(), first = observations.length;
            const row = {case: name, phase: context.phase, iteration, verdict: 'RUNNING', states: []};
            activeRow = row;
            try { await operation(); row.verdict = 'PASS'; }
            catch (error) {
              row.verdict = 'FAIL';
              try { row.failures = [await retainFailure(config.matrix_output, 'primary', error,
                {case: name, phase: context.phase, iteration})]; }
              catch { row.evidence_failure = true; }
              throw error;
            } finally {
              row.owner_proofs = observations.slice(first);
              row.non_owner = row.owner_proofs.length > 0
                && row.owner_proofs.every(proof => proof.verdict === 'PASS' && proof.owner !== proof.ingress);
              row.elapsed_ms = performance.now() - start;
              await record(row);
            }
          }});
      }
    } finally { context.api.router.record = previousRecorder; }
  }

  return heldCases;
}
