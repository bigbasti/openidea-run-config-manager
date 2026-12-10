// Form of the Java Application type: `getFormSchema` of the VS Code extension's
// `src/adapters/java/JavaAdapter.ts`, copied verbatim except for the out-of-scope parts: the Gradle /
// Maven / JDK download buttons.
import type { FormSchema } from '../shared/formSchema';
import { dependsOnField, envFilesField, closeTerminalOnExitField } from './sharedFields';
import { jdkOption, readJdks } from './jdks';
import type { MainClassCandidate } from './spring-boot';

const VAR_SYNTAX_HINT =
  'Supports `${VAR}` and `${env:VAR}` (environment variables), `${workspaceFolder}`, `${userHome}`, and `${cwd}` / `${projectPath}`. Unresolved variables expand to an empty string at launch.';

export function javaSchema(context: Record<string, unknown>): FormSchema {
  const mainClasses = (context.mainClasses as MainClassCandidate[] | undefined) ?? [];
  const jdks = readJdks(context.jdks);
  const gradleInstalls = (context.gradleInstalls as string[] | undefined) ?? [];
  const mavenInstalls = (context.mavenInstalls as string[] | undefined) ?? [];
  const detectedBuildTool = (context.buildTool as string | undefined) ?? 'maven';
  const detectedGradle = (context.gradleCommand as string | undefined) ?? './gradlew';
  const detectedBuildRoot = (context.buildRoot as string | undefined) ?? '';
  const hasApplicationPlugin = Boolean(context.hasApplicationPlugin);

  // For Java we ignore the Spring tag — every main class is a legitimate
  // candidate. Sort stays stable (findMainClasses already sorts).
  const mainClassOptions = mainClasses.map(m => ({ value: m.fqn, label: m.fqn }));
  const jdkOptions = jdks.map(jdkOption);
  const gradleInstallOptions = gradleInstalls.map(p => ({ value: p, label: p }));
  const mavenInstallOptions = mavenInstalls.map(p => ({ value: p, label: p }));

  const launchHelp =
    `How to start the app. Maven uses \`mvn exec:java\` (runs in the Maven JVM — vmArgs ignored). ` +
    `Gradle uses the \`run\` task from the \`application\` plugin (vmArgs also ignored; set them in ` +
    `\`applicationDefaultJvmArgs\` in build.gradle). java-main runs \`java -cp … MainClass\` directly ` +
    `and is the only mode where vmArgs work reliably. Detected build tool: ${detectedBuildTool}.` +
    (context.buildTool === 'gradle' && !hasApplicationPlugin
      ? ` ⚠️ build.gradle does NOT apply the \`application\` plugin — \`./gradlew run\` will fail. Add \`plugins { application }\` and set \`application.mainClass\`, or switch to java-main mode.`
      : '');

  return {
    common: [
      {
        kind: 'text',
        key: 'name',
        label: 'Name',
        required: true,
        placeholder: 'My Java App',
        help: 'Display name shown in the sidebar. Purely cosmetic.',
        examples: ['Import job', 'CLI tool'],
      },
      {
        kind: 'folderPath',
        key: 'projectPath',
        label: 'Project path',
        relativeTo: 'workspaceFolder',
        validateBuildPath: 'either',
        help: 'Path to the project root, relative to the workspace folder.',
        examples: ['', 'backend', 'tools/importer'],
      },
      {
        kind: 'select',
        key: 'typeOptions.launchMode',
        label: 'Launch mode',
        options: [
          { value: 'maven', label: 'Maven (mvn exec:java)' },
          { value: 'gradle', label: 'Gradle (application plugin: run)' },
          { value: 'java-main', label: 'java -cp … MainClass' },
          { value: 'maven-custom', label: 'Maven — custom command' },
          { value: 'gradle-custom', label: 'Gradle — custom command' },
        ],
        help: launchHelp,
      },
      {
        kind: 'textarea',
        key: 'typeOptions.customArgs',
        label: 'Custom command',
        required: true,
        rows: 2,
        placeholder: ':systemtest:systemtestDev --tests "com.example.pkg.*Test"',
        help:
          'Free-form command tail appended to the build-tool binary.\n\n' +
          'Use this for ad-hoc invocations that don\'t fit the standard main-class / program-args split — e.g. running a specific Gradle test task with `--tests` filters. Quoted arguments are preserved.\n\n' +
          '**Program args**, **VM args**, and **Main class** are all **ignored** in custom modes.',
        examples: [
          ':api:test --tests "com.example.*IT"',
          'clean build -x test',
          ':systemtest:systemtestDev --tests "com.example.systemtest.tests.*.intf.*"',
        ],
        inspectable: true,
        dependsOn: { key: 'typeOptions.launchMode', equals: ['maven-custom', 'gradle-custom'] },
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
        dependsOn: { key: 'typeOptions.launchMode', equals: ['gradle', 'gradle-custom'] },
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.gradlePath',
        label: 'Gradle installation',
        options: gradleInstallOptions,
        placeholder: '/opt/gradle/gradle-8.5',
        help: 'Gradle install directory. Used only when "Gradle command" is "gradle" (system). Leave blank to use `gradle` from PATH.',
        examples: ['/opt/gradle/gradle-8.5', '/usr/share/gradle'],
        dependsOn: { key: 'typeOptions.gradleCommand', equals: 'gradle' },
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.mavenPath',
        label: 'Maven installation',
        options: mavenInstallOptions,
        placeholder: '/opt/maven/apache-maven-3.9.6',
        help: 'Maven install directory. Leave blank to use `mvn` from PATH.',
        examples: ['/opt/maven/apache-maven-3.9.6', '/usr/share/maven'],
        dependsOn: { key: 'typeOptions.launchMode', equals: ['maven', 'maven-custom'] },
      },
      {
        kind: 'text',
        key: 'typeOptions.buildRoot',
        label: 'Build root',
        placeholder: '(auto-detected)',
        help: `Absolute path to the Gradle/Maven project root. Detected: ${detectedBuildRoot || '(same as project path)'}. Override only if auto-detection picked wrong.`,
        dependsOn: { key: 'typeOptions.launchMode', equals: ['maven', 'gradle', 'maven-custom', 'gradle-custom'] },
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.jdkPath',
        label: 'JDK',
        options: jdkOptions,
        placeholder: '/path/to/jdk',
        help: 'Java installation. In java-main mode we run `<jdkPath>/bin/java`; in maven/gradle modes we set JAVA_HOME. Leave blank to use `java` from PATH.',
        examples: ['/usr/lib/jvm/jdk-21', '/opt/jdk-17'],
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.mainClass',
        label: 'Main class',
        required: true,
        options: mainClassOptions,
        placeholder: 'com.example.Main',
        help: mainClasses.length > 0
          ? `Scanned ${mainClasses.length} candidate(s). Maven's exec:java takes this as -Dexec.mainClass; java-main runs it directly. In Gradle mode the class is read from \`application { mainClass }\` in build.gradle and this field is hidden.`
          : 'Fully qualified class name with a public static void main(String[]) method. Required except in Gradle mode.',
        examples: ['com.example.Main', 'com.example.cli.App'],
        dependsOn: { key: 'typeOptions.launchMode', equals: ['maven', 'java-main'] },
      },
      {
        kind: 'textarea',
        key: 'typeOptions.classpath',
        label: 'Classpath',
        required: true,
        rows: 3,
        placeholder: 'target/classes:lib/*',
        help: 'Colon-separated on macOS/Linux, semicolon on Windows. Click "Recompute classpath" to populate from your build tool. Values containing "*" are a placeholder hint — recompute before saving.',
        dependsOn: { key: 'typeOptions.launchMode', equals: 'java-main' },
        action: { id: 'recomputeClasspath', label: 'Recompute classpath', busyLabel: 'Recomputing…' },
      },
      {
        kind: 'text',
        key: 'typeOptions.module',
        label: 'Module (optional)',
        placeholder: 'api',
        help: 'For multi-module Gradle projects, the submodule name. Used to scope the run task as :<module>:run.',
        examples: ['api', 'tools/importer'],
        dependsOn: { key: 'typeOptions.launchMode', equals: 'gradle' },
      },
      {
        kind: 'number',
        key: 'port',
        label: 'Port (optional)',
        min: 1,
        max: 65535,
        help: 'Informational — the app itself is responsible for binding.',
        examples: ['8080'],
      },
      {
        kind: 'number',
        key: 'typeOptions.debugPort',
        label: 'Debug port',
        min: 1,
        max: 65535,
        help: 'JDWP port used when running in debug mode. Default 5005.',
        examples: ['5005', '5006'],
      },
      {
        kind: 'boolean',
        key: 'typeOptions.colorOutput',
        label: 'Colored log output',
        inlineLabel: true,
        help:
          'Sets `FORCE_COLOR=1` / `CLICOLOR_FORCE=1` so libraries that auto-detect TTY don\'t strip ANSI codes in the integrated terminal.',
      },
    ],
    advanced: [
      envFilesField(),
      {
        kind: 'kv',
        key: 'env',
        label: 'Environment variables',
        help: 'Merged on top of inherited env. ' + VAR_SYNTAX_HINT,
        examples: ['JAVA_HOME=/opt/jdk-21', 'CONFIG_FILE=${workspaceFolder}/conf'],
      },
      {
        kind: 'text',
        key: 'programArgs',
        label: 'Program args',
        placeholder: '--config=app.yml',
        help: 'Passed to the Java app. ' + VAR_SYNTAX_HINT,
        examples: ['--config=app.yml', '-v -n 100'],
        inspectable: true,
        // programArgs are IGNORED in maven-custom / gradle-custom — those
        // modes use the `customArgs` field instead. Hiding the field here
        // prevents users from typing into a slot that won't take effect.
        dependsOn: { key: 'typeOptions.launchMode', equals: ['maven', 'gradle', 'java-main'] },
      },
      {
        kind: 'text',
        key: 'vmArgs',
        label: 'VM args',
        placeholder: '-Xmx1g',
        help:
          'JVM flags applied directly to the `java` command line.\n\n' +
          VAR_SYNTAX_HINT,
        examples: ['-Xmx1g', '-Xmx2g -XX:+UseG1GC', '-Dapp.home=${workspaceFolder}'],
        inspectable: true,
        // vmArgs are ONLY honored in java-main mode. Maven's exec:java
        // runs inside the Maven JVM itself; Gradle's `run` task reads
        // JVM args from `applicationDefaultJvmArgs` in build.gradle, not
        // the CLI. The -custom modes drive the tool directly from
        // `customArgs`. Hide the field everywhere else so the input
        // simply isn't available when it wouldn't do anything.
        dependsOn: { key: 'typeOptions.launchMode', equals: 'java-main' },
      },
      dependsOnField((context.dependencyOptions as any[] | undefined) ?? []),
      closeTerminalOnExitField(),
    ],
  };
}
