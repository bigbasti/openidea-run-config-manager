// Ports of the form tests of SpringBootAdapter.test.ts ("form schema", "JDK visibility") and the
// readJdks / jdkOption helpers of probeJdksStreaming.ts, plus the out-of-scope removals.
import { describe, expect, test } from 'vitest';
import { springBootSchema } from './spring-boot';
import { jdkOption, readJdks } from './jdks';

const all = (ctx: Record<string, unknown>) => {
  const s = springBootSchema(ctx);
  return [...s.common, ...s.typeSpecific, ...s.advanced];
};

describe('spring-boot form schema', () => {
  test('every field has non-empty help', () => {
    for (const f of all({ buildTool: 'maven', mainClasses: [], jdks: [] })) {
      expect(typeof f.help).toBe('string');
      expect(f.help!.length).toBeGreaterThan(0);
    }
  });

  test('typeSpecific fields include the build, JDK, main class, classpath, module and port fields', () => {
    const keys = springBootSchema({ buildTool: 'maven', mainClasses: [], jdks: [] }).typeSpecific.map(f => f.key);
    expect(keys).toEqual(expect.arrayContaining([
      'typeOptions.gradleCommand',
      'typeOptions.jdkPath',
      'typeOptions.mainClass',
      'typeOptions.classpath',
      'typeOptions.module',
      'port',
    ]));
  });

  test('JDK field is shown for every launch mode, not just java-main', () => {
    const jdk = springBootSchema({ buildTool: 'gradle' }).typeSpecific.find(f => f.key === 'typeOptions.jdkPath');
    expect(jdk).toBeDefined();
    expect(jdk?.dependsOn).toBeUndefined();
  });

  test('options come from the detection context', () => {
    const s = springBootSchema({
      mainClasses: [{ fqn: 'com.x.App', file: '/a', isSpringBoot: true }, { fqn: 'com.x.Cli', file: '/b', isSpringBoot: false }],
      jdks: [{ path: '/jdk21', version: '21.0.2', vendor: 'Temurin' }, '/jdk17'],
      profiles: ['dev', 'prod'],
      gradleInstalls: ['/g'],
      mavenInstalls: ['/m'],
    });
    const field = (k: string) => [...s.common, ...s.typeSpecific].find(f => f.key === k) as any;
    expect(field('typeOptions.mainClass').options).toEqual([{ value: 'com.x.App', label: '🚀 com.x.App' }, { value: 'com.x.Cli', label: 'com.x.Cli' }]);
    expect(field('typeOptions.jdkPath').options).toEqual([{ value: '/jdk21', label: '/jdk21 — Java 21.0.2 (Temurin)' }, { value: '/jdk17', label: '/jdk17' }]);
    expect(field('typeOptions.profiles').options.map((o: any) => o.value)).toEqual(['dev', 'prod']);
    expect(field('typeOptions.gradlePath').options).toEqual([{ value: '/g', label: '/g' }]);
    expect(field('typeOptions.mavenPath').options).toEqual([{ value: '/m', label: '/m' }]);
  });

  test('classpath field carries the recompute action and the on-run toggle', () => {
    const cp = springBootSchema({}).typeSpecific.find(f => f.key === 'typeOptions.classpath') as any;
    expect(cp.action.id).toBe('recomputeClasspath');
    expect(cp.action.sideToggle.key).toBe('typeOptions.recomputeClasspathOnRun');
  });

  test('devtools / logback warnings follow the tri-state context flags', () => {
    const warn = (ctx: Record<string, unknown>, key: string) => (all(ctx).find(f => f.key === key) as any).warning;
    expect(warn({}, 'typeOptions.rebuildOnSave')).toBeUndefined();
    expect(warn({ hasDevTools: false }, 'typeOptions.rebuildOnSave')).toContain('spring-boot-devtools not found');
    expect(warn({ hasDevTools: true }, 'typeOptions.rebuildOnSave')).toBeUndefined();
    expect(warn({ hasCustomLogback: true }, 'typeOptions.colorOutput')).toContain('custom logback');
  });

  test('out of scope: no download buttons, no debugger help; the debug port is in every launch mode', () => {
    const fields = all({});
    const port = fields.find(f => f.key === 'typeOptions.debugPort')!;
    expect(port.dependsOn).toBeUndefined();
    expect(port.help).toContain('Default 5005');
    for (const f of fields) {
      const id = (f as any).action?.id;
      expect(id === undefined || id === 'recomputeClasspath').toBe(true);
    }
    const jdk = fields.find(f => f.key === 'typeOptions.jdkPath')!;
    expect(jdk.help).not.toContain('debug');
  });

  test('advanced fields', () => {
    expect(springBootSchema({}).advanced.map(f => f.key)).toEqual([
      'envFiles', 'env', 'programArgs', 'vmArgs', 'dependsOn', 'closeTerminalOnExit',
    ]);
  });
});

describe('jdk helpers', () => {
  test('readJdks accepts strings and objects, drops junk', () => {
    expect(readJdks(['/a', { path: '/b', version: '17' }, 3, null, { x: 1 }])).toEqual([{ path: '/a' }, { path: '/b', version: '17' }]);
    expect(readJdks(undefined)).toEqual([]);
  });

  test('jdkOption labels', () => {
    expect(jdkOption({ path: '/a' })).toEqual({ value: '/a', label: '/a' });
    expect(jdkOption({ path: '/a', version: '21' })).toEqual({ value: '/a', label: '/a — Java 21' });
    expect(jdkOption({ path: '/a', version: '21', vendor: 'Zulu' })).toEqual({ value: '/a', label: '/a — Java 21 (Zulu)' });
  });
});
