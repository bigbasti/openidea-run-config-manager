# Run Configuration Manager for OpenIDEA

Start, stop and debug all the parts of your project from one place. The plugin keeps your run
configurations (backend, frontend, database container, scripts) in a tree, starts them in the right
order and shows what is running. It can also watch a Java app's memory and CPU, and find the process
that is blocking a port.

<img src="docs/images/tree.png" alt="The Run Configurations tool window with groups, running configurations and the context menu" width="360">

## What it does

- **One tree for everything.** Put configurations into folders, drag them around, and run, debug,
  stop or restart them with one click. Running ones are marked green; a starting one shows a spinner.
- **Set up in seconds.** *Auto-create* scans your project and suggests configurations for the apps
  it finds. A form for each type fills in what it can detect: scripts, main classes, Spring
  profiles, installed JDKs, Node or Python versions.
- **Start things in order.** A configuration can depend on others (for example a database before
  the API); they are started first. A whole folder can be started one by one or all at once.
- **Debug.** Start a configuration in debug mode from the tree.
- **Watch a Java app.** *Run with Monitoring* shows heap, CPU, threads, garbage collection and the
  biggest classes while the app runs, and saves heap or thread dumps.
- **See the HTTP traffic of a Spring Boot app.** *Run with Network Monitor* lists every request the
  app serves and every call it makes to other services, with headers, bodies and timing, like the
  Network tab of a browser. Copy a request as cURL or export everything as a HAR file.
- **Fix "port already in use".** Before a start the plugin checks the configuration's ports and
  offers to stop the process holding one. *Find Blocking Ports* lists every listening port with its
  process.
- **OpenIDEA's own configurations too.** Configurations saved in OpenIDEA (`.openidea/run.toml`)
  are listed in an *OpenIDEA Run Configs* group, where you can run, debug, restart and stop them.
  The eye button in the toolbar hides or shows this group.
- **Shared with VS Code.** Configurations live in `.vscode/run.json`, the same file the
  [VS Code extension](https://github.com/bigbasti/run-config-manager) uses, so a team can mix both
  editors and commit the file.

## Supported languages and frameworks

| | |
| --- | --- |
| **Java** | Spring Boot, Quarkus, Tomcat, plain Java (main class), Maven goals, Gradle tasks |
| **JavaScript / TypeScript** | npm, yarn and pnpm scripts (React, Angular, Vue, Vite, Next.js, Svelte, Node) |
| **Python** | Scripts and modules, with virtual environments |
| **Go** | `go run` and `go test` |
| **Other** | Docker containers, HTTP requests (with a response viewer), any shell command |

Works on macOS, Linux and Windows. Monitoring is available for the Java types, the network monitor
for Spring Boot.

## Screenshots

**Editing a configuration**: one form per type, with detected values to choose from.

![The editor form of a Spring Boot configuration](docs/images/editor.png)

**Find Blocking Ports**: green ports belong to running configurations, red ones block a
configuration that is not running.

![The Find Blocking Ports dialog](docs/images/ports.png)

**Monitor**: live heap, CPU, threads and GC of a Java app started with *Run with Monitoring*.

![The Monitor tool window showing a Spring Boot app](docs/images/monitor.png)

**Network**: the requests of a Spring Boot app started with *Run with Network Monitor*; calls it
makes are indented under the request that made them.

![The Network tool window showing requests and the details of one](docs/images/network.png)

## Getting started

1. Install the plugin: **Settings › Plugins › Available**, search for *Run Configuration Manager*.
   Or download the `.oiplugin` file from the
   [Releases](https://github.com/bigbasti/openidea-run-config-manager/releases) page and use
   **Install Plugin from Disk…**.
2. Open the **Run Configurations** tool window on the right.
3. Click the sparkle button (*Auto-create*) to add configurations for your project, or **+** to
   create one yourself.
4. Press ▷ on a row to run it. Right-click for Debug, Run with Monitoring and more.

## Good to know

- **Debugging Java, Python and Go:** the app starts waiting for a debugger on its debug port (5005
  for Java by default). Attach with **Run › Attach to Process** or a remote debug configuration.
  JavaScript debugging attaches automatically.
- **OpenIDEA Run Configs:** these run in OpenIDEA's Run tool window, and their status shows there,
  not in the tree. Restart runs the configuration again, and OpenIDEA offers to stop the running
  one first. Stop uses OpenIDEA's Stop: it stops the only run, or lets you pick one when several
  are running. Plugins can't stop another plugin's or the IDE's runs directly.
- OpenIDEA's own Run button picks up new and changed configurations by itself (OpenIDEA 0.1.61
  or newer); there is no need for **Reload Run Configurations** any more.

## Permissions

OpenIDEA asks you to allow these when you install the plugin:

| Permission | Why |
| --- | --- |
| Read the project (`project.read`) | Reads `.vscode/run.json` and OpenIDEA's `.openidea/run.toml`, and recognises your project types. |
| Write project files (`project.write`) | Saves your configurations to `.vscode/run.json`. Nothing else is written. |
| Events, storage | Keeps the tree up to date and remembers folders you collapsed. |
| Run `sh` / `powershell` (optional) | Starts your configurations, detects installed tools and lists listening ports. It stops a process only after you confirm. Without it nothing can be started. |
| Run output, build info (optional) | Shows run status and lists installed JDKs, Maven and Gradle. |
| Clipboard (optional) | Network monitor: Copy as cURL, copy a URL or a body. |
| Run IDE commands (`ide.commands`, optional) | Runs, debugs and stops OpenIDEA's own run configurations from the tree. Without it they are listed but can't be started from here. |

Java monitoring opens a JMX port bound to `127.0.0.1`, so it can't be reached from other machines.
The network monitor's receiver also listens on `127.0.0.1` only, and passwords, tokens and cookies
in headers and query strings are masked before they leave your app.

## More

- [Technical details](docs/DETAILS.md): every feature in depth, how runs are started, limitations,
  where secrets are stored, building from source.
- Found a bug or missing a feature? [Open an issue](https://github.com/bigbasti/openidea-run-config-manager/issues).

License: [MIT](LICENSE)
