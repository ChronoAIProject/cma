import { AgentV2Session } from './client';

/** A second session of the same tab, as after the page has connected to the Agent again. */
export function anotherSession(session: AgentV2Session): AgentV2Session {
  const next = new AgentV2Session(
    session['sdk'],
    session.journal,
    session.owner,
    session['options'],
    session['cancelUser'],
    session['inputUser'],
  );
  next['admissions'] = session['admissions'];
  return next;
}
