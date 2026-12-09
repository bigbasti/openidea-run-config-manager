// Form of the npm / Node.js type: `getFormSchema` of the VS Code extension's
// `src/adapters/npm/NpmAdapter.ts`, copied verbatim except for the out-of-scope parts (the Node
// download button and the help sentences about it), plus the `readNodes` / `nodeOption` helpers
// of `probeNodesStreaming.ts` that the form needs.
import type { FormField, FormSchema } from '../shared/formSchema';
import { dependsOnField, envFilesField, closeTerminalOnExitField } from './sharedFields';

export interface NodeInfo {
  // Absolute path to the install directory. Contains `bin/node` on
  // POSIX and `node.exe` directly at the root on Windows.
  path: string;
  // Populated by the version probe; absent until it ran.
  version?: string;
}

export type NpmFramework =
  | 'angular' | 'nextjs' | 'nuxt' | 'vite' | 'sveltekit' | 'svelte'
  | 'vue' | 'react' | 'astro' | 'remix' | 'gatsby' | 'storybook'
  | null;

export interface NpmFrameworkInfo {
  name: NpmFramework;
  source: string;
  defaultScript: string;
  defaultPort: number | null;
}

export function readNodes(value: unknown): NodeInfo[] {
  if (!Array.isArray(value)) return [];
  return value.map(v => {
    if (typeof v === 'string') return { path: v };
    if (v && typeof v === 'object' && typeof (v as NodeInfo).path === 'string') {
      return v as NodeInfo;
    }
    return null;
  }).filter((v): v is NodeInfo => v !== null);
}

export function nodeOption(n: NodeInfo): { value: string; label: string } {
  let label = n.path;
  if (n.version) label = `${n.path} — v${n.version}`;
  return { value: n.path, label };
}

// Maps the internal framework key to the user-facing display name.
function frameworkDisplayName(name: NpmFramework): string {
  switch (name) {
    case 'angular':   return 'Angular';
    case 'nextjs':    return 'Next.js';
    case 'nuxt':      return 'Nuxt';
    case 'vite':      return 'Vite';
    case 'sveltekit': return 'SvelteKit';
    case 'svelte':    return 'Svelte';
    case 'vue':       return 'Vue (CLI)';
    case 'react':     return 'Create React App';
    case 'astro':     return 'Astro';
    case 'remix':     return 'Remix';
    case 'gatsby':    return 'Gatsby';
    case 'storybook': return 'Storybook';
    case null:        return '';
  }
}

export function npmSchema(context: Record<string, unknown>): FormSchema {
  const scripts = (context.scripts as string[] | undefined) ?? [];
  const fw = context.npmFramework as NpmFrameworkInfo | undefined;
  const frameworkBadge: FormField | null = fw && fw.name ? {
    kind: 'info',
    key: 'npmFrameworkBadge',
    label: 'Detected framework',
    content: {
      banner: {
        kind: 'muted',
        text: `Detected: ${frameworkDisplayName(fw.name)} (${fw.source})`,
      },
    },
  } : null;
  const scriptField: FormField = scripts.length
    ? {
        kind: 'select',
        key: 'typeOptions.scriptName',
        label: 'Script',
        required: true,
        options: scripts.map(s => ({ value: s, label: s })),
        help: 'Which package.json script to invoke. The dropdown lists every script we detected in your package.json.',
        examples: ['start', 'dev', 'build'],
      }
    : {
        kind: 'text',
        key: 'typeOptions.scriptName',
        label: 'Script',
        required: true,
        placeholder: 'start',
        help: 'Name of the script to run. We did not detect any scripts in package.json — type the name you want to invoke (it will run as "<pm> run <name>").',
        examples: ['start', 'dev', 'serve'],
      };

  return {
    common: [
      {
        kind: 'text',
        key: 'name',
        label: 'Name',
        required: true,
        placeholder: 'My App',
        help: 'Display name shown in the sidebar. Purely cosmetic — pick whatever you like.',
        examples: ['Angular Dev', 'API server', 'Storybook'],
      },
      {
        kind: 'folderPath',
        key: 'projectPath',
        label: 'Project path',
        relativeTo: 'workspaceFolder',
        help: 'Path to your project, relative to the workspace folder. Leave blank if package.json lives at the workspace root.',
        examples: ['', 'web', 'packages/api'],
      },
    ],
    typeSpecific: [
      scriptField,
      ...(frameworkBadge ? [frameworkBadge] : []),
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.nodePath',
        label: 'Node',
        options: readNodes(context.nodes).map(nodeOption),
        placeholder: '/path/to/node-home',
        help:
          '`node` runtime to use for this configuration.\n\n' +
          'Auto-detected from the IDE\'s Node interpreters, `$NODE_HOME` / `$NVM_DIR`, `node` on `PATH`, ' +
          'version managers (`nvm`, `nvm-windows`, `volta`, `asdf`, `fnm`, `n`), and standard ' +
          'install locations. The selected Node\'s `bin` directory is prepended to `PATH` at ' +
          'launch, so `npm` / `yarn` / `pnpm` and any binary they spawn (Node itself ' +
          'included) come from this install.\n\n' +
          'Leave blank to use whatever `node` is on `PATH` when the IDE started.',
        examples: ['/usr/local/lib/node_modules/node-v20', '~/.nvm/versions/node/v20.10.0'],
      },
      {
        kind: 'select',
        key: 'typeOptions.packageManager',
        label: 'Package manager',
        options: [
          { value: 'npm', label: 'npm' },
          { value: 'yarn', label: 'yarn' },
          { value: 'pnpm', label: 'pnpm' },
        ],
        help: 'Which package manager to invoke. We auto-detect from the lockfile (yarn.lock → yarn, pnpm-lock.yaml → pnpm, otherwise npm) — override only if needed.',
        examples: ['npm', 'pnpm'],
      },
      {
        kind: 'number',
        key: 'port',
        label: 'Port (optional)',
        min: 1,
        max: 65535,
        help: 'Informational only in v1 — lets you remember which port the app uses. The script itself is responsible for actually binding to this port.',
        examples: ['4200', '3000', '8080'],
      },
    ],
    advanced: [
      envFilesField(),
      {
        kind: 'kv',
        key: 'env',
        label: 'Environment variables',
        help:
          'Extra environment variables merged on top of the IDE\'s inherited env. Values are strings — do not quote them here, the shell sees them literally.\n\n' +
          'Supports `${VAR}` / `${env:VAR}` / `${workspaceFolder}` / `${cwd}` / `${userHome}`. Unresolved variables expand to empty strings at launch.',
        examples: ['NODE_ENV=development', 'DEBUG=app:*', 'DATA_DIR=${workspaceFolder}/data'],
      },
      {
        kind: 'text',
        key: 'programArgs',
        label: 'Program args',
        placeholder: '--port 5000',
        help:
          'Arguments passed to the script after `--`. Quote values with spaces using double quotes.\n\n' +
          'Supports `${VAR}` / `${env:VAR}` / `${workspaceFolder}` / `${cwd}` / `${userHome}`. Unresolved variables expand to empty strings at launch.',
        examples: ['--port 5000', '--open --host 0.0.0.0', '--config=${workspaceFolder}/cfg'],
        inspectable: true,
      },
      // vmArgs is not rendered: an input that can never take effect just wastes screen space.
      dependsOnField((context.dependencyOptions as any[] | undefined) ?? []),
      closeTerminalOnExitField(),
    ],
  };
}
