// Form of the Quarkus type: `getFormSchema` of the VS Code extension's
// `src/adapters/quarkus/QuarkusAdapter.ts`, copied verbatim except for the out-of-scope parts: the
// Gradle / Maven / JDK download buttons.
import type { FormSchema } from '../shared/formSchema';
import { dependsOnField, envFilesField, closeTerminalOnExitField } from './sharedFields';
import { jdkOption, readJdks } from './jdks';

// Shared help-text footer for fields where ${VAR} expansion applies. The
// actual expansion happens at launch — the stored text keeps its ${VAR}
// literal so the same config works across environments.
const VAR_SYNTAX_HINT =
  'Supports `${VAR}` and `${env:VAR}` (environment variables), `${workspaceFolder}`, `${userHome}`, and `${cwd}` / `${projectPath}`. Unresolved variables expand to an empty string at launch.';

export function quarkusSchema(context: Record<string, unknown>): FormSchema {
  const jdks = readJdks(context.jdks);
  const gradleInstalls = (context.gradleInstalls as string[] | undefined) ?? [];
  const mavenInstalls = (context.mavenInstalls as string[] | undefined) ?? [];
  const detectedBuildTool = (context.buildTool as string | undefined) ?? 'maven';
  const detectedGradle = (context.gradleCommand as string | undefined) ?? './gradlew';
  const detectedBuildRoot = (context.buildRoot as string | undefined) ?? '';
  const detectedProfiles = (context.profiles as string[] | undefined) ?? [];

  const jdkOptions = jdks.map(jdkOption);
  const gradleInstallOptions = gradleInstalls.map(p => ({ value: p, label: p }));
  const mavenInstallOptions = mavenInstalls.map(p => ({ value: p, label: p }));
  const profileOptions = detectedProfiles.map(p => ({ value: p, label: p }));

  return {
    common: [
      {
        kind: 'text',
        key: 'name',
        label: 'Name',
        required: true,
        placeholder: 'My Quarkus App',
        help: 'Display name shown in the sidebar. Purely cosmetic.',
        examples: ['API server', 'Backend dev'],
      },
      {
        kind: 'folderPath',
        key: 'projectPath',
        label: 'Project path',
        relativeTo: 'workspaceFolder',
        validateBuildPath: 'either',
        help: 'Path to the Quarkus project root, relative to the workspace folder.',
        examples: ['', 'backend', 'services/api'],
      },
      {
        kind: 'select',
        key: 'typeOptions.launchMode',
        label: 'Launch mode',
        options: [
          { value: 'maven', label: 'Maven (mvn quarkus:dev)' },
          { value: 'gradle', label: 'Gradle (quarkusDev)' },
        ],
        help: `How to start the app in dev mode. Quarkus dev mode has built-in Live Coding — no separate watcher task needed. Detected build tool: ${detectedBuildTool}.`,
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.profile',
        label: 'Profile',
        options: profileOptions,
        placeholder: detectedProfiles.length ? 'Pick or type a profile' : 'dev',
        help: detectedProfiles.length
          ? `Detected ${detectedProfiles.length} profile(s) from application.properties / application-*.yml. Passed as -Dquarkus.profile. Quarkus honors only one active profile.`
          : 'Active Quarkus profile (passed as -Dquarkus.profile). Quarkus honors only one profile at a time. Leave blank to use the default (dev in quarkus:dev).',
        examples: ['dev', 'staging', 'local'],
      },
    ],
    typeSpecific: [
      {
        kind: 'select',
        key: 'typeOptions.gradleCommand',
        label: 'Gradle command',
        options: [
          { value: './gradlew', label: './gradlew (wrapper)' },
          { value: 'gradle', label: 'gradle (system)' },
        ],
        help: `Which gradle binary to invoke. Detected: ${detectedGradle}. Override if the wrapper is missing or out-of-date.`,
        dependsOn: { key: 'typeOptions.launchMode', equals: 'gradle' },
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.gradlePath',
        label: 'Gradle installation',
        options: gradleInstallOptions,
        placeholder: '/opt/gradle/gradle-7.6.2',
        help: 'Gradle install directory. Used only when "Gradle command" is set to "gradle" (system). Leave blank to use "gradle" from PATH.',
        examples: ['/opt/gradle/gradle-8.5', '/usr/share/gradle'],
        dependsOn: { key: 'typeOptions.gradleCommand', equals: 'gradle' },
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.mavenPath',
        label: 'Maven installation',
        options: mavenInstallOptions,
        placeholder: '/opt/maven/apache-maven-3.9.6',
        help: 'Maven install directory. Leave blank to use "mvn" from PATH.',
        examples: ['/opt/maven/apache-maven-3.9.6', '/usr/share/maven'],
        dependsOn: { key: 'typeOptions.launchMode', equals: 'maven' },
      },
      {
        kind: 'text',
        key: 'typeOptions.buildRoot',
        label: 'Build root',
        placeholder: '(auto-detected)',
        help: `Absolute path to the Gradle/Maven project root. Detected: ${detectedBuildRoot || '(same as project path)'}. Override only if auto-detection picked wrong.`,
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.jdkPath',
        label: 'JDK',
        options: jdkOptions,
        placeholder: '/path/to/jdk',
        help: 'Java installation. Sets JAVA_HOME before launching the build tool. Leave blank to use the build tool\'s default.',
        examples: ['/usr/lib/jvm/jdk-21', '/opt/jdk-17'],
      },
      {
        kind: 'text',
        key: 'typeOptions.module',
        label: 'Module (optional)',
        placeholder: 'api',
        help: 'For multi-module Gradle projects, the submodule name. Used to scope the quarkusDev task as :<module>:quarkusDev.',
        examples: ['api', 'services/auth'],
        dependsOn: { key: 'typeOptions.launchMode', equals: 'gradle' },
      },
      {
        kind: 'number',
        key: 'port',
        label: 'Port (optional)',
        min: 1,
        max: 65535,
        help: 'Informational — the app itself is responsible for binding.',
        examples: ['8080', '8081'],
      },
      {
        kind: 'number',
        key: 'typeOptions.debugPort',
        label: 'Debug port',
        min: 1,
        max: 65535,
        help: 'JDWP port. Debug starts Quarkus dev mode with -Ddebug=<port>. Default 5005.',
        examples: ['5005', '5006'],
      },
      {
        kind: 'boolean',
        key: 'typeOptions.colorOutput',
        label: 'Colored log output',
        inlineLabel: true,
        help:
          'Sets `FORCE_COLOR=1` and `CLICOLOR_FORCE=1` so libraries that auto-detect TTY don\'t strip ANSI codes.\n\n' +
          'Quarkus\'s console usually gets colors right on its own, but the integrated terminal can confuse its detection.',
      },
    ],
    advanced: [
      envFilesField(),
      {
        kind: 'kv',
        key: 'env',
        label: 'Environment variables',
        help: 'Merged on top of inherited env. ' + VAR_SYNTAX_HINT,
        examples: ['QUARKUS_PROFILE=dev', 'JAVA_HOME=/opt/jdk-21', 'DB_URL=${DB_URL}'],
      },
      {
        kind: 'text',
        key: 'programArgs',
        label: 'Program args',
        placeholder: '--server.port=8081',
        help: 'Passed to the Quarkus app. ' + VAR_SYNTAX_HINT,
        examples: ['--config=${workspaceFolder}/conf'],
        inspectable: true,
      },
      {
        kind: 'text',
        key: 'vmArgs',
        label: 'VM args',
        placeholder: '-Xmx1g',
        help:
          'JVM flags. Quarkus dev mode forwards these to the forked JVM via `-Djvm.args` when set.\n\n' +
          VAR_SYNTAX_HINT,
        examples: ['-Xmx1g', '-Xmx2g -XX:+UseG1GC'],
        inspectable: true,
      },
      dependsOnField((context.dependencyOptions as any[] | undefined) ?? []),
      closeTerminalOnExitField(),
    ],
  };
}
