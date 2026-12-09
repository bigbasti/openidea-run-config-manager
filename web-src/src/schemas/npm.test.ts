// Ports of the form tests of NpmAdapter.build/detect tests and probeNodesStreaming.test.ts (helpers).
import { describe, expect, test } from 'vitest';
import { nodeOption, npmSchema, readNodes } from './npm';

describe('npm form: fields', () => {
  test('type-specific fields include script select, package-manager select, port', () => {
    const schema = npmSchema({ scripts: ['start', 'dev'] });
    const keys = schema.typeSpecific.map(f => f.key);
    expect(keys).toEqual(expect.arrayContaining(['typeOptions.scriptName', 'typeOptions.packageManager', 'port']));
    const scriptField = schema.typeSpecific.find(f => f.key === 'typeOptions.scriptName');
    expect(scriptField?.kind).toBe('select');
    if (scriptField?.kind === 'select') {
      expect(scriptField.options.map(o => o.value)).toEqual(['start', 'dev']);
    }
  });

  test('script field renders as text input when no scripts detected', () => {
    const schema = npmSchema({ scripts: [] });
    const scriptField = schema.typeSpecific.find(f => f.key === 'typeOptions.scriptName');
    expect(scriptField?.kind).toBe('text');
    if (scriptField?.kind === 'text') {
      expect(scriptField.required).toBe(true);
      expect(scriptField.placeholder).toBe('start');
    }
  });

  test('common fields always include name and projectPath', () => {
    expect(npmSchema({ scripts: [] }).common.map(f => f.key)).toEqual(['name', 'projectPath']);
  });

  test('advanced fields: envFiles, env, programArgs, dependsOn, closeTerminalOnExit — NOT vmArgs', () => {
    expect(npmSchema({ scripts: [] }).advanced.map(f => f.key)).toEqual([
      'envFiles', 'env', 'programArgs', 'dependsOn', 'closeTerminalOnExit',
    ]);
  });

  test('out of scope: the Node field has no download action', () => {
    const node = npmSchema({}).typeSpecific.find(f => f.key === 'typeOptions.nodePath') as any;
    expect(node.action).toBeUndefined();
    expect(JSON.stringify(node.help)).not.toContain('download');
  });
});

describe('npm form: Node field', () => {
  test('second type-specific field, with options from context.nodes', () => {
    const schema = npmSchema({
      scripts: ['start', 'build'],
      nodes: [{ path: '/opt/node-20', version: '20.10.0' }, { path: '/opt/node-18' }],
    });
    const node = schema.typeSpecific.find(f => f.key === 'typeOptions.nodePath');
    expect(node!.kind).toBe('selectOrCustom');
    expect(schema.typeSpecific[0].key).toBe('typeOptions.scriptName');
    expect(schema.typeSpecific[1].key).toBe('typeOptions.nodePath');
    const opts = (node as any).options as Array<{ value: string; label: string }>;
    expect(opts.map(o => o.value)).toEqual(['/opt/node-20', '/opt/node-18']);
    expect(opts[0].label).toBe('/opt/node-20 — v20.10.0');
    expect(opts[1].label).toBe('/opt/node-18');
  });

  test('renders an empty options list when no nodes detected', () => {
    const node = npmSchema({ scripts: ['start'] }).typeSpecific.find(f => f.key === 'typeOptions.nodePath');
    expect((node as any).options).toEqual([]);
  });
});

describe('npm form: Detected framework badge', () => {
  test('badge appears when context.npmFramework.name is set', () => {
    const schema = npmSchema({
      scripts: ['dev', 'build'],
      npmFramework: { name: 'nextjs', source: 'next.config.ts', defaultScript: 'dev', defaultPort: 3000 },
    });
    const badge = schema.typeSpecific.find(f => f.key === 'npmFrameworkBadge');
    expect(badge!.kind).toBe('info');
    expect((badge as any).content.banner.text).toContain('Next.js');
    expect((badge as any).content.banner.text).toContain('next.config.ts');
  });

  test('no badge when npmFramework is null or absent', () => {
    const schema = npmSchema({
      scripts: ['build'],
      npmFramework: { name: null, source: '', defaultScript: 'build', defaultPort: null },
    });
    expect(schema.typeSpecific.find(f => f.key === 'npmFrameworkBadge')).toBeUndefined();
    expect(npmSchema({}).typeSpecific.find(f => f.key === 'npmFrameworkBadge')).toBeUndefined();
  });
});

describe('readNodes', () => {
  test('coerces string[] (legacy shape) to NodeInfo[]', () => {
    expect(readNodes(['/opt/node-20', '/opt/node-18'])).toEqual([{ path: '/opt/node-20' }, { path: '/opt/node-18' }]);
  });
  test('passes NodeInfo[] through unchanged', () => {
    const input = [{ path: '/opt/node-20', version: '20.10.0' }];
    expect(readNodes(input)).toEqual(input);
  });
  test('returns [] for non-array input', () => {
    expect(readNodes(undefined)).toEqual([]);
    expect(readNodes(null)).toEqual([]);
    expect(readNodes({})).toEqual([]);
  });
  test('drops malformed entries', () => {
    expect(readNodes([{ path: '/ok' }, { other: 'no path' }, null])).toEqual([{ path: '/ok' }]);
  });
});

describe('nodeOption', () => {
  test('shows version when present', () => {
    expect(nodeOption({ path: '/opt/node-20', version: '20.10.0' })).toEqual({ value: '/opt/node-20', label: '/opt/node-20 — v20.10.0' });
  });
  test('falls back to path when version is absent', () => {
    expect(nodeOption({ path: '/opt/node-20' })).toEqual({ value: '/opt/node-20', label: '/opt/node-20' });
  });
});
