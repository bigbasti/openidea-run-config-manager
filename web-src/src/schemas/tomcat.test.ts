// Form tests of the Tomcat type, plus the out-of-scope removals (download buttons).
import { describe, expect, test } from 'vitest';
import { tomcatSchema } from './tomcat';
import { schemaFor } from './index';

const all = (ctx: Record<string, unknown>) => {
  const s = tomcatSchema(ctx);
  return [...s.common, ...s.typeSpecific, ...s.advanced];
};

describe('tomcat form schema', () => {
  test('is registered for the tomcat type', () => {
    expect(schemaFor('tomcat', {})).toEqual(tomcatSchema({}));
  });

  test('every field has non-empty help', () => {
    for (const f of all({})) {
      expect(typeof f.help).toBe('string');
      expect(f.help!.length).toBeGreaterThan(0);
    }
  });

  test('common and type-specific fields in the order of the extension', () => {
    const s = tomcatSchema({});
    expect(s.common.map(f => f.key)).toEqual(['name', 'projectPath', 'typeOptions.tomcatHome', 'typeOptions.jdkPath']);
    expect(s.typeSpecific.map(f => f.key)).toEqual([
      'typeOptions.httpPort',
      'typeOptions.httpsPort',
      'typeOptions.ajpPort',
      'typeOptions.jmxPort',
      'typeOptions.debugPort',
      'typeOptions.buildProjectPath',
      'typeOptions.buildTool',
      'typeOptions.gradlePath',
      'typeOptions.gradleCommand',
      'typeOptions.mavenPath',
      'typeOptions.buildRoot',
      'typeOptions.artifactPath',
      'typeOptions.artifactKind',
      'typeOptions.applicationContext',
      'typeOptions.profiles',
      'typeOptions.reloadable',
      'typeOptions.rebuildOnSave',
      'typeOptions.colorOutput',
    ]);
    expect(s.advanced.map(f => f.key)).toEqual(['envFiles', 'env', 'typeOptions.vmOptions', 'dependsOn', 'closeTerminalOnExit']);
  });

  test('has a debug port field and no download action', () => {
    const fields = all({});
    expect(fields.map(f => f.key)).toContain('typeOptions.debugPort');
    expect(fields.filter(f => f.action)).toEqual([]);
    const home = fields.find(f => f.key === 'typeOptions.tomcatHome')!;
    expect(home.help).not.toContain('cloud icon');
  });

  test('options come from the detection context', () => {
    const s = tomcatSchema({
      tomcatInstalls: ['/opt/tc11'],
      jdks: [{ path: '/jdk21', version: '21.0.2', vendor: 'Temurin' }, '/jdk17'],
      gradleInstalls: ['/g'],
      mavenInstalls: ['/m'],
      artifacts: [{ path: '/p/build/libs/app.war', kind: 'war', label: 'app.war (war)', mtime: 0 }],
      profiles: ['dev', 'prod'],
    });
    const f = (k: string) => all({}).length && [...s.common, ...s.typeSpecific].find(x => x.key === k) as any;
    expect(f('typeOptions.tomcatHome').options).toEqual([{ value: '/opt/tc11', label: '/opt/tc11' }]);
    expect(f('typeOptions.jdkPath').options).toEqual([
      { value: '/jdk21', label: '/jdk21 — Java 21.0.2 (Temurin)' },
      { value: '/jdk17', label: '/jdk17' },
    ]);
    expect(f('typeOptions.gradlePath').options).toEqual([{ value: '/g', label: '/g' }]);
    expect(f('typeOptions.mavenPath').options).toEqual([{ value: '/m', label: '/m' }]);
    expect(f('typeOptions.artifactPath').options).toEqual([{ value: '/p/build/libs/app.war', label: 'app.war (war)' }]);
    expect(f('typeOptions.profiles').options).toEqual([{ value: 'dev', label: 'dev' }, { value: 'prod', label: 'prod' }]);
    expect(f('typeOptions.profiles').help).toContain('Detected 2 profile(s)');
  });

  test('build tool specific fields depend on the build tool', () => {
    const s = tomcatSchema({});
    const dep = (k: string) => s.typeSpecific.find(x => x.key === k)?.dependsOn;
    expect(dep('typeOptions.gradlePath')).toEqual({ key: 'typeOptions.buildTool', equals: 'gradle' });
    expect(dep('typeOptions.gradleCommand')).toEqual({ key: 'typeOptions.buildTool', equals: 'gradle' });
    expect(dep('typeOptions.mavenPath')).toEqual({ key: 'typeOptions.buildTool', equals: 'maven' });
    expect(dep('typeOptions.buildRoot')).toEqual({ key: 'typeOptions.buildTool', equals: ['gradle', 'maven'] });
    expect(dep('typeOptions.rebuildOnSave')).toEqual({ key: 'typeOptions.buildTool', equals: 'gradle' });
  });

  test('dev tools and logback warnings only once detection has decided', () => {
    const w = (ctx: Record<string, unknown>, k: string) => tomcatSchema(ctx).typeSpecific.find(x => x.key === k)?.warning;
    expect(w({}, 'typeOptions.rebuildOnSave')).toBeUndefined();
    expect(w({ hasDevTools: false }, 'typeOptions.rebuildOnSave')).toContain('spring-boot-devtools not found');
    expect(w({ hasDevTools: true }, 'typeOptions.rebuildOnSave')).toBeUndefined();
    expect(w({ hasCustomLogback: true }, 'typeOptions.colorOutput')).toContain('custom logback');
    expect(w({ hasCustomLogback: false }, 'typeOptions.colorOutput')).toBeUndefined();
  });
});
