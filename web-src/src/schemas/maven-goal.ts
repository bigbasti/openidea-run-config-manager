// Form of the Maven Goal type: `getFormSchema` of the VS Code extension's
// `src/adapters/maven-goal/MavenGoalAdapter.ts`, copied verbatim except for the out-of-scope parts: the
// Maven and JDK download buttons.
import type { FormSchema } from '../shared/formSchema';
import { dependsOnField, envFilesField, closeTerminalOnExitField } from './sharedFields';
import { jdkOption, readJdks } from './jdks';

// One entry of the goal list (`MavenGoalEntry`): a lifecycle phase ("clean") or a plugin goal
// ("liquibase:dropAll").
interface MavenGoalEntry {
  value: string;
  description: string;
}

const VAR_SYNTAX_HINT =
  'Supports `${VAR}` and `${env:VAR}` (environment variables), `${workspaceFolder}`, `${userHome}`, and `${cwd}` / `${projectPath}`. Unresolved variables expand to an empty string at launch.';

export function mavenGoalSchema(context: Record<string, unknown>): FormSchema {
  const jdks = readJdks(context.jdks);
  const mavenInstalls = (context.mavenInstalls as string[] | undefined) ?? [];
  const detectedBuildRoot = (context.buildRoot as string | undefined) ?? '';
  const loadedGoals = (context.loadedGoals as MavenGoalEntry[] | undefined) ?? [];

  // Group rows so the dropdown's collapsible sections partition cleanly:
  //   - Lifecycle phases (clean / compile / test / package / ...)
  //   - One section per plugin (Liquibase goals, Spring Boot goals, ...)
  //   - "Plugin prefixes" catch-all for plugins whose describe probe
  //     failed and only the prefix was surfaced as a fallback.
  const goalOptions = loadedGoals.map(g => {
    let group: string;
    if (!g.value.includes(':')) {
      group = 'Lifecycle phases';
    } else if (g.value.endsWith(':')) {
      group = 'Plugin prefixes';
    } else {
      // <prefix>:<goal> — group by prefix with a human-readable label.
      const prefix = g.value.split(':')[0];
      group = `${prefix} goals`;
    }
    return {
      value: g.value,
      label: g.value,
      group,
      description: g.description,
    };
  });

  const goalHelp = loadedGoals.length
    ? 'Maven lifecycle phase or plugin goal. The dropdown is grouped — lifecycle phases + one section per plugin detected in pom.xml with its actual goals (liquibase:dropAll, liquibase:update, …). You can chain multiple phases/goals: `clean install`, `clean verify -Pprod`.'
    : 'Maven lifecycle phase or plugin goal. Click "Load phases & plugin goals" to enumerate what your pom\'s plugins expose. Typical values: `clean install`, `verify -Pprod`, `liquibase:dropAll`.';

  return {
    common: [
      {
        kind: 'text',
        key: 'name',
        label: 'Name',
        required: true,
        placeholder: 'My Maven Goal',
        help: 'Display name shown in the sidebar. Purely cosmetic.',
        examples: ['Clean install', 'Liquibase drop'],
      },
      {
        kind: 'folderPath',
        key: 'projectPath',
        label: 'Project path',
        relativeTo: 'workspaceFolder',
        validateBuildPath: 'maven',
        help: 'Path to the Maven project root, relative to the workspace folder.',
        examples: ['', 'backend', 'services/api'],
      },
    ],
    typeSpecific: [
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.goal',
        label: 'Goal / phase',
        required: true,
        options: goalOptions,
        placeholder: 'clean install',
        help: goalHelp,
        examples: [
          'clean install',
          'clean verify -Pprod',
          'liquibase:dropAll -Dliquibase.url=jdbc:h2:mem:test',
        ],
        inspectable: true,
        action: { id: 'loadGoals', label: 'Load phases & plugin goals', busyLabel: 'Loading…' },
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.mavenPath',
        label: 'Maven installation',
        options: mavenInstalls.map(p => ({ value: p, label: p })),
        placeholder: '/opt/maven/apache-maven-3.9.6',
        help: 'Maven install directory. Leave blank to use `mvn` from PATH.',
        examples: ['/opt/maven/apache-maven-3.9.6', '/usr/share/maven'],
      },
      {
        kind: 'text',
        key: 'typeOptions.buildRoot',
        label: 'Build root',
        placeholder: '(auto-detected)',
        help: `Absolute path to the Maven project root (reactor root for multi-module). Detected: ${detectedBuildRoot || '(same as project path)'}.`,
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.jdkPath',
        label: 'JDK',
        options: jdks.map(jdkOption),
        placeholder: '/path/to/jdk',
        help: 'Java installation. Sets JAVA_HOME for mvn.',
        examples: ['/usr/lib/jvm/jdk-21', '/opt/jdk-17'],
      },
      {
        kind: 'boolean',
        key: 'typeOptions.colorOutput',
        label: 'Colored log output',
        inlineLabel: true,
        help: 'Sets FORCE_COLOR=1 / CLICOLOR_FORCE=1 so libraries that auto-detect TTY don\'t strip ANSI codes.',
      },
    ],
    advanced: [
      envFilesField(),
      {
        kind: 'kv',
        key: 'env',
        label: 'Environment variables',
        help: 'Merged on top of inherited env. ' + VAR_SYNTAX_HINT,
        examples: ['MAVEN_OPTS=-Xmx2g', 'DB_URL=${DB_URL}'],
      },
      dependsOnField((context.dependencyOptions as any[] | undefined) ?? []),
      closeTerminalOnExitField(),
    ],
  };
}
