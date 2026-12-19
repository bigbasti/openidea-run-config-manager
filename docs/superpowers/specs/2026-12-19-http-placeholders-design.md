# HTTP request placeholders — design (approved 2026-12-19)

## Intent
HTTP request configurations take `{NAME:DEFAULT}` placeholders in any text field (e.g.
`https://some.domain-{ENV:dev}.company.de`), so one request serves several environments or inputs.
Running such a request first asks for the values.

## Behaviour
- Syntax `{NAME:DEFAULT}`: NAME starts with a letter or `_`, then letters, digits, `_`, `-`, `.`.
  The colon is required (`{NAME:}` = empty default). A `{` right after `$` is not a placeholder
  (`${env:X}` keeps its meaning). DEFAULT runs to the first `}`.
- Every string of `typeOptions` (URL, query rows, headers, body, auth, OAuth, proxy) is substituted
  before curl's arguments are built; the response panel shows the substituted URL.
- Run / Debug of a single request from the tree: when placeholders are used, a web dialog
  (`[[contributes.dialogs]] id = "placeholders"`) lists one row per distinct name (first-seen
  order), value prefilled with the last used value, else the default. Run starts the request with
  the values; Cancel starts nothing.
- Last values are remembered per project and name in plugin storage (not in run.json).
- Starts that cannot ask (IDE Run widget, group runs, dependency chains, restarts, the script
  written for the IDE list) use the remembered values, else the defaults.

## Approaches
1. **Own web dialog (picked)** — like Find Blocking Ports: a key/value list, all fields at once.
2. A chain of `host::input` prompts — no new page, but one modal per placeholder.
3. A mode of the editor dialog — reuses a page but mixes editing with running.

## Non-goals
An escape for a literal `{X:y}`; placeholders in other configuration types.
