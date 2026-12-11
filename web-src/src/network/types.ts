// Wire types of the network agent and the panel's snapshot (the zod schemas of the VS Code
// extension's `src/services/networkMonitoring/NetworkAgentMessage.ts` and `src/shared/networkTypes.ts`,
// as plain types: the plugin parses the agent's lines, the page only gets the result).

export type ClientKind =
  | 'servlet' | 'webflux' | 'spring-http-client' | 'webclient' | 'apache-hc4'
  | 'apache-hc5' | 'okhttp' | 'jdk-httpclient' | 'url-connection';

export interface NetTimeouts {
  connectMs: number | null;
  readMs: number | null;
  writeMs: number | null;
  callMs: number | null;
  connectionRequestMs: number | null;
}

export interface NetBody {
  contentType: string | null;
  size: number;
  captured: number;
  truncated: boolean;
  encoding: 'utf8' | 'none';
  text: string | null;
  skipped: 'binary' | 'compressed-truncated' | 'unsupported' | null;
  evicted?: boolean;
}

export interface NetHello {
  type: 'hello';
  id: string;
  pid: number;
  javaVersion: string;
  springBootVersion: string | null;
  agentVersion: string;
}

export interface NetConfig {
  type: 'config';
  springBootVersion: string | null;
  serverPort: string | null;
  contextPath: string | null;
  properties: { key: string; value: string; source: string }[];
  system: { key: string; value: string }[];
}

/**
 * `textOmitted` is set only on list snapshots posted to the page: `text` was stripped to keep the
 * per-change post small and the full body must be fetched on demand.
 */
export type ExchangeBody = NetBody & { textOmitted?: true };

export interface NetworkExchange {
  id: string;
  parentId: string | null;
  direction: 'inbound' | 'outbound';
  client: ClientKind;
  method: string;
  url: string;
  startTime: number;
  thread: string;
  requestHeaders: [string, string][];
  responseHeaders: [string, string][];
  status: number | null;
  error: string | null;
  durationMs: number | null;
  ttfbMs: number | null;
  requestBody: ExchangeBody | null;
  responseBody: ExchangeBody | null;
  remoteAddress: string | null;
  timeouts: NetTimeouts | null;
  state: 'pending' | 'complete' | 'error';
}

export type NetworkConfigSnapshot = NetConfig;

export interface NetworkMonitorSnapshot {
  configId: string;
  status: 'connecting' | 'live' | 'lost' | 'stopped';
  hello: NetHello | null;
  config: NetworkConfigSnapshot | null;
  exchanges: NetworkExchange[];
  dropped: number;
  totalSeen: number;
}
