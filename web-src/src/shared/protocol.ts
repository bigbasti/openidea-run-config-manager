import type { RunConfig } from './types';
import type { FormSchema } from './formSchema';

export type Outbound =
  | { cmd: 'ready' }
  | { cmd: 'save'; config: RunConfig }
  | { cmd: 'cancel' }
  | { cmd: 'pickFolder'; current?: string }
  | { cmd: 'recomputeClasspath'; config: RunConfig }
  | { cmd: 'testVariables'; config: RunConfig }
  // Triggered by the "Load tasks"/"Load goals" action button on the
  // gradle-task / maven-goal forms. Response comes back as a schemaUpdate
  // with the goal/task options populated.
  | { cmd: 'loadTasks'; config: RunConfig }
  // Fired on blur of the projectPath field for adapters whose form
  // declared `validateBuildPath` on that field. Response comes back as
  // a `projectPathValidated` with a warning + optional parent-suggestion.
  | { cmd: 'validateProjectPath'; fieldKey: string; projectPath: string; buildTool: 'maven' | 'gradle' | 'either' }
  // Fired by the Docker form when the user picks a container. The extension
  // runs `docker inspect` and replies with a schemaUpdate whose info-panel
  // content shows image/ports/volumes/etc. Kept generic so future types
  // reusing the info panel can piggyback without a new message.
  | { cmd: 'inspectContainer'; containerId: string }
  // "Refresh containers" action on the Docker form — runs `docker ps -a`
  // and replies with a schemaUpdate whose dropdown reflects the latest.
  | { cmd: 'refreshContainers' }
  // Re-run port detection for the current config. The webview fires this
  // after the user edits a field that changes which file we read
  // (Spring Boot / Quarkus: profiles). The extension reads the relevant
  // application-*.properties/yml and replies with a configPatch that
  // sets the top-level `port` when found.
  | { cmd: 'detectPort'; config: RunConfig }
  // Python: create a .venv under the project path using the chosen
  // interpreter. Extension spawns `<py> -m venv .venv` in a fresh
  // terminal so the user can watch the output, then re-fires streaming
  // detection so the new venv appears in the runtime dropdown.
  | { cmd: 'createVenv'; pythonPath: string; projectPath: string }
  // Python: install a single PyPI package into the chosen interpreter.
  // Spawns `<py> -m pip install <package>` in a fresh terminal. Used
  // by the missing-module hint and by the framework-import advisory's
  // [Install <pkg>] button.
  | { cmd: 'pipInstall'; pythonPath: string; package: string }
  // Run an http-request config without saving it first — sent by the
  // form's "Execute" button. The extension performs the request with
  // the current (possibly invalid) form values; output goes to the
  // usual sink. Useful for "test this curl-style call before I commit
  // the config to disk".
  | { cmd: 'executeUnsaved'; config: RunConfig }
  // Build a curl command for an http-request config without saving. The
  // `target` discriminates between the actual HTTP call ('request') and
  // a token-acquisition call ('token'). The extension replies with a
  // `curlResult` message carrying the formatted curl string.
  | { cmd: 'copyCurl'; config: RunConfig; target: 'request' | 'token' }
  // File picker scoped for .env files. Reply comes back as `envFilePicked`
  // with the workspace-relative path so the form's envFiles list can be
  // appended to.
  | { cmd: 'pickEnvFile' }
  // Loads (or reloads) the listed .env files and reports per-file status
  // + parsed variables. Fired on init/edit/add/remove so the form pills
  // always reflect the current files-on-disk.
  | { cmd: 'loadEnvFiles'; paths: string[] };

// Field keys whose detection is still in flight (spinner rendered in-place).
export type PendingFields = string[];

export type Inbound =
  | {
      cmd: 'init';
      mode: 'create' | 'edit';
      config: Partial<RunConfig>;
      schema: FormSchema;
      pending?: PendingFields;
      // Absolute fs path of the workspace folder this config lives in.
      // Consumed by the preview so it can compute the real cwd (which uses
      // buildRoot when set) and the Gradle `:module:task` prefix for Spring
      // Boot / Java / Quarkus configs anchored at a submodule.
      workspaceFolderPath?: string;
    }
  | { cmd: 'schemaUpdate'; schema: FormSchema; pending?: PendingFields }
  | {
      cmd: 'configPatch';
      patch: Partial<RunConfig>;
      // When true, values in `patch` overwrite existing values instead of
      // only filling blanks. Used by the port re-detect flow on profile
      // changes, where the new value IS authoritative for the current
      // profile. Defaults to false (blanks-only) for streaming detection
      // that shouldn't clobber user edits.
      force?: boolean;
    }
  | { cmd: 'folderPicked'; path: string }
  | { cmd: 'classpathComputed'; classpath: string }
  | {
      cmd: 'variablesTested';
      unresolved: string[];
      // Small snapshot of what was available during resolution so users can see
      // what the builtins point to (helps diagnose wrong-workspace bugs).
      builtins: { workspaceFolder: string; userHome: string; cwd: string };
    }
  | {
      cmd: 'projectPathValidated';
      fieldKey: string;
      ok: boolean;
      // When !ok, a short reason the widget renders below the input.
      reason?: string;
      // When !ok and a parent folder would work, a relative-to-workspace
      // path the widget offers as a "Use <path>" button.
      suggestion?: string;
    }
  // Field-scoped validation errors, posted on Save or Fix-open. Each entry
  // targets a specific form field by its dotted key (e.g.
  // "typeOptions.mainClass"). The webview renders a red border + the
  // message under the field. An empty array clears all field errors.
  | { cmd: 'fieldErrors'; errors: Array<{ fieldKey: string; message: string }> }
  // Reply to `pickEnvFile`. Path is workspace-relative when the picked
  // file lives under the workspace folder, absolute otherwise.
  | { cmd: 'envFilePicked'; path: string }
  // Reply to `loadEnvFiles`. Per-file status with variables so the UI can
  // render orange "missing" rows and feed the eye-icon dialog.
  | {
      cmd: 'envFilesLoaded';
      files: Array<{
        path: string;
        loaded: boolean;
        // Number of vars parsed; convenience for the file pill so the
        // webview doesn't have to count.
        count: number;
        // Map of vars when loaded. Sent so the eye-icon dialog can render
        // without an extra round-trip per click.
        variables: Record<string, string>;
        error?: 'missing' | 'parse-error' | 'read-error';
        errorDetail?: string;
      }>;
    }
  | { cmd: 'error'; message: string }
  // Reply to a `copyCurl` request — carries the formatted curl command
  // string so the webview can write it to the clipboard.
  | { cmd: 'curlResult'; curl: string };
