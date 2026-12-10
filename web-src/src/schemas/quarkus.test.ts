// Form tests of the Quarkus type, plus the out-of-scope removals (download buttons).
import { describe, expect, test } from 'vitest';
import { quarkusSchema } from './quarkus';

const all = (ctx: Record<string, unknown>) => {
  const s = quarkusSchema(ctx);
  return [...s.common, ...s.typeSpecific, ...s.advanced];
};

describe('quarkus form schema', () => {
  test('every field has non-empty help', () => {
    for (const f of all({ buildTool: 'maven', jdks: [] })) {
      expect(typeof f.help).toBe('string');
      expect(f.help!.length).toBeGreaterThan(0);
    }
  });

  test('typeSpecific fields include the build, JDK, module, port and color fields', () => {
    const keys = quarkusSchema({ buildTool: 'maven' }).typeSpecific.map(f => f.key);
    expect(keys).toEqual([
      'typeOptions.gradleCommand',
      'typeOptions.gradlePath',
      'typeOptions.mavenPath',
      'typeOptions.buildRoot',
      'typeOptions.jdkPath',
      'typeOptions.module',
      'port',
      'typeOptions.debugPort',
      'typeOptions.colorOutput',
    ]);
  });

  test('has a debug port field and no download action', () => {
    const fields = all({});
    expect(fields.map(f => f.key)).toContain('typeOptions.debugPort');
    expect(fields.filter(f => f.action)).toEqual([]);
  });

  test('options come from the detection context', () => {
    const s = quarkusSchema({
      jdks: [{ path: '/jdk21', version: '21.0.2', vendor: 'Temurin' }, '/jdk17'],
      gradleInstalls: ['/g'],
      mavenInstalls: ['/m'],
      profiles: ['dev', 'prod'],
    });
    const f = (k: string) => [...s.common, ...s.typeSpecific].find(x => x.key === k) as any;
    expect(f('typeOptions.jdkPath').options).toEqual([
      { value: '/jdk21', label: '/jdk21 — Java 21.0.2 (Temurin)' },
      { value: '/jdk17', label: '/jdk17' },
    ]);
    expect(f('typeOptions.gradlePath').options).toEqual([{ value: '/g', label: '/g' }]);
    expect(f('typeOptions.mavenPath').options).toEqual([{ value: '/m', label: '/m' }]);
    expect(f('typeOptions.profile').options).toEqual([{ value: 'dev', label: 'dev' }, { value: 'prod', label: 'prod' }]);
    expect(f('typeOptions.profile').help).toContain('Detected 2 profile(s)');
  });

  test('build tool specific fields depend on the launch mode', () => {
    const s = quarkusSchema({});
    const dep = (k: string) => s.typeSpecific.find(x => x.key === k)?.dependsOn;
    expect(dep('typeOptions.mavenPath')).toEqual({ key: 'typeOptions.launchMode', equals: 'maven' });
    expect(dep('typeOptions.gradleCommand')).toEqual({ key: 'typeOptions.launchMode', equals: 'gradle' });
    expect(dep('typeOptions.module')).toEqual({ key: 'typeOptions.launchMode', equals: 'gradle' });
    expect(dep('typeOptions.gradlePath')).toEqual({ key: 'typeOptions.gradleCommand', equals: 'gradle' });
  });
});
