// Form of the Custom Command type: `getFormSchema` of the VS Code extension's
// `src/adapters/custom-command/CustomCommandAdapter.ts`, copied verbatim.
import type { FormSchema } from '../shared/formSchema';
import { dependsOnField, envFilesField, closeTerminalOnExitField } from './sharedFields';

const VAR_SYNTAX_HINT =
  'Supports `${VAR}` and `${env:VAR}` (environment variables), `${workspaceFolder}`, `${userHome}`, and `${cwd}` / `${projectPath}`. Unresolved variables expand to an empty string at launch.';

export function customCommandSchema(context: Record<string, unknown>): FormSchema {
  return {
    common: [
      {
        kind: 'text',
        key: 'name',
        label: 'Name',
        required: true,
        placeholder: 'My Script',
        help: 'Display name shown in the sidebar.',
        examples: ['Seed DB', 'Rebuild assets', 'Deploy to staging'],
      },
      {
        kind: 'folderPath',
        key: 'projectPath',
        label: 'Project path',
        relativeTo: 'workspaceFolder',
        help: 'Path to the project the command belongs to. Used as the default working directory if "Working directory" below is blank.',
        examples: ['', 'backend', 'tools/scripts'],
      },
    ],
    typeSpecific: [
      {
        kind: 'textarea',
        key: 'typeOptions.command',
        label: 'Command',
        required: true,
        rows: 3,
        placeholder: './scripts/seed.sh --profile dev',
        help:
          'The command to run. The whole string is passed through a shell, so operators like `&&`, `|`, `>`, globs (`*.txt`), and shell variables (`$FOO`) all work.\n\n' +
          'Use `${workspaceFolder}` / `${env:FOO}` for cross-environment paths.\n\n' +
          VAR_SYNTAX_HINT,
        examples: [
          './scripts/seed.sh --profile dev',
          'docker compose up -d && docker compose logs -f api',
          'node build/gen.js > dist/output.json',
          'pytest tests/ -k "not slow"',
        ],
        inspectable: true,
      },
      {
        kind: 'folderPath',
        key: 'typeOptions.cwd',
        label: 'Working directory (optional)',
        relativeTo: 'workspaceFolder',
        help: 'Where the command runs. Leave blank to use the project path above. ' + VAR_SYNTAX_HINT,
        examples: ['', 'scripts', '${workspaceFolder}/tools'],
      },
      {
        kind: 'select',
        key: 'typeOptions.shell',
        label: 'Shell',
        options: [
          { value: 'default', label: 'Default ($SHELL / COMSPEC)' },
          { value: 'bash', label: 'bash' },
          { value: 'sh', label: 'sh (POSIX)' },
          { value: 'zsh', label: 'zsh' },
          { value: 'pwsh', label: 'PowerShell Core (pwsh)' },
          { value: 'cmd', label: 'cmd.exe' },
        ],
        help:
          'Which shell interprets the command. **Default** picks `$SHELL` on Unix, `COMSPEC` on Windows.\n\n' +
          'Pin to a specific shell when your script relies on shell-specific features.\n\n' +
          'PowerShell scripts on mixed teams: pick `pwsh` to force PowerShell 7+ regardless of the user\'s default.',
      },
      {
        kind: 'boolean',
        key: 'typeOptions.interactive',
        label: 'Interactive (stdin, Ctrl+C)',
        help:
          'When **enabled**, VS Code owns the terminal and your script can read from stdin, receive `Ctrl+C`, display interactive prompts, and redraw (spinners, TUIs). Output prettification (colored log levels, clickable paths) is **disabled** in this mode.\n\n' +
          'Leave **off** for scripts that just print output — they get the prettifier plus output-channel logging.',
      },
      {
        kind: 'boolean',
        key: 'typeOptions.colorOutput',
        label: 'Force colored output',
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
        examples: ['NODE_ENV=production', 'DB_URL=${DB_URL}', 'DEBUG=app:*'],
      },
      dependsOnField((context.dependencyOptions as any[] | undefined) ?? []),
      closeTerminalOnExitField(),
    ],
  };
}
