// Form of the Tomcat type: `getFormSchema` of the VS Code extension's
// `src/adapters/tomcat/TomcatAdapter.ts`, copied verbatim except for the out-of-scope parts: the
// Tomcat / JDK / Gradle / Maven download buttons (and the help sentence pointing at the Tomcat one).
import type { FormSchema } from '../shared/formSchema';
import { dependsOnField, envFilesField, closeTerminalOnExitField } from './sharedFields';
import { jdkOption, readJdks } from './jdks';

// Shared help-text footer — mirrors the Spring Boot adapter's pattern.
const VAR_SYNTAX_HINT =
  'Supports `${VAR}`, `${env:VAR}`, `${workspaceFolder}`, `${userHome}`, and `${cwd}` / `${projectPath}`. Unresolved variables expand to empty strings at launch.';

export function tomcatSchema(context: Record<string, unknown>): FormSchema {
  const tomcatInstalls = (context.tomcatInstalls as string[] | undefined) ?? [];
  const jdks = readJdks(context.jdks);
  const gradleInstalls = (context.gradleInstalls as string[] | undefined) ?? [];
  const mavenInstalls = (context.mavenInstalls as string[] | undefined) ?? [];
  const artifacts = (context.artifacts as Array<{ path: string; kind: string; label: string }> | undefined) ?? [];
  const detectedProfiles = (context.profiles as string[] | undefined) ?? [];
  const profileOptions = detectedProfiles.map(p => ({ value: p, label: p }));
  // Tri-state: undefined while probing, true/false once resolved. We
  // only fire the warning when definitively false to avoid flashing
  // yellow while streaming detect catches up.
  const hasDevTools = context.hasDevTools as boolean | undefined;
  const hasCustomLogbackCfg = context.hasCustomLogback as boolean | undefined;

  return {
    common: [
      {
        kind: 'text',
        key: 'name',
        label: 'Name',
        required: true,
        placeholder: 'Local Tomcat',
        help: 'Display name shown in the sidebar.',
        examples: ['Demo on Tomcat', 'Backend (Tomcat)'],
      },
      {
        kind: 'folderPath',
        key: 'projectPath',
        label: 'Project path',
        relativeTo: 'workspaceFolder',
        help: 'Path to the web-app project (the one whose WAR / exploded dir you want to deploy).',
        examples: ['', 'api', 'webapp'],
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.tomcatHome',
        label: 'Tomcat installation',
        required: true,
        options: tomcatInstalls.map(p => ({ value: p, label: p })),
        placeholder: '/opt/apache-tomcat-10.1.18',
        help:
          'Absolute path to the Tomcat install (`CATALINA_HOME`). Must contain `bin/catalina.sh` and `conf/server.xml`.\n\n' +
          'Auto-detected from `CATALINA_HOME` / `TOMCAT_HOME` / `/opt/apache-tomcat-*`.',
        examples: ['/opt/apache-tomcat-10.1.18', '/usr/share/tomcat10'],
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.jdkPath',
        label: 'JDK',
        options: jdks.map(jdkOption),
        placeholder: '/usr/lib/jvm/zulu-17-amd64',
        help: 'JDK to run Tomcat with. Leave blank for `java` from PATH.',
        examples: ['/usr/lib/jvm/zulu-17-amd64', '/opt/jdk-21'],
      },
    ],
    typeSpecific: [
      // Ports section.
      {
        kind: 'number',
        key: 'typeOptions.httpPort',
        label: 'HTTP port',
        min: 1,
        max: 65535,
        help: 'Port for the HTTP connector. Written into server.xml of the per-config CATALINA_BASE.',
        examples: ['8080', '8181'],
      },
      {
        kind: 'number',
        key: 'typeOptions.httpsPort',
        label: 'HTTPS port (optional)',
        min: 1,
        max: 65535,
        help: 'If set, enables the HTTPS connector. Your Tomcat install must have the SSL connector configured.',
        examples: ['8443'],
      },
      {
        kind: 'number',
        key: 'typeOptions.ajpPort',
        label: 'AJP port (optional)',
        min: 1,
        max: 65535,
        help: 'If set, enables the AJP connector.',
        examples: ['8009'],
      },
      {
        kind: 'number',
        key: 'typeOptions.jmxPort',
        label: 'JMX port (optional)',
        min: 1,
        max: 65535,
        help: 'Enables JMX remote by passing -Dcom.sun.management.jmxremote.port=<n>.',
        examples: ['1099'],
      },
      {
        kind: 'number',
        key: 'typeOptions.debugPort',
        label: 'Debug port',
        min: 1,
        max: 65535,
        help: 'JDWP port used when running in debug mode. Default 8000.',
        examples: ['8000', '5005'],
      },
      // Deployment section.
      {
        kind: 'folderPath',
        key: 'typeOptions.buildProjectPath',
        label: 'Build project path',
        validateBuildPath: 'either',
        help:
          'Path (relative to workspace folder) of the project that produces the artifact.\n\n' +
          'Leave blank to use the **Project path** field above.\n\n' +
          'Used for the `gradle :<module>:war` task scoping in multi-module projects.',
        examples: ['', 'api', 'web'],
      },
      {
        kind: 'select',
        key: 'typeOptions.buildTool',
        label: 'Build tool',
        options: [
          { value: 'gradle', label: 'Gradle' },
          { value: 'maven', label: 'Maven' },
          { value: 'none', label: 'None (artifact is already built)' },
        ],
        help: 'Which build tool to invoke before deploying. Choose None if you build the artifact externally.',
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.gradlePath',
        label: 'Gradle installation',
        options: gradleInstalls.map(p => ({ value: p, label: p })),
        placeholder: '/opt/gradle/gradle-8.5',
        help: 'Gradle install dir. Only used when "Build tool" = Gradle AND the Gradle command is set to `gradle` (system).',
        dependsOn: { key: 'typeOptions.buildTool', equals: 'gradle' },
      },
      {
        kind: 'select',
        key: 'typeOptions.gradleCommand',
        label: 'Gradle command',
        options: [
          { value: './gradlew', label: './gradlew (wrapper)' },
          { value: 'gradle', label: 'gradle (system)' },
        ],
        help: 'Prefer the wrapper. Fall back to system `gradle` if the project has no wrapper.',
        dependsOn: { key: 'typeOptions.buildTool', equals: 'gradle' },
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.mavenPath',
        label: 'Maven installation',
        options: mavenInstalls.map(p => ({ value: p, label: p })),
        placeholder: '/opt/maven/apache-maven-3.9.6',
        help: 'Maven install dir. Leave blank to use `mvn` from PATH.',
        dependsOn: { key: 'typeOptions.buildTool', equals: 'maven' },
      },
      {
        kind: 'text',
        key: 'typeOptions.buildRoot',
        label: 'Build root (optional)',
        placeholder: '(auto — same as Project path)',
        help:
          'Absolute path to the Gradle/Maven root (where `settings.gradle` / reactor `pom.xml` lives). Leave blank to use the **Project path** above.',
        dependsOn: { key: 'typeOptions.buildTool', equals: ['gradle', 'maven'] },
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.artifactPath',
        label: 'Artifact to deploy',
        required: true,
        options: artifacts.map(a => ({ value: a.path, label: a.label })),
        placeholder: '/git/…/build/libs/app.war',
        help:
          'WAR file or exploded web-app directory to deploy to Tomcat.\n\n' +
          '**Auto-scanned from:**\n' +
          '- `build/libs/*.war` (Gradle)\n' +
          '- `build/exploded/*` (Gradle exploded)\n' +
          '- `target/*.war` (Maven)\n\n' +
          'Pick **Custom…** to point to a WAR anywhere on disk.',
        examples: ['/git/project/build/libs/api.war'],
      },
      {
        kind: 'select',
        key: 'typeOptions.artifactKind',
        label: 'Artifact kind',
        options: [
          { value: 'war', label: 'WAR file (packaged)' },
          { value: 'exploded', label: 'Exploded directory' },
        ],
        help:
          '**Exploded** deployments support hot reload: Tomcat watches `WEB-INF/classes` and reloads the webapp.\n\n' +
          '**Packaged WARs** redeploy by re-exploding the file — slower, but matches production layout.',
      },
      {
        kind: 'text',
        key: 'typeOptions.applicationContext',
        label: 'Application context',
        placeholder: '/',
        help: 'Path under which Tomcat mounts the webapp. "/" = root context.',
        examples: ['/', '/api', '/demo'],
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
          ? `Detected ${detectedProfiles.length} profile(s) in the webapp's resources. Selected profiles are passed to the JVM as -Dspring.profiles.active=<csv> via CATALINA_OPTS. Safe to leave blank for non-Spring webapps — the flag is only added when profiles are picked.`
          : 'Spring profiles to activate. No profile files detected in this project, but you can still type them (passed via -Dspring.profiles.active). Leave blank if the webapp isn\'t Spring-based.',
        examples: ['dev', 'dev,local', 'prod'],
      },
      {
        kind: 'boolean',
        key: 'typeOptions.reloadable',
        label: 'Reloadable context (hot reload)',
        help:
          'Sets `<Context reloadable="true"/>` so Tomcat reloads the webapp when `WEB-INF/classes` changes.\n\n' +
          'Best paired with an **exploded** deployment and **Rebuild on save**.',
        // Reloadable only applies to exploded deployments — Tomcat watches
        // WEB-INF/classes directories, and a packaged WAR's classes live
        // inside the archive until it's re-exploded on the next (re)deploy.
        // Warn when both flags disagree so the user knows why saves don't
        // trigger reloads.
        warning:
          'Reloadable contexts only apply to exploded deployments — Tomcat watches ' +
          'WEB-INF/classes as a directory, and a packaged WAR stays as an archive until ' +
          'it\'s redeployed. Switch "Artifact kind" below to "Exploded directory", or ' +
          'disable this checkbox.',
        warningDependsOn: {
          all: [
            { key: 'typeOptions.reloadable', equals: true },
            { key: 'typeOptions.artifactKind', equals: 'war' },
          ],
        },
      },
      {
        kind: 'boolean',
        key: 'typeOptions.rebuildOnSave',
        label: 'Rebuild on save',
        inlineLabel: true,
        help:
          'Spawns `./gradlew -t :<module>:classes` in the background so edits recompile automatically.\n\n' +
          'Combined with **Reloadable context**, this gives a fast iteration loop.\n\n' +
          'Requires **Gradle** — Maven has no built-in watch task.',
        dependsOn: { key: 'typeOptions.buildTool', equals: 'gradle' },
        // For Spring-Boot-on-Tomcat the Gradle watcher recompiles classes,
        // but hot reload in the deployed webapp still comes from DevTools.
        // Without DevTools on the webapp's classpath the rebuild just
        // touches class files that Tomcat doesn't redeploy on its own
        // (unless Reloadable is also true + artifact is exploded — but
        // even then the reload is context-level, not DevTools-fast).
        warning: hasDevTools === false
          ? 'spring-boot-devtools not found in the deployed webapp\'s build file. Rebuilds will still run, but hot reload needs DevTools on the classpath. Add `developmentOnly "org.springframework.boot:spring-boot-devtools"` (Gradle) or the <dependency> block (Maven) to the webapp module. Without DevTools, you\'re relying on Tomcat\'s context-level reload — which requires Reloadable + an exploded artifact.'
          : undefined,
        warningDependsOn: { key: 'typeOptions.rebuildOnSave', equals: true },
      },
      {
        kind: 'boolean',
        key: 'typeOptions.colorOutput',
        label: 'Colored log output',
        inlineLabel: true,
        help:
          'Forces ANSI colors in the terminal by setting `FORCE_COLOR=1` / `CLICOLOR_FORCE=1` and, for Spring Boot apps, `spring.output.ansi.enabled=ALWAYS`.\n\n' +
          'Also injects `-Dlogging.pattern.console=…` via `CATALINA_OPTS` so Spring Boot\'s default Logback console appender emits `%clr(…)` ANSI wrappers.',
        warning: hasCustomLogbackCfg === true
          ? 'A custom logback / log4j2 config was found in src/main/resources with its own <pattern>. Our colored-output pattern is injected via -Dlogging.pattern.console, which the project\'s file overrides. FORCE_COLOR still takes effect for child processes, but the main log line format comes from your logback file. Either reference ${LOG_PATTERN} in your custom pattern, or delete the custom logback file to fall back to Spring Boot\'s default.'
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
        help: 'Merged on top of inherited env. ' + VAR_SYNTAX_HINT,
        examples: ['CATALINA_OPTS=-Xms512m', 'JPDA_ADDRESS=localhost:8000'],
      },
      {
        kind: 'text',
        key: 'typeOptions.vmOptions',
        label: 'VM options',
        placeholder: '-Xmx1g -Dapp.home=${workspaceFolder}',
        help:
          'JVM flags appended to CATALINA_OPTS. ' + VAR_SYNTAX_HINT,
        examples: ['-Xmx1g', '-Xmx2g -XX:+UseG1GC -Dapp.home=${workspaceFolder}'],
        inspectable: true,
      },
      dependsOnField((context.dependencyOptions as any[] | undefined) ?? []),
      closeTerminalOnExitField(),
    ],
  };
}
