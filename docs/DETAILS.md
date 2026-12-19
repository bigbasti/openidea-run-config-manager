# Run Configuration Manager — technical details

The reference for this plugin (see the [README](../README.md) for an overview). It is a port of the
VS Code extension "Run Configuration Manager" to the OpenIDEA IDE, written in Rust and
compiled to a `wasm32-wasip2` plugin. Plugin id: `bigbasti.run-config-manager`.

## Features

- A **Run Configurations** tool window (right stripe) with a tree of your configurations: groups
  (folders, nested), state per row (running, starting, failed, stopped), Run / Debug / Stop / Restart,
  grouping through the context menu and **drag and drop** (see below), a title toolbar (Add,
  Auto-create, Stop All, Refresh, Open run.json, Find Blocking Ports) and quick build actions (clean / build / test) for
  Maven, Gradle and npm projects.
- **Debug** (see [Debugging](#debugging)) for npm, Spring Boot, Java, Quarkus, Tomcat, Python and Go
  configurations, on a row, through a dependency chain (the configuration itself is debugged, its
  dependencies run) and for a whole folder (Debug All Sequentially / in Parallel).
- A form-based **editor dialog** per type, with detection of what the project offers (scripts, main
  classes, profiles, installed JDKs / Node / Python / Go / Tomcat, ...), validation and a command preview.
- **Dependencies** between configurations ("Depends on"), started first, each awaited until its
  run has started (as in VS Code: ports are not probed and ready patterns are not waited for), then
  its optional delay; groups run sequentially or in parallel. A chain that is still starting
  survives a plugin reload; Stop on its root (or Stop All) cancels it, and its queued rows have a
  Stop action.
- **Run with Monitoring** (see [Monitoring](#monitoring)) for Spring Boot, Java, Quarkus and Tomcat:
  heap, CPU, threads, GC, the class histogram, heap and thread dumps and Spring Boot actuator data in
  a Monitor tool window, and the live heap / CPU on the row.
- **Find Blocking Ports** (see [Blocking ports](#blocking-ports)): lists every listening TCP port
  with its process, marks the ports of your configurations and kills the process holding one; a
  Run / Debug from the tree first checks the configuration's ports.
- **Auto-create from project**: scans a folder and its direct sub-folders for modules the adapters
  recognise and offers them in a multi-select list (see below).
- Environment from `env`, `.env`-style files (`envFiles`) and `${...}` variables.
- Everything lives in `.vscode/run.json`, shared with the VS Code extension.

### Supported types

Spring Boot, Quarkus, Java (main class / Maven / Gradle), Tomcat, npm / yarn / pnpm, Maven goal,
Gradle task, Python, Go, Docker (existing container), HTTP request, Custom command. Platforms:
macOS, Linux, Windows.

### Drag and drop

As in the VS Code view: drag a configuration onto another configuration to put it right before
that one (it joins that configuration's folder), onto a folder to move it into the folder (last),
or onto a type bucket or the empty space below the rows to move it to the top level. Drag a folder
onto another folder to nest it (with its sub-folders and configurations), or anywhere else to move
it to the top level; a folder cannot be dropped into itself or one of its sub-folders, nor onto a
folder that already has one of the same name. The order is the order of `configurations` in
run.json. Escape or a drop outside the tree cancels the drag.

### Debugging

The Debug button of a row (and Debug in its menu) works per type as follows:

| Type | Debug button of the tree | The IDE's own Debug action (Run widget, Run/Debug list) |
| --- | --- | --- |
| npm | The JavaScript debugger (js-debug) starts the script and attaches to every Node process it starts, as VS Code's `pwa-node` launch did. | The same. |
| Spring Boot, Java, Quarkus, Tomcat | The application JVM starts with JDWP listening on `127.0.0.1:<Debug port>` (default 5005, Tomcat 8000), not suspended; a notification names the port. Breakpoints only become active once a debugger attaches: use **Run › Attach to Process** and pick the JVM (or a **Remote JVM Debug** configuration on that port). The agent reaches the application JVM only, as in VS Code: `-Dspring-boot.run.jvmArguments` (Maven), an init script for `bootRun` / every `JavaExec` task (Gradle), `MAVEN_OPTS` for `exec:java`, the `java` command line (java-main), `CATALINA_OPTS` (Tomcat), `-Ddebug=<port>` (Quarkus dev mode). | Not available (see Known limitations). |
| Python | Runs under `debugpy --listen 127.0.0.1:5678` (debugpy must be installed in the interpreter); attach a Python remote debug configuration. | Runs the configuration and attaches to its first Python process. |
| Go (`run`) | Runs under `dlv debug --headless --listen 127.0.0.1:2345` (Delve on the PATH or in `~/go/bin`); attach a Go Remote configuration. | Runs the configuration and attaches Delve to the binary `go` builds (`run` and `test`). |

The other types (Maven goal, Gradle task, custom command, Docker, HTTP request) have no Debug, as in
VS Code. A debug run shows a green debug glyph and "Debug" in the tree, and Restart debugs it again.
The debug variant lives in the same launch script: it runs when the script gets the argument
`--rcm-debug`.

### Monitoring

**Run with Monitoring** and **Debug with Monitoring** (right-click a Spring Boot, Java, Quarkus or
Tomcat configuration) start the configuration with JMX on a free port
(`-Dcom.sun.management.jmxremote.*`, unauthenticated, as VisualVM uses it). The JMX registry and RMI
server are bound to `127.0.0.1` (`jmxremote.host`), so they can't be reached from another machine; the
only other listener the JDK opens is its own local connector, which drops connections from other
hosts (see `src/launch/jmx_bind_tests.rs`). The flags reach the application
JVM only, the same way the debug agent does: `-Dspring-boot.run.jvmArguments` (Maven), a Gradle init
script, `MAVEN_OPTS` for `exec:java`, the `java` command line, `-Djvm.args` (Quarkus dev mode) or
`CATALINA_OPTS` (Tomcat; a Tomcat configuration with its own **JMX port** is monitored on that one, which is bound to
`127.0.0.1` the same way).
With dependencies, only the configuration itself is monitored.

The plugin then runs the monitor agent of the VS Code extension (`rcm-monitor.jar`, Java 11+, source
in `monitor-agent/`) with the configuration's JDK (else `JAVA_HOME`, else `java` on the `PATH`). It
reads JMX and the Spring Boot actuator, if there is one, every second. The agent is started again
every few seconds until the JVM answers, so a long Gradle or Quarkus build before the start is fine.

The **Monitor** tool window (bottom) shows the VS Code Monitor view of the run: memory, threads (with
thread dumps), JVM internals, the application tab (actuator health, HTTP statistics, loggers whose
level can be changed) and the class histogram. It also has **Save Heap Dump**, which asks for a
`.hprof` file. With several monitored runs a chooser picks one. The window comes up when a monitored
run starts; **Open Monitor View** on a running row brings it back. The row shows the live heap and
CPU (`256 MB  12.5%`). Restart monitors again. When the run ends, the agent stops.

### HTTP response panel

**Show response in** of an HTTP request (`typeOptions.responseSink`, as in VS Code) adds, with
**Run window + response panel** (`panel`), the **HTTP Response** tool window (bottom) to the raw
output in the Run tool window: method and URL, status, time, size, headers and the body — JSON as a
collapsible tree, anything else as text — with **Copy body** and **Open in editor**, and a chooser
of the project's last 20 responses. The plugin keeps the run's output from its `run-output` events
(so it needs the **Run output** permission; without it a notification says so) up to 4 MiB, and
when curl ends takes the final answer from it: redirects followed with `-L`, `100 Continue` and a
proxy's `CONNECT` answer come first and are skipped. When curl gets no answer, its error shows. The
time is measured by the plugin from the start to curl's end, so it includes curl's own start.

### HTTP request proxy

HTTP requests run with `curl`. **Proxy** (in the editor's advanced section, `typeOptions.proxyMode`)
decides how: **System** (the default, and what configurations without the field get) leaves it to
curl, which uses `http_proxy` / `https_proxy` / `ALL_PROXY` / `NO_PROXY` from the IDE's environment
and `~/.curlrc`; **No proxy** connects directly to every host (`--noproxy '*'`, which wins over
both), the fix when a local or internal host answers 502 / 503 through a proxy; **Custom** sends the
request through `proxyUrl` (`--proxy`; in a run it goes to the private curl config file, since it
may hold credentials) except for the hosts of `proxyBypass` (`--noproxy`). The OAuth token request
uses the same setting. The VS Code extension sends requests from Node and ignores these fields.

### Network monitor

**Run with Network Monitor** and **Debug with Network Monitor** (right-click a Spring Boot
configuration) start it with the network agent of the VS Code extension (`rcm-network-agent.jar`,
Java 8+, source in `network-agent/`) in the application JVM:
`-javaagent:<jar>=port=<port>,id=<configuration id>,mask=1`. It takes the same way as the debug
agent: `-Dspring-boot.run.jvmArguments` (Maven; quoted for Plexus when the jar's path has a space),
the `bootRun` init script (Gradle) or the `java` command line, never `MAVEN_OPTS` or
`JAVA_TOOL_OPTIONS`. It is never combined with JMX monitoring, and with dependencies only the
configuration itself gets it. Restart keeps it.

The agent records what the app serves (servlet javax / jakarta, WebFlux) and the calls it makes
(RestTemplate / RestClient, WebClient, Apache HttpClient 4 / 5, OkHttp, the JDK HttpClient,
HttpURLConnection): method, URL, headers, text bodies up to 256 KiB, status, timing and the
configured timeouts, plus the Spring network settings. Secrets in headers, query strings and forms
are masked in the agent (`mask=1`, always on; JSON bodies are not redacted).

The agent sends its records to a loopback port. VS Code listens there itself; a plugin cannot, so
the plugin starts a small relay (`rcm-net-relay.jar`, source in `net-relay/`) with the
configuration's JDK. It listens on `127.0.0.1:<port>` and passes each line to the plugin, which
binds the connection whose `hello` names the configuration and closes any other. The plugin keeps
the newest 1000 exchanges and 32 MiB of body text per run (older bodies lose their text first).
The agent reconnects by itself, so a relay that died, or a plugin reload, costs no data beyond the
agent's queue.

The **Network** tool window (bottom) shows the VS Code panel: the request list with filters, sort
and a waterfall, the details (headers, payload, response, timing, timeouts), the Spring network
configuration, Pause, Clear, **Export HAR** (written through `sh` / PowerShell to the file you pick),
**Copy as cURL** and **Open in editor** (a read-only tab). The row shows `⇅ N req, M err`.

### Blocking ports

**Find Blocking Ports** (the plug button of the title toolbar, or Find Action › "Run Configurations:
Find Blocking Ports") opens a dialog with every listening TCP port: port, address, PID, process and
protocol. Ports that belong to a configuration come first, green while that configuration runs and
red when something else holds its port. The list can be filtered and sorted; **Kill** asks first,
then ends the process (SIGTERM; `taskkill /F` on Windows) and lists again.

A configuration's ports are the ones you declared, as in VS Code: the optional **Port** field,
`--port` (npm), `--server.port` / `-Dserver.port` / `SERVER_PORT` (Spring Boot), `-Dquarkus.http.port`
(Quarkus), Tomcat's HTTP port and the debug ports. Framework defaults (8080, 3000, ...) are not
guessed for this list: a wrong guess would mark an unrelated process as yours.

**Before a Run or Debug from the tree**, the plugin also checks the ports the configuration will
bind: the declared ones plus the port the project files set (Spring Boot and Quarkus
`application.*`, the npm script / framework). When one is already listening (typically a leftover
instance), you choose: **Stop it and start**, **Start anyway**, or dismiss to cancel. Unlike VS Code
there is no "Reattach": OpenIDEA owns every run and cannot adopt a process it did not start. Group
runs, dependency chains and restarts are not checked, and a failed scan never blocks a start.

The scan uses `lsof -iTCP -sTCP:LISTEN -nP` (macOS), `ss -tlnp` or `netstat -tlnp` (Linux) and
`netstat -ano` with `tasklist` (Windows) through the `process:sh` / `process:powershell` permission.
Processes of other users show without a PID unless the IDE runs with the rights to see them.

### Auto-create

Command **Run Configurations: Auto-Create from Project** (also the sparkle button of the tool
window). It asks for a folder inside the project, scans that folder and its direct child folders
(hidden folders and `node_modules`, `target`, `build`, `out`, `dist`, `bin`, `.gradle` skipped) inside a
progress task, and lists what it found; only the entries you tick are written. A folder is claimed
by the first matching type: Spring Boot, Quarkus, Tomcat (only when a built WAR or exploded app
exists), Java, npm. Folders that already have a configuration of the same type and path are skipped; a recognised
project whose configuration still needs something (a Java project without a main class, a Tomcat
project without an installation) is offered too, marked "(incomplete: ...)" in the list; the picker
cannot preselect, so tick only what you want. Open an incomplete configuration with Edit to
complete it: Run refuses it with the missing field until then. New configurations are named like the
VS Code extension does (`<Folder> API`, `Quarkus`, `Tomcat`, `Java`, `Web`). Without the process
capability the child folders come from the project index (folders holding a package.json, pom.xml or
Gradle build file).
The scan never runs while the tree is listed; it stops starting new folders after 45 s, after 150
folders or when cancelled, and says so.

## Capabilities

Required:

| Capability | Why |
| --- | --- |
| `project.read` | Reads `.vscode/run.json` and detects project types (package.json, pom.xml, build files, ...). |
| `project.write` | Saves your configurations to `.vscode/run.json`. |
| `events` | Reacts to file changes and run start/exit/output to keep the tree live. |
| `storage` | Remembers per-project UI state (collapsed groups), run records and the text of env files outside the project (see [Secrets](#secrets)). |

Optional (the plugin works with reduced detection when denied):

| Capability | Why |
| --- | --- |
| `process:sh` / `process:powershell` | Runs your configurations and probes installed tools (macOS/Linux resp. Windows). Without it nothing can be started from the tree. |
| `run.output` | Shows run output in the tree and detects readiness / failure patterns. |
| `build.read` | Lists installed JDKs, Maven and Gradle for the editor. |
| `clipboard` | Network monitor: Copy as cURL, Copy URL, copy a body. |

There is no `ide.commands`: running the IDE's "Reload Run Configurations" action from the plugin
deadlocks the host. Instead, whenever run.json changes (the plugin's own save, an edit by hand, a
checkout), the plugin asks the IDE to list its configurations again with
`run.refresh-configurations` (API 1.24, OpenIDEA 0.1.61), which is asynchronous and needs no
capability.

## Shared-file compatibility (`.vscode/run.json`)

- The file format is the one of the VS Code extension, so both can edit the same file.
- Saving round-trips the file: the `version` field is preserved (a new file gets the current one),
  unknown top-level keys and unknown keys inside a configuration are kept, and only the keys the
  port edits are replaced. Entries that fail validation are shown as invalid rows and left
  untouched until you repair them.
- A file with a syntax error is never overwritten; the tree shows the last good state.
- External edits to the file are picked up and the tree updates.

## Re-attaching runs after a plugin reload

Every launch script writes a small pid file into the plugin's data folder right before the program
starts (`launch-<hash>-<id>_pid`): the process id, the process start time and a random value of
that launch. After the plugin was reloaded, and whenever the Run Configurations window opens, the
plugin checks each detached run in the background (one short shell call per project):

- The process still runs with the same start time (a reused process id has another one): the row
  turns green with **Reattached**. Stop ends the process group (TERM, then KILL after 5 s; Windows
  `taskkill /T`, then `/F`), and Restart stops it and starts it again. The plugin checks such runs
  every 10 s with one quick shell call and clears the row once two checks in a row miss the process
  (its exit code is not known, so it never shows as failed). The run's output stays in its Run tool window tab; the plugin no longer reads it.
- Docker: if the container still runs the row is simply green and Stop runs `docker stop`;
  otherwise the row is cleared. (Stop on a Docker run OpenIDEA still knows also runs `docker stop`
  itself: on Windows OpenIDEA ends a run with a forced `taskkill /F`, which skips the launch
  script's own `docker stop`.)
- The process is gone, or the pid file belongs to a later launch: the row is cleared.

Limits: runs started before this version have no pid file and stay detached (Docker runs are still
re-attached). A system without `ps` (Unix) records no start time, so its runs stay detached. When
OpenIDEA still knows the run (after a crash restart), Stop goes through OpenIDEA as usual. A run
that survived a plugin crash may show "May be detached" until it ends; Stop still works. The
start time is read in the C locale and UTC, so a run's own `TZ`/`LANG` does not matter; on Linux it
is derived from the boot time, so after a suspend or a clock step it can shift and a live run may
not be re-attached (it is cleared instead). On Windows a console program usually ignores
`taskkill /T` without `/F`, so Stop normally ends in the forced kill after 5 s, and an on-exit step
(`finally`) of the launch script may not run. The Windows variant is covered by tests only; it has
not been checked on a real Windows machine yet.

## Known limitations

- The IDE re-lists the configurations shortly after run.json changes. A configuration started in
  that moment (before the IDE listed it) gets a hint: start it again in a moment, or press
  **Run in Terminal** to run it in a Terminal tab now.
- A plugin reload (an update, disable/enable, or the disable that follows repeated crashes) makes
  OpenIDEA forget the plugin's runs, so they show as detached first. The plugin then re-attaches
  them (see [Re-attaching runs](#re-attaching-runs-after-a-plugin-reload) above). Runs it cannot
  re-attach stay detached: stop them with the Run tool window's Stop button, then **Forget** them.
  A single crash restart keeps the runs: a run that survived a plugin crash may show "May be
  detached" until it ends; Stop still works.
- Env files outside the project are read when the configuration starts; HTTP request assert scripts
  are not run (a notice says so).
- Debugging: OpenIDEA 0.1.59 attaches no debugger to a run a plugin starts, except js-debug for a
  `javascript` launch debugger (npm). It refuses `attach-child` for plugin-started debug runs, and
  its Java debugger only launches the IDE's own Java configurations, while an `attach-child` run
  started from the IDE gives the launch script no sign that it is debugged. That is why the tree's
  Debug of the JVM types, Python and Go listens for you to attach, and why the IDE's own Debug
  action is not offered for the JVM types. Debugging `go test` from the tree is not supported (the
  IDE's Debug attaches to it).
- Windows: environment values are not escaped for MSVCRT argument parsing, and `${env:ProgramFiles(x86)}`
  stays literal. Windows behaviour is verified by tests, a check on a real Windows machine is pending.
- Maven goal / Gradle task and Java runs pick a JDK `PATH` prefix slightly differently from the VS
  Code extension.

## Secrets

What a configuration holds in clear text (resolved `env` values, the contents of its env files,
HTTP basic / bearer / API key / OAuth credentials) ends up in these places, all on your machine:

- **Launch scripts** in the plugin's data folder (`launch-<hash>-<id>.sh|.ps1` and helper files
  next to them). OpenIDEA creates that folder for the user only (mode 0700, an owner-only ACL on
  Windows). The scripts are rewritten whenever OpenIDEA lists the configurations. The files of a
  configuration that is deleted (or whose id changes) are emptied the next time run.json is saved
  or the configurations are listed; the plugin cannot delete files, so empty files may remain.
- **Plugin storage** keeps the text of env files outside the project (read when a run starts, so
  the scripts written while OpenIDEA lists configurations have their values). Entries no
  configuration refers to any more are removed when run.json is saved.
- **HTTP requests**: headers, credentials, the OAuth client id and secret, a custom proxy URL, and a
  URL with an API key in its query are not curl arguments (which other local users could read from the process
  list). The helper script writes them to a curl config file next to itself, readable by you only
  (`umask 077`; on Windows inside the owner-only data folder), passes it with `curl -K` and
  removes it when curl ends. A request body is still an argument of curl. The "copy as curl"
  preview shows the full command (variables stay `${VAR}` references).

Nothing of this is written to the plugin log. Uninstalling the plugin removes its data folder.

## Out of scope

Monitoring of npm runs (its Node agent reports to a TCP server in the extension, which a plugin
cannot open), MCP, the JDK / Maven / Gradle / Node / Tomcat download dialogs and
the build-tool proxy settings panel are not ported.

## Development

Requirements: Rust with the `wasm32-wasip2` target and the `openidea-plugin` CLI
(`cargo install --locked --git https://github.com/l0ng-ai/openidea --tag v0.1.59 ide-host --bin openidea-plugin`).

- Test: `cargo test`
- Build: `./build.sh` (builds `web-src/` with pnpm if present, then `openidea-plugin build`; ends with `ok`)
- Link into the IDE through a stage directory. OpenIDEA reloads a linked plugin whenever anything in
  the linked folder changes, and a reload drops the plugin's run operations (runs it started can then
  no longer be stopped from the tree). Link a staged copy of the package instead of the worktree:
  - Once: `openidea-plugin unlink <worktree>`, then `scripts/stage.sh`, then
    `openidea-plugin link ~/.rcm-openidea-dev/bigbasti.run-config-manager`, and allow the plugin in
    Settings > Plugins.
  - When the IDE should pick up a new build: run `scripts/stage.sh` (it runs `./build.sh`, copies only
    the package files — `plugin.toml`, `dist/plugin.wasm`, `web/`, `icons/`, `icon.svg`, `LICENSE`,
    `README.md` — to `<stage>.tmp`, then swaps them into the stage directory in one step), then
    reload the plugin from disk (Settings > Plugins).
  - `RCM_STAGE_DIR` overrides the stage directory (default
    `$HOME/.rcm-openidea-dev/bigbasti.run-config-manager`). It must be missing, empty, or an earlier
    stage of this plugin, and may neither contain the worktree nor lie inside it; anything else is
    refused before anything is built or deleted.

`web/` and `dist/` are build output and git-ignored. `openidea-plugin check` needs `web/tree.html` and
`web/editor.html` to exist because the manifest references them.

## Packaging

`scripts/package.sh` runs `./build.sh` and packs an **unsigned** package with
`openidea-plugin pack` into `dist-pkg/bigbasti.run-config-manager-<version>.oiplugin` (git-ignored),
then validates it with `openidea-plugin check`. Install it from **Settings > Plugins > gear >
Install Plugin from Package File...**. Signing and publishing are separate steps
(`openidea-plugin keygen`, `pack --key ... --publisher ...`).
