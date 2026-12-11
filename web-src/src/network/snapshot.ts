// `src/shared/networkSnapshot.ts` of the VS Code extension: the list snapshot strips body text.
// (The plugin does the same before posting; kept for the copied tests of `exchangeFetch`.)
import type { ExchangeBody, NetworkExchange, NetworkMonitorSnapshot } from './types';

function stripBody(body: ExchangeBody | null): ExchangeBody | null {
  if (body?.text == null) return body;
  return { ...body, text: null, textOmitted: true };
}

function stripExchange(ex: NetworkExchange): NetworkExchange {
  if (ex.requestBody?.text == null && ex.responseBody?.text == null) return ex;
  return { ...ex, requestBody: stripBody(ex.requestBody), responseBody: stripBody(ex.responseBody) };
}

export function toListSnapshot(snapshot: NetworkMonitorSnapshot): NetworkMonitorSnapshot {
  return { ...snapshot, exchanges: snapshot.exchanges.map(stripExchange) };
}
