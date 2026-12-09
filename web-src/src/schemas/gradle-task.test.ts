// Form tests of the Gradle Task type: the options the actions fill, and the out-of-scope removals.
import { describe, expect, test } from 'vitest';
import { gradleTaskSchema } from './gradle-task';

const all = (ctx: Record<string, unknown>) => {
  const s = gradleTaskSchema(ctx);
  return [...s.common, ...s.typeSpecific, ...s.advanced];
};

describe('gradle-task form schema', () => {
  test('every field has non-empty help', () => {
    for (const f of all({})) {
      expect(typeof f.help).toBe('string');
      expect(f.help!.length).toBeGreaterThan(0);
    }
  });

  test('typeSpecific fields', () => {
    expect(gradleTaskSchema({}).typeSpecific.map(f => f.key)).toEqual([
      'typeOptions.task',
      'typeOptions.gradleCommand',
      'typeOptions.gradlePath',
      'typeOptions.buildRoot',
      'typeOptions.jdkPath',
      'typeOptions.colorOutput',
    ]);
  });

  test('only the task listing has an action (no download buttons)', () => {
    const actions = all({}).filter(f => f.action).map(f => [f.key, f.action!.id]);
    expect(actions).toEqual([['typeOptions.task', 'loadTasks']]);
  });

  test('loaded tasks become grouped options and the help counts them', () => {
    const s = gradleTaskSchema({
      loadedTasks: [
        { group: 'Build tasks', name: 'assemble', description: 'Assembles.' },
        { group: 'Other tasks', name: ':api:test', description: '' },
      ],
    });
    const task = s.typeSpecific.find(f => f.key === 'typeOptions.task') as any;
    expect(task.options).toEqual([
      { value: 'assemble', label: 'assemble', group: 'Build tasks', description: 'Assembles.' },
      { value: ':api:test', label: ':api:test', group: 'Other tasks', description: '' },
    ]);
    expect(task.help).toContain('2 task(s) discovered');
  });

  test('the gradle path depends on the system gradle command', () => {
    const f = gradleTaskSchema({}).typeSpecific.find(x => x.key === 'typeOptions.gradlePath')!;
    expect(f.dependsOn).toEqual({ key: 'typeOptions.gradleCommand', equals: 'gradle' });
  });

  test('options come from the detection context', () => {
    const s = gradleTaskSchema({
      jdks: [{ path: '/jdk21', version: '21.0.2', vendor: 'Temurin' }, '/jdk17'],
      gradleInstalls: ['/g'],
      buildRoot: '/ws/demo',
    });
    const f = (k: string) => [...s.common, ...s.typeSpecific].find(x => x.key === k) as any;
    expect(f('typeOptions.jdkPath').options).toEqual([
      { value: '/jdk21', label: '/jdk21 — Java 21.0.2 (Temurin)' },
      { value: '/jdk17', label: '/jdk17' },
    ]);
    expect(f('typeOptions.gradlePath').options).toEqual([{ value: '/g', label: '/g' }]);
    expect(f('typeOptions.buildRoot').help).toContain('Detected: /ws/demo.');
    expect(f('projectPath').validateBuildPath).toBe('gradle');
  });
});
