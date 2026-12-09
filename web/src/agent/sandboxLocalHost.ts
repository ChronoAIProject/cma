function isLocalIpv4(first: number, second: number): boolean {
  return (
    first === 0 ||
    first === 10 ||
    first === 127 ||
    (first === 100 && second >= 64 && second <= 127) ||
    (first === 169 && second === 254) ||
    (first === 172 && second >= 16 && second <= 31) ||
    (first === 192 && second === 168)
  );
}

/** Inspect the URL parser's canonical hostname without resolving it on the owner's network. */
export function isSandboxLocalHost(hostname: string): boolean {
  const host = hostname.replace(/\.$/, '');
  if (host.startsWith('[')) {
    const address = host.slice(1, -1);
    const mapped = /^::ffff:([\da-f]+):[\da-f]+$/.exec(address);
    if (mapped) {
      const high = Number.parseInt(mapped[1]!, 16);
      return isLocalIpv4(high >> 8, high & 255);
    }
    return (
      address === '::' || address === '::1' || /^(?:f[cd][\da-f]|fe[89ab])[\da-f]:/.test(address)
    );
  }
  const ipv4 = /^(\d+)\.(\d+)\.\d+\.\d+$/.exec(host);
  if (ipv4) return isLocalIpv4(Number(ipv4[1]), Number(ipv4[2]));
  return !host.includes('.') || /\.(?:localhost|local|internal|lan|svc|home\.arpa)$/.test(host);
}
