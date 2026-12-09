// Form tests of the Go type: field order, the context-driven options, the out-of-scope removal of
// the debug banner and the helpers of probeGosStreaming.ts.
import { describe, expect, test } from 'vitest';
import { goOption, goSchema, readGos } from './go';
import { schemaFor } from './index';

const all = (ctx: Record<string, unknown>) => {
  const s = goSchema(ctx);
  return [...s.common, ...s.typeSpecific, ...s.advanced];
};

describe('go form schema', () => {
  test('is registered for the go type', () => {
    expect(schemaFor('go', {})).toEqual(goSchema({}));
  });

  test('every field has non-empty help', () => {
    for (const f of all({})) {
      expect(typeof f.help).toBe('string');
      expect(f.help!.length).toBeGreaterThan(0);
    }
  });

  test('fields in the order of the extension', () => {
    const s = goSchema({});
    expect(s.common.map(f => f.key)).toEqual(['name', 'projectPath', 'typeOptions.launchMode']);
    expect(s.typeSpecific.map(f => f.key)).toEqual([
      'typeOptions.goPath', 'typeOptions.packagePath', 'typeOptions.testArgs', 'typeOptions.outputPath',
      'typeOptions.customArgs', 'typeOptions.race', 'typeOptions.colorOutput', 'port',
    ]);
    expect(s.advanced.map(f => f.key)).toEqual([
      'envFiles', 'env', 'programArgs', 'vmArgs', 'typeOptions.buildRoot', 'dependsOn', 'closeTerminalOnExit',
    ]);
  });

  test('launch modes', () => {
    const f = goSchema({}).common.find(x => x.key === 'typeOptions.launchMode') as any;
    expect(f.options.map((o: { value: string }) => o.value)).toEqual(['run', 'test', 'build', 'install', 'custom']);
  });

  test('the Go runtime options come from the detected installations', () => {
    const f = goSchema({ gos: [{ path: '/usr/local/go', version: '1.22.3' }, { path: '/opt/go' }] })
      .typeSpecific.find(x => x.key === 'typeOptions.goPath') as any;
    expect(f.options).toEqual([
      { value: '/usr/local/go', label: '/usr/local/go — Go 1.22.3' },
      { value: '/opt/go', label: '/opt/go' },
    ]);
  });

  test('the package options come from the detected main packages', () => {
    const opts = [{ value: '.', label: '.' }, { value: './cmd/server', label: './cmd/server' }];
    const f = goSchema({ mainPackageOptions: opts }).typeSpecific.find(x => x.key === 'typeOptions.packagePath') as any;
    expect(f.options).toEqual(opts);
    const none = goSchema({}).typeSpecific.find(x => x.key === 'typeOptions.packagePath') as any;
    expect(none.options).toEqual([]);
  });

  test('fields depend on the launch mode', () => {
    const dep = (key: string) => (all({}).find(f => f.key === key) as any).dependsOn;
    expect(dep('typeOptions.packagePath')).toEqual({ key: 'typeOptions.launchMode', oneOf: ['run', 'build', 'install'] });
    expect(dep('typeOptions.testArgs')).toEqual({ key: 'typeOptions.launchMode', equals: 'test' });
    expect(dep('typeOptions.outputPath')).toEqual({ key: 'typeOptions.launchMode', equals: 'build' });
    expect(dep('typeOptions.customArgs')).toEqual({ key: 'typeOptions.launchMode', equals: 'custom' });
    expect(dep('typeOptions.race')).toEqual({ key: 'typeOptions.launchMode', oneOf: ['run', 'test', 'build'] });
    expect(dep('port')).toEqual({ key: 'typeOptions.launchMode', oneOf: ['run', 'custom'] });
  });

  test('the debug prerequisites banner is gone, whatever the context says', () => {
    const keys = all({ goExtensionMissing: true }).map(f => f.key);
    expect(keys).not.toContain('__debug_info');
  });
});

describe('go helpers', () => {
  test('readGos tolerates strings, objects and junk', () => {
    expect(readGos(['/a', { path: '/b', version: '1.2' }, 3, null, { nope: 1 }])).toEqual([{ path: '/a' }, { path: '/b', version: '1.2' }]);
    expect(readGos(undefined)).toEqual([]);
  });

  test('goOption labels the version', () => {
    expect(goOption({ path: '/g', version: '1.22.3' })).toEqual({ value: '/g', label: '/g — Go 1.22.3' });
    expect(goOption({ path: '/g' })).toEqual({ value: '/g', label: '/g' });
  });
});
