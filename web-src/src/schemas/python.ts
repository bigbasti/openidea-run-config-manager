// Form of the Python type: `getFormSchema` of the VS Code extension's
// `src/adapters/python/PythonAdapter.ts`, copied verbatim except for the out-of-scope parts (the
// pip-proxy settings panel, the help sentences about version managers the IDE port does not scan,
// the "fresh terminal" wording of the install buttons), plus the helpers the form needs from
// `probePythonsStreaming.ts` (`readPythons`, `pythonOption`) and `frameworkCommands.ts`.
import type { FormField, FormSchema } from '../shared/formSchema';
import { dependsOnField, envFilesField, closeTerminalOnExitField } from './sharedFields';

const VAR_SYNTAX_HINT =
  'Supports `${VAR}` and `${env:VAR}` (environment variables), `${workspaceFolder}`, `${userHome}`, and `${cwd}` / `${projectPath}`. Unresolved variables expand to an empty string at launch.';

export interface PythonInfo {
  // Install directory (`<home>/bin/python3` on POSIX, `<home>\python.exe` on Windows; a virtual
  // environment folder holds `bin/python3` / `Scripts\python.exe`) or the executable itself.
  path: string;
  // Populated by the version probe; absent until it ran.
  version?: string;
}

export interface ScriptEntryPoint {
  // Path relative to the project root, with forward slashes.
  relativePath: string;
}

export interface ModuleEntryPoint {
  // Dotted module name (e.g. 'mypkg.cli').
  dotted: string;
}

export interface FrameworkHit {
  name: string;
  // Relative path of the file the dependency was found in.
  source: string;
}

export interface AsgiAppHit {
  module: string;
  attr: string;
  // `${module}:${attr}` — the format uvicorn / gunicorn want.
  ref: string;
  framework: 'fastapi' | 'flask' | 'starlette' | 'celery';
}

export interface DjangoProject {
  // Relative path under the project, with forward slashes.
  managePy: string;
}

export function readPythons(value: unknown): PythonInfo[] {
  if (!Array.isArray(value)) return [];
  return value.map(v => {
    if (typeof v === 'string') return { path: v };
    if (v && typeof v === 'object' && typeof (v as PythonInfo).path === 'string') {
      return v as PythonInfo;
    }
    return null;
  }).filter((v): v is PythonInfo => v !== null);
}

export function pythonOption(p: PythonInfo): { value: string; label: string } {
  let label = p.path;
  if (p.version) label = `${p.path} — Python ${p.version}`;
  return { value: p.path, label };
}

// `FRAMEWORK_COMMANDS` of frameworkCommands.ts (the Rust adapter keeps the same table).
export const FRAMEWORK_COMMANDS: Record<string, { defaultPort: number | null; commands: string[] }> = {
  '': { defaultPort: null, commands: [] },
  django: {
    defaultPort: 8000,
    commands: [
      'runserver',
      'runserver 0.0.0.0:8000',
      'migrate',
      'makemigrations',
      'shell',
      'createsuperuser',
      'test',
      'collectstatic',
    ],
  },
  fastapi: { defaultPort: 8000, commands: ['app:main --reload'] },
  flask: { defaultPort: 5000, commands: ['--app app run', '--app app run --debug'] },
  uvicorn: { defaultPort: 8000, commands: ['app:main', 'app:main --reload'] },
  gunicorn: { defaultPort: 8000, commands: ['app:app -b 0.0.0.0:8000', 'app:app -w 4 -b 0.0.0.0:8000'] },
  celery: { defaultPort: null, commands: ['-A celery_app worker --loglevel=info', '-A celery_app beat'] },
  typer: { defaultPort: null, commands: [] },
  starlette: { defaultPort: 8000, commands: ['app:main'] },
  click: { defaultPort: null, commands: [] },
};

export function pythonSchema(context: Record<string, unknown>): FormSchema {
  const pythons = readPythons(context.pythons);
  const entryPoints = (context.entryPoints as { scripts: ScriptEntryPoint[]; modules: ModuleEntryPoint[] } | undefined)
    ?? { scripts: [], modules: [] };
  const frameworks = (context.frameworks as FrameworkHit[] | undefined) ?? [];
  const asgiApps = (context.asgiApps as AsgiAppHit[] | undefined) ?? [];
  const djangoProject = (context.djangoProject as DjangoProject | null | undefined) ?? undefined;

  const launchModeField: FormField = {
    kind: 'select',
    key: 'typeOptions.launchMode',
    label: 'Launch mode',
    options: [
      { value: 'script', label: 'Run a script (.py file)' },
      { value: 'module', label: 'Run a module (-m)' },
      { value: 'framework', label: 'Run a framework' },
      { value: 'pytest', label: 'Run pytest' },
      { value: 'custom', label: 'Custom command' },
    ],
    help: 'Selects how the interpreter is invoked. The form changes shape based on this — script mode shows a file picker, framework mode shows a command select scoped to the detected framework, etc.',
  };

  const fwOptions: Array<{ value: string; label: string }> =
    frameworks.map(f => ({ value: f.name as string, label: f.name as string }));
  if (fwOptions.length === 0) fwOptions.push({ value: '', label: '(none detected)' });

  const fwBadge = frameworks.length
    ? `**Detected frameworks:** ${frameworks.map(f => `\`${f.name}\``).join(', ')}\n\n`
    : '';

  // No-venv hint: when none of the detected pythons live under the
  // project (i.e. no `.venv` / `venv` / `env` exists), show an info
  // banner with a [Create .venv] button. Common for fresh clones where
  // the user hasn't run `python -m venv .venv` yet — without it,
  // `pip install <fw>` would dump packages into the system interpreter.
  //
  // Detection of "is a project venv" is conservative: any path that
  // contains the project root as a prefix counts. Misses uv/poetry-
  // managed venvs that live outside the project tree (e.g.
  // `~/.cache/pypoetry/virtualenvs/<name>/`) — those are still
  // selectable, just not recognized as "the project venv".
  const hasProjectVenv = pythons.some(p =>
    /[\\/](\.venv|venv|env)([\\/]|$)/.test(p.path),
  );
  const noVenvHint: FormField | null = (!hasProjectVenv && pythons.length === 0)
    ? null  // No pythons at all — don't suggest venv creation; user has nothing to create one with.
    : !hasProjectVenv
      ? {
          kind: 'info',
          key: 'noVenvHint',
          label: 'No project venv',
          content: {
            banner: {
              kind: 'warning',
              text:
                'No virtual environment found in this project. Without one, ' +
                '`pip install` would write to the system interpreter — usually not what you want. ' +
                'Click below to create a `.venv` using the selected interpreter.',
            },
          },
          action: {
            id: 'createVenv',
            label: 'Create .venv',
            busyLabel: 'Creating .venv…',
            title: 'Run `<python> -m venv .venv` in the project root',
          },
        }
      : null;

  // Framework-import advisory: when launchMode='framework' and a framework
  // is picked, hint at the missing module so the user can pre-emptively
  // install it. We surface a banner that maps the framework to its required
  // `-m` target; the run itself fails with `ModuleNotFoundError` when it is
  // missing.
  const frameworkImportHint: FormField | null = (() => {
    // Static map mirrors the Rust adapter's framework table (FRAMEWORK_M_TARGET).
    const target: Record<string, string | null> = {
      django: 'django', flask: 'flask', uvicorn: 'uvicorn',
      gunicorn: 'gunicorn', celery: 'celery',
      fastapi: 'uvicorn', starlette: 'uvicorn',
      typer: null, click: null,
    };
    const detected = frameworks[0]?.name ?? '';
    const importTarget = detected ? target[detected] : undefined;
    if (!importTarget) return null;
    return {
      kind: 'info',
      key: 'frameworkImportHint',
      label: `Missing package?`,
      content: {
        banner: {
          kind: 'muted',
          text:
            `${detected === importTarget ? detected : `${detected} runs through ${importTarget}`}` +
            ` — make sure \`${importTarget}\` is installed in the chosen interpreter. ` +
            `If it isn't, the run will fail with \`ModuleNotFoundError\`. ` +
            `Click below to install it now.`,
        },
      },
      action: {
        id: `pipInstall:${importTarget}`,
        label: `Install ${importTarget}`,
        busyLabel: `Installing ${importTarget}…`,
        title: `Run \`<python> -m pip install ${importTarget}\` in the project root`,
      },
      dependsOn: { key: 'typeOptions.launchMode', equals: 'framework' },
    };
  })();

  return {
    common: [
      {
        kind: 'text',
        key: 'name',
        label: 'Name',
        required: true,
        placeholder: 'My Python App',
        help: 'Display name shown in the sidebar.',
      },
      {
        kind: 'folderPath',
        key: 'projectPath',
        label: 'Project path',
        relativeTo: 'workspaceFolder',
        help: 'Path to your Python project, relative to the workspace folder.',
        examples: ['', 'apps/api', 'src'],
      },
    ],
    typeSpecific: [
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.pythonPath',
        label: 'Python runtime',
        options: pythons.map(pythonOption),
        placeholder: '/path/to/python-home',
        help:
          fwBadge +
          'Python interpreter to use for this configuration.\n\n' +
          'Auto-detected from the IDE\'s Python interpreters and the project\'s `.venv` / `venv` / `env`; ' +
          'without access to the IDE\'s interpreters, from `$VIRTUAL_ENV` and `python3` on `PATH`. ' +
          'Pick an install directory (`<dir>/bin/python3`, `<dir>\\python.exe`, or a virtual environment) ' +
          'or the interpreter executable itself.\n\n' +
          'Leave blank to use whatever `python3` is on `PATH` when the IDE started.',
        examples: ['/proj/.venv', '~/.pyenv/versions/3.12.1'],
      },
      ...(noVenvHint ? [noVenvHint] : []),
      launchModeField,
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.scriptPath',
        label: 'Script',
        options: entryPoints.scripts.map(s => ({ value: s.relativePath, label: s.relativePath })),
        placeholder: 'main.py',
        help: entryPoints.scripts.length
          ? `Detected ${entryPoints.scripts.length} script(s) with \`if __name__ == "__main__":\`. Pick one or type a different path.`
          : 'Path to the .py file to run. No entry-point scripts detected — type the path you want.',
        dependsOn: { key: 'typeOptions.launchMode', equals: 'script' },
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.moduleName',
        label: 'Module',
        options: entryPoints.modules.map(m => ({ value: m.dotted, label: m.dotted })),
        placeholder: 'mypkg.cli',
        help: entryPoints.modules.length
          ? `Detected ${entryPoints.modules.length} package(s) with a \`__main__.py\`. Pick one or type a different dotted name.`
          : 'Dotted module name (e.g. `mypkg.cli`). Runs via `python -m <module>`.',
        dependsOn: { key: 'typeOptions.launchMode', equals: 'module' },
      },
      {
        kind: 'select',
        key: 'typeOptions.framework',
        label: 'Framework',
        options: fwOptions,
        help: fwBadge + 'Framework to run. The framework command select below offers framework-specific options.',
        dependsOn: { key: 'typeOptions.launchMode', equals: 'framework' },
      },
      ...(frameworkImportHint ? [frameworkImportHint] : []),
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.frameworkCommand',
        label: 'Framework command',
        options: buildFrameworkCommandOptions(frameworks, asgiApps, djangoProject),
        placeholder: 'runserver',
        help: 'Command passed to the framework. The dropdown is scoped to the selected framework above; pick `Custom…` to type your own.',
        dependsOn: { key: 'typeOptions.launchMode', equals: 'framework' },
      },
      {
        kind: 'textarea',
        key: 'typeOptions.pytestArgs',
        label: 'Pytest args',
        rows: 2,
        placeholder: 'tests/foo.py::TestX -k smoke',
        help: 'Free-form pytest selection. Runs `python -m pytest <args>`. ' + VAR_SYNTAX_HINT,
        dependsOn: { key: 'typeOptions.launchMode', equals: 'pytest' },
        inspectable: true,
      },
      {
        kind: 'textarea',
        key: 'typeOptions.customArgs',
        label: 'Custom command',
        rows: 2,
        placeholder: '-c "import sys; print(sys.version)"',
        help: 'Arguments appended verbatim to the interpreter. ' + VAR_SYNTAX_HINT,
        dependsOn: { key: 'typeOptions.launchMode', equals: 'custom' },
        inspectable: true,
      },
      {
        kind: 'number',
        key: 'port',
        label: 'Port (optional)',
        min: 1,
        max: 65535,
        help: 'Informational. Lets you remember which port the app uses; the script itself binds.',
        examples: ['8000', '5000'],
        dependsOn: { key: 'typeOptions.launchMode', equals: ['script', 'module', 'framework', 'custom'] },
      },
    ],
    advanced: [
      envFilesField(),
      {
        kind: 'kv',
        key: 'env',
        label: 'Environment variables',
        help: 'Merged on top of inherited env. ' + VAR_SYNTAX_HINT,
        examples: ['DJANGO_SETTINGS_MODULE=myproj.settings', 'DEBUG=1'],
      },
      {
        kind: 'text',
        key: 'programArgs',
        label: 'Program args',
        placeholder: '--verbose',
        help: 'Arguments passed to the script / module / framework command. ' + VAR_SYNTAX_HINT,
        inspectable: true,
      },
      {
        kind: 'text',
        key: 'vmArgs',
        label: 'Interpreter args',
        placeholder: '-O -W default',
        help: 'Flags passed to the python interpreter itself (before the script / -m). E.g. `-O` (optimize), `-W default` (warning filter), `-Xfaulthandler`. ' + VAR_SYNTAX_HINT,
        examples: ['-O', '-W default', '-Xfaulthandler'],
        inspectable: true,
      },
      dependsOnField((context.dependencyOptions as any[] | undefined) ?? []),
      closeTerminalOnExitField(),
    ],
  };
}

function buildFrameworkCommandOptions(
  frameworks: FrameworkHit[],
  asgiApps: AsgiAppHit[],
  djangoProject: DjangoProject | undefined,
): Array<{ value: string; label: string; group?: string; description?: string }> {
  const out: Array<{ value: string; label: string; group?: string; description?: string }> = [];
  for (const f of frameworks) {
    // Project-specific suggestions FIRST — values derived from actual
    // source-scan hits, not the static "app:main --reload" boilerplate.
    if (f.name === 'django' && djangoProject) {
      // Django: route through manage.py so DJANGO_SETTINGS_MODULE
      // auto-loads. `python -m django <subcmd>` would require the user
      // to set the env var manually.
      const mp = djangoProject.managePy;
      out.push(
        { value: `${mp} runserver`,             label: `${mp} runserver`,            group: 'django', description: 'detected' },
        { value: `${mp} runserver 0.0.0.0:8000`, label: `${mp} runserver 0.0.0.0:8000`, group: 'django', description: 'detected (all interfaces)' },
        { value: `${mp} migrate`,               label: `${mp} migrate`,              group: 'django', description: 'detected' },
        { value: `${mp} makemigrations`,        label: `${mp} makemigrations`,       group: 'django', description: 'detected' },
        { value: `${mp} shell`,                 label: `${mp} shell`,                group: 'django', description: 'detected' },
        { value: `${mp} createsuperuser`,       label: `${mp} createsuperuser`,      group: 'django', description: 'detected' },
        { value: `${mp} test`,                  label: `${mp} test`,                 group: 'django', description: 'detected' },
        { value: `${mp} collectstatic`,         label: `${mp} collectstatic`,        group: 'django', description: 'detected' },
      );
    }
    // ASGI/WSGI app instances — `<module>:<attr>` for FastAPI / Flask /
    // Starlette, and `-A <module>` for Celery.
    const projectAppsForFramework = asgiApps.filter(a => a.framework === f.name);
    for (const a of projectAppsForFramework) {
      if (f.name === 'fastapi' || f.name === 'starlette') {
        out.push({
          value: `${a.ref} --reload`,
          label: `${a.ref} --reload`,
          group: f.name,
          description: 'detected (with auto-reload)',
        });
        out.push({
          value: a.ref,
          label: a.ref,
          group: f.name,
          description: 'detected',
        });
      } else if (f.name === 'flask') {
        // Flask CLI takes `--app <module>` not `<module>:<attr>` —
        // `flask --app <module>` looks for the FIRST Flask instance
        // by convention; if multiple, the user's explicit `<attr>`
        // (`<module>:<attr>`) variant disambiguates.
        out.push({
          value: `--app ${a.module} run`,
          label: `--app ${a.module} run`,
          group: f.name,
          description: 'detected',
        });
        out.push({
          value: `--app ${a.module} run --debug`,
          label: `--app ${a.module} run --debug`,
          group: f.name,
          description: 'detected (debug mode)',
        });
      } else if (f.name === 'celery') {
        out.push({
          value: `-A ${a.module} worker --loglevel=info`,
          label: `-A ${a.module} worker --loglevel=info`,
          group: 'celery',
          description: 'detected (worker)',
        });
        out.push({
          value: `-A ${a.module} beat`,
          label: `-A ${a.module} beat`,
          group: 'celery',
          description: 'detected (beat)',
        });
        out.push({
          value: `-A ${a.module} flower`,
          label: `-A ${a.module} flower`,
          group: 'celery',
          description: 'detected (flower monitor)',
        });
      }
    }
    // Gunicorn doesn't have its own ctor — it RUNS WSGI/ASGI apps.
    // Reuse the FastAPI/Flask/Starlette hits as candidates.
    if (f.name === 'gunicorn') {
      const wsgiCandidates = asgiApps.filter(a =>
        a.framework === 'fastapi' || a.framework === 'flask' || a.framework === 'starlette',
      );
      for (const a of wsgiCandidates) {
        out.push({
          value: `${a.ref} -b 0.0.0.0:8000`,
          label: `${a.ref} -b 0.0.0.0:8000`,
          group: 'gunicorn',
          description: `detected (${a.framework})`,
        });
        out.push({
          value: `${a.ref} -w 4 -b 0.0.0.0:8000`,
          label: `${a.ref} -w 4 -b 0.0.0.0:8000`,
          group: 'gunicorn',
          description: `detected (${a.framework}, 4 workers)`,
        });
      }
    }
    // Generic fallback suggestions from the static spec — useful when
    // detection didn't find anything (CLI-only frameworks, or projects
    // where the instance lives somewhere we don't scan).
    const spec = FRAMEWORK_COMMANDS[f.name];
    if (!spec) continue;
    for (const cmd of spec.commands) {
      out.push({ value: cmd, label: cmd, group: f.name });
    }
  }
  return out;
}
