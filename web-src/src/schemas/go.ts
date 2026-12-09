// Form of the Go type: `getFormSchema` of the VS Code extension's `src/adapters/go/GoAdapter.ts`,
// copied verbatim except for the out-of-scope parts (the debug prerequisites banner and its
// `goExtensionMissing` context key; the Go runtime help names the IDE\'s Go SDKs), plus the helpers
// the form needs from `probeGosStreaming.ts` (`readGos`, `goOption`).
import type { FormSchema } from '../shared/formSchema';
import { dependsOnField, envFilesField, closeTerminalOnExitField } from './sharedFields';

const VAR_SYNTAX_HINT =
  'Supports `${VAR}` and `${env:VAR}` (environment variables), `${workspaceFolder}`, `${userHome}`, and `${cwd}` / `${projectPath}`. Unresolved variables expand to an empty string at launch.';

export interface GoInstall {
  // Installation root (the directory whose `bin/` holds `go`).
  path: string;
  // Populated by the version probe; absent until it ran.
  version?: string;
}

// Reads the `gos` context value into a typed array, tolerating the raw path-string form and the
// enriched object form. Never throws.
export function readGos(value: unknown): GoInstall[] {
  if (!Array.isArray(value)) return [];
  return value
    .map(v => {
      if (typeof v === 'string') return { path: v };
      if (v && typeof v === 'object' && typeof (v as GoInstall).path === 'string') {
        return v as GoInstall;
      }
      return null;
    })
    .filter((v): v is GoInstall => v !== null);
}

// Builds a { value, label } option for the selectOrCustom runtime dropdown.
export function goOption(g: GoInstall): { value: string; label: string } {
  const label = g.version ? `${g.path} — Go ${g.version}` : g.path;
  return { value: g.path, label };
}

export function goSchema(context: Record<string, unknown>): FormSchema {
  const gos = readGos(context.gos);
  const goOptions = gos.map(goOption);
  const mainPackageOptions = (context.mainPackageOptions as Array<{ value: string; label: string }> | undefined) ?? [];
  const hasMain = mainPackageOptions.length > 0;

  return {
    common: [
      {
        kind: 'text',
        key: 'name',
        label: 'Name',
        required: true,
        placeholder: 'My Go App',
        help: 'Display name shown in the sidebar tree. Purely cosmetic.',
        examples: ['API Server', 'Background Worker', 'CLI Tool'],
      },
      {
        kind: 'folderPath',
        key: 'projectPath',
        label: 'Project path',
        relativeTo: 'workspaceFolder',
        help: 'Path to the Go project root (where go.mod or the main package lives), relative to the workspace folder.',
        examples: ['', 'backend', 'services/api'],
      },
      {
        kind: 'select',
        key: 'typeOptions.launchMode',
        label: 'Launch mode',
        options: [
          { value: 'run',     label: 'Run a package  (go run)' },
          { value: 'test',    label: 'Run tests  (go test)' },
          { value: 'build',   label: 'Build binary  (go build)' },
          { value: 'install', label: 'Install binary  (go install)' },
          { value: 'custom',  label: 'Custom command  (go <args>)' },
        ],
        help: 'How to invoke the `go` tool.\n\n- **run** — compile and run a package in one step (no output binary produced).\n- **test** — run the test suite.\n- **build** — produce a binary; use the Output binary field to control where it lands.\n- **install** — build and install the binary into `$GOPATH/bin`.\n- **custom** — append free-form arguments directly to `go` for advanced use cases (e.g. `go generate ./...`).',
      },
    ],
    typeSpecific: [
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.goPath',
        label: 'Go runtime',
        options: goOptions,
        placeholder: '/usr/local/go',
        help: 'Go installation to use. Auto-detected from the IDE\'s Go SDKs (when the plugin may not read them: `$GOROOT`, `go` on PATH, version managers (gvm, asdf, mise, goenv), and standard install locations).\n\nLeave blank to use `go` on PATH. When set, `$GOROOT` and the install\'s `bin/` directory are prepended to `PATH` at launch.\n\n**Tip:** Download Go from [go.dev/dl](https://go.dev/dl/).',
        examples: ['/usr/local/go', '/opt/homebrew/opt/go/libexec'],
      },
      {
        kind: 'selectOrCustom',
        key: 'typeOptions.packagePath',
        label: 'Package',
        options: hasMain ? mainPackageOptions : [],
        placeholder: './cmd/server',
        help: 'Package path passed to `go run`, `go build`, or `go install`. Examples: `.` (module root), `./cmd/server` (a specific command), `./...` (all packages — mainly for build/install). Leave blank for `.`.',
        examples: ['.', './cmd/server', './cmd/...'],
        dependsOn: { key: 'typeOptions.launchMode', oneOf: ['run', 'build', 'install'] } as any,
      },
      {
        kind: 'text',
        key: 'typeOptions.testArgs',
        label: 'Test args',
        placeholder: './... -run TestFoo -v -count=1',
        help: 'Arguments appended to `go test`. Include package paths and `-run` regex filters here. Examples:\n- `./...` — run all tests\n- `./internal/... -run TestAuth -v` — verbose, filtered to TestAuth\n- `-bench=.` — run benchmarks',
        examples: ['./...', './... -run TestFoo -v', '-bench=. -benchmem'],
        dependsOn: { key: 'typeOptions.launchMode', equals: 'test' },
        inspectable: true,
      },
      {
        kind: 'text',
        key: 'typeOptions.outputPath',
        label: 'Output binary',
        placeholder: './bin/server',
        help: 'Path for the `-o` flag when building. Empty = the default output name from `go build` (typically the module/package name in the current directory).',
        examples: ['./bin/server', './build/app', '/usr/local/bin/mytool'],
        dependsOn: { key: 'typeOptions.launchMode', equals: 'build' },
      },
      {
        kind: 'text',
        key: 'typeOptions.customArgs',
        label: 'Custom args',
        placeholder: 'generate ./...',
        help: 'Arguments appended verbatim to `go`. The full command becomes: `go <customArgs>`.\n\nExamples: `generate ./...`, `vet ./...`, `env GOARCH=arm64 build .`',
        examples: ['generate ./...', 'vet ./...', 'env GOARCH=arm64 build .'],
        dependsOn: { key: 'typeOptions.launchMode', equals: 'custom' },
        inspectable: true,
      },
      {
        kind: 'boolean',
        key: 'typeOptions.race',
        label: 'Enable race detector (-race)',
        inlineLabel: true,
        help: 'Passes `-race` to `go run`, `go test`, or `go build`. The race detector instruments memory accesses and reports data races at runtime. Incurs a modest CPU overhead (~2×) and small memory overhead. **Not supported for `go install` or `custom` mode.**',
        dependsOn: { key: 'typeOptions.launchMode', oneOf: ['run', 'test', 'build'] } as any,
      },
      {
        kind: 'boolean',
        key: 'typeOptions.colorOutput',
        label: 'Colored log output',
        inlineLabel: true,
        help: 'Sets `FORCE_COLOR=1`, `CLICOLOR_FORCE=1`, and `TERM=xterm-256color` so libraries that auto-detect TTY don\'t strip ANSI color codes.',
      },
      {
        kind: 'number',
        key: 'port',
        label: 'Port (optional)',
        min: 1,
        max: 65535,
        help: 'Informational — the app is responsible for binding the port. Used for dependency resolution and can appear in tooltips.',
        examples: ['8080', '3000', '9090'],
        dependsOn: { key: 'typeOptions.launchMode', oneOf: ['run', 'custom'] } as any,
      },
    ],
    advanced: [
      envFilesField(),
      {
        kind: 'kv',
        key: 'env',
        label: 'Environment variables',
        help: 'Merged on top of the inherited environment. Later entries override earlier ones. ' + VAR_SYNTAX_HINT,
        examples: ['GOENV=production', 'PORT=8080', 'DATABASE_URL=${env:DATABASE_URL}'],
      },
      {
        kind: 'text',
        key: 'programArgs',
        label: 'Program args',
        placeholder: '--port 8080 --config config.yaml',
        help: 'Arguments passed to the **program** (not to `go`). For `go run`, these appear after the package path. ' + VAR_SYNTAX_HINT,
        examples: ['--port 8080', '--config ${workspaceFolder}/config.yaml'],
        inspectable: true,
        dependsOn: { key: 'typeOptions.launchMode', oneOf: ['run', 'custom'] } as any,
      },
      {
        kind: 'text',
        key: 'vmArgs',
        label: 'Go tool flags',
        placeholder: '-ldflags "-X main.version=1.0" -tags prod',
        help: 'Extra flags inserted between the `go` subcommand and the package path. Used for build-time customisation:\n- `-ldflags "..."` — linker flags (embed version, strip debug info)\n- `-tags <tag>` — build constraint tags\n- `-trimpath` — remove local path info from binaries\n\n' + VAR_SYNTAX_HINT,
        examples: ['-ldflags "-X main.version=1.0.0 -s -w"', '-tags integration', '-trimpath -ldflags "-s -w"'],
        inspectable: true,
      },
      {
        kind: 'folderPath',
        key: 'typeOptions.buildRoot',
        label: 'Module root',
        relativeTo: 'workspaceFolder',
        help: 'Directory containing `go.mod`. Leave blank when `go.mod` is in the same directory as the project path. Override for monorepos where the module root is above the workspace folder, or when the project path is a subdirectory of the module.',
        examples: ['', 'backend', '..'],
      },
      dependsOnField((context.dependencyOptions as any[] | undefined) ?? []),
      closeTerminalOnExitField(),
    ],
  };
}
