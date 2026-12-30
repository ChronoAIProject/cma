/** @vitest-environment node */
import { readFileSync } from 'node:fs';
import { expect, it } from 'vitest';
import { accessNotification, accessNotificationRows } from './externalEventMessage';
import type { ConversationMessage } from './model';

const id = `aar_${'a'.repeat(64)}`;
const services = ['sample-drive', 'sample_notes'];
const label = 'Sample Drive, Sample Notes';
const requests = new Map([[id, { afterSequence: 1, proposedServices: services, label }]]);

function notification(serviceList = services.join(', ')) {
  const server = readFileSync(
    new URL(
      '../../../api/crates/cma-core-store/src/agent_access_requests/notification_payload.rs',
      import.meta.url,
    ),
    'utf8',
  );
  const template = /format!\("([^"\n]+)", self\.id, services\)/.exec(server)?.[1];
  expect(template).toBeDefined();
  return template?.replace('{}', id).replace('{}', serviceList) ?? '';
}

function ownerMessage(sequence: number, content = notification()): ConversationMessage {
  return { id: `event:${sequence}`, sequence, role: 'user', content, status: 'complete' };
}

it('accepts the exact server notification and rejects extra text or malformed fields', () => {
  const slug = 'sample-drive';
  const message = notification();
  expect(accessNotification(message)).toEqual({ id, services: services.join(', ') });
  for (const different of [
    ` ${message}`,
    `${message}\n`,
    `${message} Extra text.`,
    message.replace(id, id.slice(0, -1)),
    message.replace(id, `aar_${'A'.repeat(64)}`),
    message.replace(slug, id),
    message.replace(slug, ` ${slug}`),
    message.replace(', ', ',  '),
  ]) {
    expect(accessNotification(different)).toBeUndefined();
  }
});

it('shows one status at the first message even when an older page arrives later', () => {
  const first = ownerMessage(2);
  const pasted = ownerMessage(8);
  expect(accessNotificationRows([pasted], requests, true).has(pasted.id)).toBe(false);
  const afterOlderPage = accessNotificationRows([pasted, first], requests, false);
  expect([...afterOlderPage]).toEqual([[first.id, { requestId: id, label }]]);
  expect(afterOlderPage.has(pasted.id)).toBe(false);
});

it.each(['sample-drive', 'sample-drive, sample-other', 'sample-drive, sample_notes-extra'])(
  'leaves the message as a bubble when its list is %s',
  (serviceList) => {
    const first = ownerMessage(2, notification(serviceList));
    const pasted = ownerMessage(8);
    expect(accessNotificationRows([first], requests, false).size).toBe(0);
    expect(accessNotificationRows([first, pasted], requests, false).size).toBe(0);
  },
);

it('matches exact proposed identifiers inside a wider delivered scope', () => {
  const receipt = ownerMessage(
    3,
    notification('required-service, sample-drive, sample_notes, prior-service'),
  );
  expect([...accessNotificationRows([receipt], requests, false)]).toEqual([
    [receipt.id, { requestId: id, label }],
  ]);
});

it('uses the first matching text after the request succeeds', () => {
  // An exact copy sent before approval can become the status, without granting access.
  const pasted = ownerMessage(2);
  const delivered = ownerMessage(4);
  expect(accessNotificationRows([pasted], undefined, false).size).toBe(0);
  expect([...accessNotificationRows([delivered, pasted], requests, false)]).toEqual([
    [pasted.id, { requestId: id, label }],
  ]);
});
