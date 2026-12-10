// Form tests of the Java Application type: the options come from the detection context, the
// launch-mode gating of the fields, and the removal of the out-of-scope download / debug controls.
import { describe, expect, test } from 'vitest';
import { javaSchema } from './java';

const fields = (ctx: Record<string, unknown>) => {
  const s = javaSchema(ctx);
  return [...s.common, ...s.typeSpecific, ...s.advanced] as any[];
};
const field = (ctx: Record<string, unknown>, key: string) => fields(ctx).find(f => f.key === key);

describe('java form schema', () => {
  test('every field has non-empty help', () => {
    for (const f of fields({})) expect(f.help?.length ?? 0).toBeGreaterThan(0);
  });

  test('offers the five launch modes', () => {
    expect(field({}, 'typeOptions.launchMode').options.map((o: any) => o.value)).toEqual([
      'maven', 'gradle', 'java-main', 'maven-custom', 'gradle-custom',
    ]);
  });

  test('options come from the detection context, main classes without the Spring tag', () => {
    const ctx = {
      mainClasses: [{ fqn: 'com.x.App', file: '/a', isSpringBoot: true }],
      jdks: [{ path: '/jdk21', version: '21.0.2', vendor: 'Temurin' }],
      gradleInstalls: ['/g'],
      mavenInstalls: ['/m'],
    };
    expect(field(ctx, 'typeOptions.mainClass').options).toEqual([{ value: 'com.x.App', label: 'com.x.App' }]);
    expect(field(ctx, 'typeOptions.jdkPath').options).toEqual([{ value: '/jdk21', label: '/jdk21 — Java 21.0.2 (Temurin)' }]);
    expect(field(ctx, 'typeOptions.gradlePath').options).toEqual([{ value: '/g', label: '/g' }]);
    expect(field(ctx, 'typeOptions.mavenPath').options).toEqual([{ value: '/m', label: '/m' }]);
  });

  test('fields are gated by the launch mode', () => {
    expect(field({}, 'typeOptions.customArgs').dependsOn.equals).toEqual(['maven-custom', 'gradle-custom']);
    expect(field({}, 'typeOptions.mainClass').dependsOn.equals).toEqual(['maven', 'java-main']);
    expect(field({}, 'typeOptions.classpath').dependsOn.equals).toBe('java-main');
    expect(field({}, 'vmArgs').dependsOn.equals).toBe('java-main');
    expect(field({}, 'programArgs').dependsOn.equals).toEqual(['maven', 'gradle', 'java-main']);
    expect(field({}, 'typeOptions.classpath').action.id).toBe('recomputeClasspath');
  });

  test('warns that gradle run needs the application plugin', () => {
    expect(field({ buildTool: 'gradle', hasApplicationPlugin: false }, 'typeOptions.launchMode').help).toContain('does NOT apply');
    expect(field({ buildTool: 'gradle', hasApplicationPlugin: true }, 'typeOptions.launchMode').help).not.toContain('does NOT apply');
    expect(field({ buildTool: null }, 'typeOptions.launchMode').help).toContain('Detected build tool: maven.');
  });

  test('download buttons are out of scope; the debug port is there', () => {
    for (const f of fields({})) {
      expect(f.action?.id ?? '').not.toMatch(/Download$/);
    }
    expect(fields({}).map(f => f.key)).toContain('typeOptions.debugPort');
  });
});
