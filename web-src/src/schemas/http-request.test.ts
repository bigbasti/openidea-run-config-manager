// Form tests of the HTTP Request type: field order, gating, and the parts left out of this port.
import { describe, expect, test } from 'vitest';
import { httpRequestSchema } from './http-request';
import { schemaFor } from './index';

const all = () => {
  const s = httpRequestSchema({});
  return [...s.common, ...s.typeSpecific, ...s.advanced];
};

describe('http-request form schema', () => {
  test('is registered for the http-request type', () => {
    expect(schemaFor('http-request', {})).toEqual(httpRequestSchema({}));
  });

  test('every field has non-empty help', () => {
    for (const f of all()) {
      expect(typeof f.help).toBe('string');
      expect(f.help!.length).toBeGreaterThan(0);
    }
  });

  test('fields in the order of the extension', () => {
    const s = httpRequestSchema({});
    expect(s.common.map(f => f.key)).toEqual(['name']);
    expect(s.typeSpecific.map(f => f.key)).toEqual([
      'typeOptions.method', 'typeOptions.url', 'typeOptions.customMethod', 'typeOptions.queryParams', 'typeOptions.headers',
      'typeOptions.authKind', 'typeOptions.authBasic.username', 'typeOptions.authBasic.password', 'typeOptions.authBearer.token',
      'typeOptions.authApiKey.name', 'typeOptions.authApiKey.value', 'typeOptions.authApiKey.location',
      'typeOptions.authOAuthClientCredentials.tokenUrl', 'typeOptions.authOAuthClientCredentials.clientId',
      'typeOptions.authOAuthClientCredentials.clientSecret', 'typeOptions.authOAuthClientCredentials.scope',
      'typeOptions.authOAuthClientCredentials.clientAuth',
      'typeOptions.bodyKind', 'typeOptions.bodyRaw', 'typeOptions.bodyForm', 'typeOptions.bodyRaw', 'typeOptions.bodyRaw',
      'typeOptions.responseSink', 'typeOptions.assertScript',
    ]);
    expect(s.advanced.map(f => f.key)).toEqual([
      'envFiles', 'typeOptions.timeoutMs', 'typeOptions.followRedirects', 'typeOptions.proxyMode', 'typeOptions.proxyUrl',
      'typeOptions.proxyBypass', 'typeOptions.verifyTls', 'dependsOn',
    ]);
    expect((all().find(f => f.key === 'typeOptions.responseSink') as any).options.map((o: any) => o.value)).toEqual(['output', 'panel']);
  });

  test('the proxy url and bypass list show for a custom proxy only', () => {
    const f = (k: string) => all().find(x => x.key === k) as any;
    expect(f('typeOptions.proxyMode').options.map((o: any) => o.value)).toEqual(['system', 'none', 'custom']);
    expect(f('typeOptions.proxyUrl').dependsOn).toEqual({ key: 'typeOptions.proxyMode', equals: 'custom' });
    expect(f('typeOptions.proxyBypass').dependsOn).toEqual({ key: 'typeOptions.proxyMode', equals: 'custom' });
  });

  test('method and url share a row; headers use the suggestion editor', () => {
    const f = (k: string) => all().find(x => x.key === k) as any;
    expect(f('typeOptions.method').inlineWith).toBe('next');
    expect(f('typeOptions.headers').kind).toBe('httpHeaders');
    expect(f('typeOptions.queryParams').kind).toBe('kvList');
    expect(f('typeOptions.url').required).toBe(true);
  });

  test('the stored assert script is a read-only notice that shows only when there is one', () => {
    const f = all().find(x => x.key === 'typeOptions.assertScript') as any;
    expect(f).toMatchObject({ kind: 'textarea', readOnly: true, hideWhenEmpty: true });
    expect(f.warning).toBe("Assert scripts aren't run in OpenIDEA yet \u2014 this request passes on any 2xx.");
  });

  test('auth and body fields are gated by their kind', () => {
    const gate = (k: string) => (all().find(x => x.key === k) as any).dependsOn;
    expect(gate('typeOptions.authBasic.password')).toEqual({ key: 'typeOptions.authKind', equals: 'basic' });
    expect(gate('typeOptions.authOAuthClientCredentials.tokenUrl')).toEqual({ key: 'typeOptions.authKind', equals: 'oauth-client-credentials' });
    expect(gate('typeOptions.customMethod')).toEqual({ key: 'typeOptions.method', equals: 'CUSTOM' });
    expect(gate('typeOptions.bodyForm')).toEqual({ key: 'typeOptions.bodyKind', equals: 'form-urlencoded' });
  });
});
