// Form of the Gradle Task type: `getFormSchema` of the VS Code extension's
// `src/adapters/gradle-task/GradleTaskAdapter.ts`, copied verbatim except for the out-of-scope parts:
// the Gradle and JDK download buttons.
import type { FormSchema } from '../shared/formSchema';
import { dependsOnField, envFilesField, closeTerminalOnExitField } from './sharedFields';
import { jdkOption, readJdks } from './jdks';

// One task of the listing (`GradleTaskEntry`).
interface GradleTaskEntry {
  group: string;
  name: string;
  description: string;
}

const VAR_SYNTAX_HINT =
  'Supports `${VAR}` and `${env:VAR}` (environment variables), `${workspaceFolder}`, `${userHome}`, and `${cwd}` / `${projectPath}`. Unresolved variables expand to an empty string at launch.';

export function gradleTaskSchema(context: Record<string, unknown>): FormSchema {
  const jdks = readJdks(context.jdks);
  const gradleInstalls = (context.gradleInstalls as string[] | undefined) ?? [];
  const detectedBuildRoot = (context.buildRoot as string | undefined) ?? '';
  const loadedTasks = (context.loadedTasks as GradleTaskEntry[] | undefined) ?? [];

  // Emit structured options — SelectOrCustom will use `group` for its
  // collapsible section headers and `description` for the dim column on
  // each row. The `label` stays as just the task name so the filter
  // matches what the user sees.
  const taskOptions = loadedTasks.map(t => ({
    value: t.name,
    label: t.name,
    group: t.group,
    description: t.description,
  }));

  const taskHelp = loadedTasks.length
    ? `Gradle task name. ${loadedTasks.length} task(s) discovered; pick from the dropdown or type a fully-qualified name (e.g. \`:api:test\`). ` +
      'Arguments are supported: `assemble --parallel`, `:systemtest:test --tests "pkg.*"`.'
    : 'Gradle task name. Click "Load tasks from Gradle" to discover available tasks (may take up to a minute on a cold daemon); in the meantime type any task name, including module-scoped ones like `:api:test` and flags like `--tests "pkg.*"`.';

  return {
    common: [
      {
        kind: 'text',
        key: 'name',
        label: 'Name',
        required: true,
        placeholder: 'My Gradle Task',
        help: 'Display name shown in the sidebar. Purely cosmetic.',
        examples: ['Drop schema', 'Systemtest'],
      },
      {
        kind: 'folderPath',
        key: 'projectPath',
        label: 'Project path',
        relativeTo: 'workspaceFolder',
        validateBuildPath: 'gradle',
        help: 'Path to the Gradle project root, relative to the workspace folder.',
        examples: ['', 'backend', 'systemtest'],
      },
    ],
    typeSpecific: [
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.task',
        label: 'Task',
        required: true,
        options: taskOptions,
        placeholder: 'dropAll',
        help: taskHelp,
        examples: [
          'dropAll',
          'clean build',
          ':api:test --tests "com.example.*IT"',
        ],
        inspectable: true,
        action: { id: 'loadTasks', label: 'Load tasks from Gradle', busyLabel: 'Loading…' },
      },
      {
        kind: 'select',
        key: 'typeOptions.gradleCommand',
        label: 'Gradle command',
        options: [
          { value: './gradlew', label: './gradlew (wrapper)' },
          { value: 'gradle', label: 'gradle (system)' },
        ],
        help: 'Which gradle binary to invoke. Use the wrapper when possible for version reproducibility.',
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.gradlePath',
        label: 'Gradle installation',
        options: gradleInstalls.map(p => ({ value: p, label: p })),
        placeholder: '/opt/gradle/gradle-8.5',
        help: 'Gradle install directory. Used only when "Gradle command" is "gradle" (system). Leave blank to use `gradle` from PATH.',
        examples: ['/opt/gradle/gradle-8.5', '/usr/share/gradle'],
        dependsOn: { key: 'typeOptions.gradleCommand', equals: 'gradle' },
      },
      {
        kind: 'text',
        key: 'typeOptions.buildRoot',
        label: 'Build root',
        placeholder: '(auto-detected)',
        help: `Absolute path to the Gradle project root. Detected: ${detectedBuildRoot || '(same as project path)'}. Override only if auto-detection picked wrong.`,
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.jdkPath',
        label: 'JDK',
        options: jdks.map(jdkOption),
        placeholder: '/path/to/jdk',
        help: 'Java installation. Sets JAVA_HOME for the task. Leave blank to use the build tool\'s default.',
        examples: ['/usr/lib/jvm/jdk-21', '/opt/jdk-17'],
      },
      {
        kind: 'boolean',
        key: 'typeOptions.colorOutput',
        label: 'Colored log output',
        inlineLabel: true,
        help: 'Sets FORCE_COLOR=1 / CLICOLOR_FORCE=1. Note that `--console=plain` (needed for the integrated terminal) still strips some Gradle-native colors; this mostly affects output from tools the task forks.',
      },
    ],
    advanced: [
      envFilesField(),
      {
        kind: 'kv',
        key: 'env',
        label: 'Environment variables',
        help: 'Merged on top of inherited env. ' + VAR_SYNTAX_HINT,
        examples: ['DB_URL=${DB_URL}', 'GRADLE_OPTS=-Xmx2g'],
      },
      dependsOnField((context.dependencyOptions as any[] | undefined) ?? []),
      closeTerminalOnExitField(),
    ],
  };
}
