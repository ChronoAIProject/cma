export const connectionCopy = {
  required: 'NyxID Service Connection Verification',
  explanation:
    'Connect every required service before CMA assigns your sandbox. Return to this page and select Verify after connecting in NyxID.',
  connected: 'Connected',
  continueAutomatically: 'Your requested action continues automatically after verification.',
  continueOpeningSandbox:
    'CMA automatically continues opening your Sandbox once required connections are verified.',
  continueCreatingSandbox:
    'CMA automatically continues creating your Sandbox once required connections are verified.',
  retryAfterAuthorization: 'After authorizing, retry your original action.',
  verifyAll: 'Verify connections',
  title: (name: string) => `Connect ${name}`,
  connect: 'Connect',
  unknown: 'This service',
  metadataUnavailable: 'Account setup details are unavailable. Check again in a moment.',
  checklist: [
    'A NyxID window opened. Follow the steps there.',
    'Return here and select Verify after connecting.',
    'CMA will continue once every required service is verified.',
  ],
  blocked: 'Your browser blocked the NyxID window. Continue in this tab, then return here.',
  sameTab: 'Continue in NyxID',
  verify: 'Verify',
  verifying: 'Verifying',
  notConnected:
    'This account is not connected yet. Select Connect to finish in NyxID, then Verify again.',
  manual: 'Set up this account in NyxID first.',
  open: 'Open NyxID',
  expired: 'That link expired. Try again.',
  timeout:
    'We stopped checking after five minutes. Check again when you have connected the account.',
  invalidUrl: 'NyxID did not provide a secure account setup page. Try again later.',
} as const;

export function describeConnectionChoice(description: string, connectLabel: string): string {
  switch (description) {
    case connectionCopy.continueOpeningSandbox:
      return `"${connectLabel}" continues opening your Sandbox automatically.`;
    case connectionCopy.continueCreatingSandbox:
      return `"${connectLabel}" continues creating your Sandbox automatically.`;
    case connectionCopy.continueAutomatically:
      return `"${connectLabel}" continues your requested action automatically.`;
    default:
      return description;
  }
}
