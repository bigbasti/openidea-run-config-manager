// Form of the Spring Boot type: `getFormSchema` of the VS Code extension's
// `src/adapters/spring-boot/SpringBootAdapter.ts`, copied verbatim except for the out-of-scope parts:
// the Gradle / Maven / JDK download buttons and the debugger line of the JDK help; "VS Code" in the
// JDK help reads "the IDE". The debug port applies to every launch mode here (java-main too: Debug
// starts the JVM with JDWP listening on it).
import type { FormSchema } from '../shared/formSchema';
import { dependsOnField, envFilesField, closeTerminalOnExitField } from './sharedFields';
import { jdkOption, readJdks } from './jdks';

// `MainClassCandidate` of `java-shared/findMainClasses.ts`.
export interface MainClassCandidate {
  fqn: string;
  file: string;
  isSpringBoot: boolean;
}

// Shared help-text footer for fields where ${VAR} expansion applies. The
// actual expansion happens at launch — the stored text keeps its ${VAR}
// literal so the same config works across environments.
const VAR_SYNTAX_HINT =
  'Supports `${VAR}` and `${env:VAR}` (environment variables), `${workspaceFolder}`, `${userHome}`, and `${cwd}` / `${projectPath}`. Unresolved variables expand to an empty string at launch.';

export function springBootSchema(context: Record<string, unknown>): FormSchema {
  const mainClasses = (context.mainClasses as MainClassCandidate[] | undefined) ?? [];
  const jdks = readJdks(context.jdks);
  const gradleInstalls = (context.gradleInstalls as string[] | undefined) ?? [];
  const mavenInstalls = (context.mavenInstalls as string[] | undefined) ?? [];
  const detectedBuildTool = (context.buildTool as string | undefined) ?? 'maven';
  const detectedGradle = (context.gradleCommand as string | undefined) ?? './gradlew';
  const detectedBuildRoot = (context.buildRoot as string | undefined) ?? '';

  const mainClassOptions = mainClasses.map(m => ({
    value: m.fqn,
    label: m.isSpringBoot ? `🚀 ${m.fqn}` : m.fqn,
  }));

  const jdkOptions = jdks.map(jdkOption);
  const gradleInstallOptions = gradleInstalls.map(p => ({ value: p, label: p }));
  const mavenInstallOptions = mavenInstalls.map(p => ({ value: p, label: p }));
  const detectedProfiles = (context.profiles as string[] | undefined) ?? [];
  const profileOptions = detectedProfiles.map(p => ({ value: p, label: p }));
  // hasDevTools is tri-state:
  //   true  — found the dependency in build.gradle / pom.xml
  //   false — probed and didn't find it (warn the user)
  //   undefined — probe hasn't run yet (no warning — prevents a
  //               flash of yellow while streaming detect catches up)
  const hasDevTools = context.hasDevTools as boolean | undefined;
  // Tri-state like hasDevTools. Only triggers the colorOutput warning
  // when definitely true; undefined (probe pending) stays quiet.
  const hasCustomLogbackCfg = context.hasCustomLogback as boolean | undefined;

  return {
    common: [
      {
        kind: 'text',
        key: 'name',
        label: 'Name',
        required: true,
        placeholder: 'My Spring App',
        help: 'Display name shown in the sidebar. Purely cosmetic.',
        examples: ['API server', 'Backend dev'],
      },
      {
        kind: 'folderPath',
        key: 'projectPath',
        label: 'Project path',
        relativeTo: 'workspaceFolder',
        validateBuildPath: 'either',
        help: 'Path to the Spring Boot project root, relative to the workspace folder.',
        examples: ['', 'backend', 'services/api'],
      },
      {
        kind: 'select',
        key: 'typeOptions.launchMode',
        label: 'Launch mode',
        options: [
          { value: 'maven', label: 'Maven (mvn spring-boot:run)' },
          { value: 'gradle', label: 'Gradle (bootRun)' },
          { value: 'java-main', label: 'java -cp ... MainClass' },
        ],
        help: `How to start the app. Maven/Gradle invoke the build tool's Spring Boot task (slower but picks up source changes). java-main runs the compiled class directly — fastest, but you must build first. Detected build tool: ${detectedBuildTool}.`,
      },
      {
        kind: 'csvChecklist',
        key: 'typeOptions.profiles',
        label: 'Active profiles',
        options: profileOptions,
        placeholder: detectedProfiles.length
          ? 'Custom profiles (comma-separated)'
          : 'dev,local',
        help: detectedProfiles.length
          ? `Detected ${detectedProfiles.length} profile(s) from application-*.{properties,yml,yaml}. Check the ones you want active; add custom ones in the text field.`
          : 'Spring profiles to activate (comma-separated). No application-<profile>.properties files detected — type profile names manually.',
        examples: ['dev', 'dev,local', 'prod'],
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
        help: `Gradle install directory. Used only when "Gradle command" is set to "gradle" (system). Leave blank to use "gradle" from PATH. Auto-detected installs appear in the dropdown.`,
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
        help: `Absolute path to the Gradle/Maven project root (where settings.gradle / reactor pom.xml lives). Detected: ${detectedBuildRoot || '(same as project path)'}. Override only if auto-detection picked wrong.`,
        dependsOn: { key: 'typeOptions.launchMode', equals: ['maven', 'gradle', 'java-main'] },
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.jdkPath',
        label: 'JDK',
        options: jdkOptions,
        placeholder: '/path/to/jdk',
        help:
          'Java installation used for this config. Always shown (no longer just for `java-main`) — Maven / Gradle also need the right JDK to compile sources that target newer Java releases.\n\n' +
          '**Applied as:**\n' +
          '- the `java` binary when `launchMode=java-main`\n' +
          '- `JAVA_HOME` for the `./gradlew` / `mvn` child process (build-time compilation, `bootRun`, tests, classpath recompute)\n\n' +
          'Leave blank to inherit `JAVA_HOME` from the shell that launched the IDE.',
        examples: ['/usr/lib/jvm/jdk-21', '/opt/jdk-17'],
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.mainClass',
        label: 'Main class',
        required: true,
        options: mainClassOptions,
        placeholder: 'com.example.MyApp',
        help: mainClasses.length > 0
          ? `Scanned ${mainClasses.length} candidate(s). 🚀 marks @SpringBootApplication classes.`
          : 'No main classes detected. Type the fully qualified class name.',
        examples: ['com.example.MyApp', 'com.example.Server'],
        dependsOn: { key: 'typeOptions.launchMode', equals: 'java-main' },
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
        action: {
          id: 'recomputeClasspath',
          label: 'Recompute classpath',
          busyLabel: 'Recomputing…',
          // The companion toggle for "do it every run" lives on the
          // same row, flush right. Same launchMode gating applies via
          // the parent field's dependsOn.
          sideToggle: {
            key: 'typeOptions.recomputeClasspathOnRun',
            label: 'Recompute classpath on each run',
            help:
              'When enabled, the classpath is rebuilt by the build tool every time you start this configuration, and the saved value above is overwritten with the result.\n\n' +
              'Use this when your project picks up new dependencies frequently — without it, a saved classpath can go stale (missing a newly-added jar, or pinning an upgraded library to its old version) and the app launches against the wrong classes.\n\n' +
              '**Cost:** each launch waits for the recompute, which adds the build tool\'s startup time (Gradle/Maven daemon: a few seconds; cold daemon: up to a minute).',
          },
        },
      },
      {
        kind: 'text',
        key: 'typeOptions.module',
        label: 'Module (optional)',
        placeholder: 'api',
        help: 'For multi-module projects, the submodule name or relative path. Purely informational in v1.',
        examples: ['api', 'services/auth'],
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
        help: 'JDWP port the application JVM listens on when started with Debug (attach a Remote JVM Debug configuration to it). Default 5005.',
        examples: ['5005', '5006'],
      },
      {
        kind: 'boolean',
        key: 'typeOptions.rebuildOnSave',
        label: 'Rebuild on save (hot reload)',
        inlineLabel: true,
        help:
          'Launches a second Gradle task in continuous mode alongside the app: `./gradlew -t :<module>:classes :<module>:processResources`.\n\n' +
          'Edits to Java sources and resource files (`application*.properties`, templates, `static/`) trigger a recompile → DevTools picks up the classpath change and warm-restarts the Spring context.\n\n' +
          '**Requirements** (all three must hold for hot reload to actually fire):\n' +
          '- `org.springframework.boot:spring-boot-devtools` on the classpath. Best declared as `developmentOnly` in `build.gradle` so it\'s excluded from production artifacts.\n' +
          '- `bootRun` must fork a separate JVM (the Spring Boot plugin\'s default) so DevTools can restart the app without bringing down Gradle.\n' +
          '- For multi-module projects: edits to **sibling** modules the app depends on won\'t be picked up by `:<module>:classes` alone. If you need cross-module hot-reload, replace this shortcut with a manually-authored Gradle Task config that runs `-t build -x test -x check` from the build root.\n\n' +
          'If hot reload isn\'t working, open the `(watch)` terminal and verify Gradle is actually rebuilding on your save — if it is but the app doesn\'t reload, the issue is DevTools on the classpath, not the watcher.\n\n' +
          'Requires **Gradle** — Maven mode has no built-in watch task.',
        // Warn only when we've definitely probed and didn't find DevTools
        // (hasDevTools === false). The undefined case means detection
        // is still in flight — stay quiet until we know.
        warning: hasDevTools === false
          ? 'spring-boot-devtools not found in build.gradle / pom.xml — hot reload will NOT work. '
            + 'Add `developmentOnly "org.springframework.boot:spring-boot-devtools"` (Gradle) or the '
            + '<dependency> block (Maven) to enable it. The watcher will still rebuild on save, but the running app won\'t pick up the changes.'
          : undefined,
        // Gate the warning on the checkbox being ticked — a user who
        // never enables Rebuild on save doesn't need the DevTools hint
        // pushed at them. It only matters when they actually opt in.
        warningDependsOn: { key: 'typeOptions.rebuildOnSave', equals: true },
        dependsOn: { key: 'typeOptions.launchMode', equals: ['gradle', 'java-main'] },
      },
      {
        kind: 'boolean',
        key: 'typeOptions.colorOutput',
        label: 'Colored log output',
        inlineLabel: true,
        help:
          'Forces ANSI colors in the terminal by setting spring.output.ansi.enabled=ALWAYS plus ' +
          'FORCE_COLOR=1 / CLICOLOR_FORCE=1 env vars. Libraries that auto-detect TTY will stop ' +
          'stripping color codes. Also injects -Dlogging.pattern.console=… via JAVA_TOOL_OPTIONS ' +
          'so Spring Boot\'s default Logback console appender emits %clr(…) ANSI wrappers.',
        warning: hasCustomLogbackCfg === true
          ? 'A custom logback / log4j2 config was found in src/main/resources with its own '
            + '<pattern>. Our colored-output pattern is injected via -Dlogging.pattern.console, '
            + 'which the project\'s file overrides. The FORCE_COLOR env vars are still set (so '
            + 'libraries like Spring Boot banner / child processes still colour their output), '
            + 'but the main log line format comes from your logback file. Either reference '
            + '${LOG_PATTERN} in your custom pattern, or delete the custom logback file to '
            + 'fall back to Spring Boot\'s default.'
          : undefined,
        warningDependsOn: { key: 'typeOptions.colorOutput', equals: true },
      },
    ],
    advanced: [
      envFilesField(),
      {
        kind: 'kv',
        key: 'env',
        label: 'Environment variables',
        help:
          'Merged on top of inherited env.\n\n' +
          '**Note:** `JAVA_OPTS` is NOT read by Gradle / Spring Boot `bootRun` — it\'s a convention of shell wrappers (`catalina.sh`, `maven`) only. Put JVM flags in the **VM args** field above (they\'re injected via `JAVA_TOOL_OPTIONS` for gradle mode).\n\n' +
          VAR_SYNTAX_HINT,
        examples: ['SPRING_PROFILES_ACTIVE=dev', 'JAVA_HOME=/opt/jdk-21', 'DB_URL=${DB_URL}'],
      },
      {
        kind: 'text',
        key: 'programArgs',
        label: 'Program args',
        placeholder: '--server.port=8081',
        help: 'Passed to the Spring Boot app. ' + VAR_SYNTAX_HINT,
        examples: ['--server.port=8081', '--debug', '--config=${workspaceFolder}/conf'],
        inspectable: true,
      },
      {
        kind: 'text',
        key: 'vmArgs',
        label: 'VM args',
        placeholder: '-Xmx1g',
        help:
          'JVM flags.\n\n' +
          '**Applied as:**\n' +
          '- directly in `java-main` mode\n' +
          '- wrapped in `-Dspring-boot.run.jvmArguments` for Maven\n' +
          '- injected via `JAVA_TOOL_OPTIONS` for Gradle (`bootRun` has no first-class `vmArgs` channel, but the forked JVM honors `JAVA_TOOL_OPTIONS`)\n\n' +
          VAR_SYNTAX_HINT,
        examples: ['-Xmx1g', '-Xmx2g -XX:+UseG1GC', '-Dapp.home=${workspaceFolder}'],
        inspectable: true,
      },
      dependsOnField((context.dependencyOptions as any[] | undefined) ?? []),
      closeTerminalOnExitField(),
    ],
  };
}
