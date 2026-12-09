// Ports of the form tests of PythonAdapter.detect.test.ts (getFormSchema), plus the helpers of
// probePythonsStreaming.ts and the context-driven parts of the form (venv hint, install hint,
// framework command options).
import { describe, expect, test } from 'vitest';
import { pythonOption, pythonSchema, readPythons } from './python';

describe('python form: fields', () => {
  test('typeSpecific includes python runtime, launchMode, mode-specific fields', () => {
    const schema = pythonSchema({
      pythons: [{ path: '/opt/py-3.12', version: '3.12.1' }],
      entryPoints: { scripts: [{ relativePath: 'app.py' }], modules: [{ dotted: 'pkg.cli' }] },
      frameworks: [{ name: 'django', source: 'pyproject.toml' }],
    });
    const keys = schema.typeSpecific.map(f => f.key);
    for (const k of [
      'typeOptions.pythonPath', 'typeOptions.launchMode', 'typeOptions.scriptPath', 'typeOptions.moduleName',
      'typeOptions.framework', 'typeOptions.frameworkCommand', 'typeOptions.pytestArgs', 'typeOptions.customArgs', 'port',
    ]) {
      expect(keys).toContain(k);
    }
  });

  test('framework field options come from detected frameworks', () => {
    const schema = pythonSchema({
      pythons: [], entryPoints: { scripts: [], modules: [] },
      frameworks: [{ name: 'django', source: '...' }, { name: 'celery', source: '...' }],
    });
    const fw = schema.typeSpecific.find(f => f.key === 'typeOptions.framework') as any;
    expect(fw.options.map((o: { value: string }) => o.value)).toEqual(['django', 'celery']);
  });

  test('without detected frameworks the select offers the empty choice', () => {
    const fw = pythonSchema({}).typeSpecific.find(f => f.key === 'typeOptions.framework') as any;
    expect(fw.options).toEqual([{ value: '', label: '(none detected)' }]);
  });

  test('script field options come from detected entry points', () => {
    const schema = pythonSchema({
      pythons: [], entryPoints: { scripts: [{ relativePath: 'main.py' }, { relativePath: 'src/cli.py' }], modules: [] },
      frameworks: [],
    });
    const f = schema.typeSpecific.find(field => field.key === 'typeOptions.scriptPath') as any;
    expect(f.options.map((o: { value: string }) => o.value)).toEqual(['main.py', 'src/cli.py']);
  });

  test('module field options come from detected modules', () => {
    const schema = pythonSchema({
      pythons: [], entryPoints: { scripts: [], modules: [{ dotted: 'pkg.cli' }, { dotted: 'pkg.web' }] },
      frameworks: [],
    });
    const f = schema.typeSpecific.find(field => field.key === 'typeOptions.moduleName') as any;
    expect(f.options.map((o: { value: string }) => o.value)).toEqual(['pkg.cli', 'pkg.web']);
  });

  test('common and advanced fields', () => {
    const schema = pythonSchema({});
    expect(schema.common.map(f => f.key)).toEqual(['name', 'projectPath']);
    expect(schema.advanced.map(f => f.key)).toEqual(['envFiles', 'env', 'programArgs', 'vmArgs', 'dependsOn', 'closeTerminalOnExit']);
  });
});

describe('python form: interpreters and the venv hint', () => {
  test('the runtime select lists the detected interpreters with their versions', () => {
    const f = pythonSchema({ pythons: [{ path: '/opt/py', version: '3.12.1' }, { path: '/usr' }] })
      .typeSpecific.find(x => x.key === 'typeOptions.pythonPath') as any;
    expect(f.options).toEqual([
      { value: '/opt/py', label: '/opt/py — Python 3.12.1' },
      { value: '/usr', label: '/usr' },
    ]);
  });

  test('no interpreters at all: no venv hint (nothing to create one with)', () => {
    expect(pythonSchema({ pythons: [] }).typeSpecific.map(f => f.key)).not.toContain('noVenvHint');
  });

  test('interpreters but no project venv: the Create .venv action', () => {
    const hint = pythonSchema({ pythons: [{ path: '/usr' }] }).typeSpecific.find(f => f.key === 'noVenvHint') as any;
    expect(hint.action.id).toBe('createVenv');
  });

  test.each(['/ws/app/.venv', '/ws/app/venv', 'C:\\ws\\app\\env', '/ws/app/.venv/bin/python3'])('a project venv (%s) hides the hint', (path) => {
    expect(pythonSchema({ pythons: [{ path }] }).typeSpecific.map(f => f.key)).not.toContain('noVenvHint');
  });

  test('readPythons accepts strings and objects only', () => {
    expect(readPythons(['/a', { path: '/b', version: '3.11.0' }, 3, null, {}])).toEqual([{ path: '/a' }, { path: '/b', version: '3.11.0' }]);
    expect(readPythons(undefined)).toEqual([]);
    expect(pythonOption({ path: '/a' })).toEqual({ value: '/a', label: '/a' });
  });
});

describe('python form: framework hints and commands', () => {
  const field = (ctx: Record<string, unknown>, key: string) => pythonSchema(ctx).typeSpecific.find(f => f.key === key) as any;

  test('the install hint names the -m target and posts pipInstall:<package>', () => {
    const hint = field({ frameworks: [{ name: 'fastapi', source: 'x' }] }, 'frameworkImportHint');
    expect(hint.action.id).toBe('pipInstall:uvicorn');
    expect(hint.dependsOn).toEqual({ key: 'typeOptions.launchMode', equals: 'framework' });
    expect(field({ frameworks: [{ name: 'typer', source: 'x' }] }, 'frameworkImportHint')).toBeUndefined();
    expect(field({}, 'frameworkImportHint')).toBeUndefined();
  });

  test('framework commands: the project\'s own apps first, the static table after', () => {
    const opts = field({
      frameworks: [{ name: 'fastapi', source: 'x' }, { name: 'gunicorn', source: 'x' }],
      asgiApps: [{ module: 'main', attr: 'app', ref: 'main:app', framework: 'fastapi' }],
    }, 'typeOptions.frameworkCommand').options as Array<{ value: string }>;
    expect(opts.map(o => o.value)).toEqual([
      'main:app --reload', 'main:app', 'app:main --reload',
      'main:app -b 0.0.0.0:8000', 'main:app -w 4 -b 0.0.0.0:8000', 'app:app -b 0.0.0.0:8000', 'app:app -w 4 -b 0.0.0.0:8000',
    ]);
  });

  test('django with a manage.py offers its subcommands, flask and celery their apps', () => {
    const django = field({ frameworks: [{ name: 'django', source: 'x' }], djangoProject: { managePy: 'manage.py' } }, 'typeOptions.frameworkCommand').options;
    expect(django[0]).toMatchObject({ value: 'manage.py runserver', group: 'django', description: 'detected' });
    expect(django.map((o: { value: string }) => o.value)).toContain('runserver');
    const both = field({
      frameworks: [{ name: 'flask', source: 'x' }, { name: 'celery', source: 'x' }],
      asgiApps: [
        { module: 'web', attr: 'app', ref: 'web:app', framework: 'flask' },
        { module: 'jobs', attr: 'c', ref: 'jobs:c', framework: 'celery' },
      ],
    }, 'typeOptions.frameworkCommand').options.map((o: { value: string }) => o.value);
    expect(both.slice(0, 5)).toEqual(['--app web run', '--app web run --debug', '--app app run', '--app app run --debug', '-A jobs worker --loglevel=info']);
  });

  test('a null djangoProject (what the adapter sends) is no project', () => {
    const opts = field({ frameworks: [{ name: 'django', source: 'x' }], djangoProject: null }, 'typeOptions.frameworkCommand').options;
    expect(opts[0].value).toBe('runserver');
  });

  test('out of scope: no pip-proxy field and no download actions', () => {
    const all = JSON.stringify(pythonSchema({ pythons: [{ path: '/usr' }], frameworks: [{ name: 'django', source: 'x' }] }));
    expect(all).not.toContain('pipProxy');
    expect(all).not.toContain('download');
    expect(all).not.toContain('fresh terminal');
  });
});
