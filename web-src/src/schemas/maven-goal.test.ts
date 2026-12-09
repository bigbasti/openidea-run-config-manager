// Form tests of the Maven Goal type: the goal groups the action fills, and the out-of-scope removals.
import { describe, expect, test } from 'vitest';
import { mavenGoalSchema } from './maven-goal';

const all = (ctx: Record<string, unknown>) => {
  const s = mavenGoalSchema(ctx);
  return [...s.common, ...s.typeSpecific, ...s.advanced];
};

describe('maven-goal form schema', () => {
  test('every field has non-empty help', () => {
    for (const f of all({})) {
      expect(typeof f.help).toBe('string');
      expect(f.help!.length).toBeGreaterThan(0);
    }
  });

  test('typeSpecific fields', () => {
    expect(mavenGoalSchema({}).typeSpecific.map(f => f.key)).toEqual([
      'typeOptions.goal',
      'typeOptions.mavenPath',
      'typeOptions.buildRoot',
      'typeOptions.jdkPath',
      'typeOptions.colorOutput',
    ]);
  });

  test('only the goal listing has an action (no download buttons)', () => {
    const actions = all({}).filter(f => f.action).map(f => [f.key, f.action!.id]);
    expect(actions).toEqual([['typeOptions.goal', 'loadGoals']]);
  });

  test('goals are grouped: phases, one section per plugin, plugin prefixes', () => {
    const s = mavenGoalSchema({
      loadedGoals: [
        { value: 'clean', description: 'Remove.' },
        { value: 'liquibase:dropAll', description: 'Drops.' },
        { value: 'surefire:', description: 'Probe failed.' },
      ],
    });
    const goal = s.typeSpecific.find(f => f.key === 'typeOptions.goal') as any;
    expect(goal.options.map((o: any) => [o.value, o.group])).toEqual([
      ['clean', 'Lifecycle phases'],
      ['liquibase:dropAll', 'liquibase goals'],
      ['surefire:', 'Plugin prefixes'],
    ]);
    expect(goal.help).toContain('The dropdown is grouped');
  });

  test('options come from the detection context', () => {
    const s = mavenGoalSchema({ jdks: ['/jdk17'], mavenInstalls: ['/m'], buildRoot: '/ws/demo' });
    const f = (k: string) => [...s.common, ...s.typeSpecific].find(x => x.key === k) as any;
    expect(f('typeOptions.jdkPath').options).toEqual([{ value: '/jdk17', label: '/jdk17' }]);
    expect(f('typeOptions.mavenPath').options).toEqual([{ value: '/m', label: '/m' }]);
    expect(f('typeOptions.buildRoot').help).toContain('Detected: /ws/demo.');
    expect(f('projectPath').validateBuildPath).toBe('maven');
  });
});
