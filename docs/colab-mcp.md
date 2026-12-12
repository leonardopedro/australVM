# Colab MCP — local proxy (`googlecolab/colab-mcp`)

Tooling note for the Google Colab **local proxy** MCP server registered
in this checkout, alongside the other external-tool notes in `docs/`
(e.g. [lean4mm0.md](lean4mm0.md), [pkg-termux-avm.md](pkg-termux-avm.md)).
This replaces the earlier registration of Google's *remote* endpoint
(`https://colaboratory.googleapis.com/mcp`); that endpoint is noted at
the bottom, but it is no longer what the configs launch.

The proxy is Google's open-source server
<https://github.com/googlecolab/colab-mcp> (Apache-2.0): it bridges a
local agent to a Colab notebook session **open in your browser**, over a
local WebSocket. Your agent runs here; the code runs in Colab's cloud
runtime, in the tab's session.

## Registration

Both files register a local stdio server named `colab-mcp`:

- `.agents/mcp.json` — the file **Freebuff loads it from**. Freebuff
  reads `mcp.json` from `<cwd>/.agents/` (then `../.agents`, then
  `~/.agents`), so this is the copy that actually takes effect in this
  client. Trust the repo's `.agents/` files on first launch
  (`--trust-agents` loads them without asking, e.g. in CI).
- `.mcp.json` — the same entry for other MCP clients (Claude Code,
  Gemini CLI, Windsurf, …).

```json
{
  "mcpServers": {
    "colab-mcp": {
      "type": "stdio",
      "command": "uvx",
      "args": ["git+https://github.com/googlecolab/colab-mcp"],
      "timeout": 30000
    }
  }
}
```

That is the upstream README's shape. One deliberate difference: the
`.agents/mcp.json` copy **omits `timeout`**, because Freebuff's stdio
schema is strict — measured from the installed client, its stdio entry
is `{type: "stdio", command, args?, env?}` inside a strict object, so
an extra `timeout` key would fail `mcp.json` parsing and the server
would be silently skipped ("Invalid mcp.json"). `timeout` is a
client-side startup allowance in clients that support it (30 s to
spawn the server); Freebuff has no such field, so nothing is lost
there beyond its own internal spawn timeout. `.mcp.json` keeps
`timeout` for clients that read it. Everything else is identical.
(The Google Developers Blog example names the entry `colab-proxy-mcp`;
the name is local to the client config — `colab-mcp` is the README's.)

## Auth: browser session, no credentials in JSON

**You configure no credentials at all.** There is no token, header, or
env var to put in either config file, and none should be committed:

- Sign in to Google Colab in your browser with your Google account.
  When the agent triggers the server, it opens it in a Colab
  Scratchpad tab using that active browser session — the connection
  automatically inherits your account's tier (a Google **Pro** session
  gets Pro compute and runtime limits) and runtime limits.
- The agent-facing trigger is the one tool the proxy exposes before
  any browser is connected, `open_colab_browser_connection` (below).
  Calling it connects the proxy to the browser session and unlocks the
  notebook-editing tools for that session.
- If no signed-in Colab tab/session is available, that call simply
  fails to connect; there is no fallback credential to configure.

Prerequisites measured on this host: `uv`/`uvx` on `PATH`
(`uvx 0.11.21`) and `git` (uvx builds the server from the git URL).
First launch builds the package from GitHub over the network
(measured ≈40 s cold here; warm launches answered in <2 s). If you
have a non-standard default package index, the README notes you may
also need `--index https://pypi.org/simple` in `args`.

## Tools

Measured by launching the configured command and speaking MCP over
stdio (`initialize` → `notifications/initialized` → `tools/list`,
2026-12-12, server `ColabMCP` v2.14.5), **before** any browser
connection:

| Capability / tool | What it is |
| --- | --- |
| `tools.listChanged: true` | The server advertises dynamic tool lists: the notebook tools only appear once a browser session connects, announced via `notifications/tools/list_changed`. |
| `open_colab_browser_connection` | The sole pre-connection tool. Opens a connection to a Google Colab browser session and unlocks the notebook-editing tools; returns a boolean for whether the connection attempt succeeded. Takes no arguments. |

After a successful connection the proxy forwards the connected
notebook session's editing/execution tools. Measured 2026-12-12
with a signed-in browser session (`open_colab_browser_connection`
returned `true`, the server emitted
`notifications/tools/list_changed`, and a read-only `get_cells`
answered; server `ColabMCP` v2.14.5):

| Tool | What it does |
| --- | --- |
| `open_colab_browser_connection` | Connects to the browser session above; returns a boolean. |
| `add_code_cell` | Inserts a code cell (`python`/`r`/`julia`) at an index; returns the new cell id. |
| `add_text_cell` | Inserts a text/Markdown-LaTeX cell at an index; returns the new cell id. |
| `delete_cell` | Deletes the cell with the given cell id. |
| `get_cells` | Reads a range of cells (optionally with outputs) as JSON. |
| `move_cell` | Moves a cell to a new index. |
| `run_code_cell` | Executes the code cell with the given cell id; returns its output. |
| `update_cell` | Overwrites a cell's contents, identified by cell id. |

That is the full post-connection set (8 tools: the connect tool plus
7 notebook tools), measured — not copied from upstream docs. The
attach is intermittent in practice: in the 2026-12-12 measurement
runs `open_colab_browser_connection` returned `false` for several
attempts (the Scratchpad session had detached) before returning
`true` again; reopening/reloading the Colab tab and retrying is the
remedy, and `--connect` exits 1 while it refuses. Upstream
requires a client that supports `notifications/tools/list_changed`
and runs locally on your device.

### Freebuff client gap

Freebuff's bundled MCP SDK contains the `list_changed` machinery, but
no app-level wiring for it was found in the installed client binary
(no `listChanged` client option is passed when connecting). So even
after `open_colab_browser_connection` succeeds in the browser, the
unlocked notebook tools may not appear in Freebuff until the client is
restarted (forcing a fresh `tools/list`). Treat dynamic discovery in
Freebuff as **unverified** — measured `[gap]`, not a pass. Clients
upstream lists as fitting the requirement (Gemini CLI, Claude Code,
Windsurf) handle the notification.

## Probe

`scripts/colab-mcp-probe` re-derives this note instead of quoting it:
it verifies both config files (including that no stale remote `colab`
entry remains), launches `uvx git+https://github.com/googlecolab/colab-mcp`,
checks `initialize`, the advertised `tools.listChanged`, and that the
pre-connection tool set is exactly `open_colab_browser_connection`.
Without `--connect` the browser connection itself is reported as a
`[gap]` — it needs your signed-in tab — and never as a pass. With
`--connect` it calls `open_colab_browser_connection`, requires the
`list_changed` notification and the measured 8-tool post-connection
set, and makes one read-only `get_cells` call, reporting only the
cell *count* (never cell source — that is your notebook content);
a refused connection is exit 1. Exit codes: 0 = launched and listed
(and, with `--connect`, connected), 1 = a claim disagreed, 2 = could
not run (no uvx/git, no answer, no network). `--selftest` pins the
parsers; `--json` prints the verdict as JSON. Run it under
`nix-shell -p python3 --run` on hosts without `python3`:

```bash
nix-shell -p python3 --run "python3 scripts/colab-mcp-probe"
nix-shell -p python3 --run "python3 scripts/colab-mcp-probe --connect"  # signed-in browser
```

## The remote endpoint (not registered)

Google also hosts a remote Streamable HTTP MCP server at
`https://colaboratory.googleapis.com/mcp` (official reference:
<https://developers.google.com/colab/api/reference/mcp>). This
checkout previously registered it, the measured 10-tool surface
(`create_runtime`, `execute_code`, `get_subscription`, …) and its
600 s `execute_code` server-side cutoff — but its tool calls require
an OAuth 2 token with the `colaboratory` scope, its unauthenticated
calls return HTTP 401, and Freebuff does not expand `$VAR` in http
`headers`, so the token could only ever live in an uncommitted local
copy. The local proxy above needs none of that: browser-session auth
supersedes it here, so neither config registers the remote URL any
more. The 600 s cutoff was a property of that remote `execute_code`;
the local proxy's executions run in your browser session and inherit
its limits instead.
