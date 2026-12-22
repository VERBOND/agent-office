# Agent Office

A tiny always-on-top pixel office for Windows that shows your AI coding agents as little people.
Written in Rust on the plain Win32 API: one small exe, about 5 MB of private memory.

![The office: agents at their desks, one asks to run a command](docs/office.png)

- Every Claude Code and Codex session is a person at a desk; its subagents stand beside it.
- When an agent needs permission, you can allow or deny it right in the room.
- One floor is one project; the sign over the door switches floors.
- The screen over the kitchen shows the 5-hour and weekly limits of Claude and Codex.
- Write a task on the chalkboard and a small team of agents does it.
- The switch by the window, or Ctrl+Alt+O, folds the office into a pill.

![The chalkboard with tasks](docs/board.png)

> **Warning.** Agents started from the chalkboard work in the project folder itself and **ask for nothing**
> (`bypassPermissions` / `--dangerously-bypass-approvals-and-sandbox`). Use the board only in projects
> where you accept that, and keep your work in git. Sessions you start yourself keep their own permissions.

## Install
Needs Windows 10 or 11 and Claude Code and/or Codex, signed in.

1. Download `agent-office.exe` from the [latest release](https://github.com/VERBOND/agent-office/releases/latest)
   and put it in a folder where it can stay.
2. Start it and say yes when it offers to connect Claude Code and Codex.
3. Codex runs new hooks only after you have trusted them, so look at them there when it asks.

The program is not signed, so Windows may warn about an unknown publisher. You can also build it yourself
with [Rust](https://rustup.rs): `cargo build --release`.

**What connecting does.** It adds hooks to `~/.claude/settings.json` and `~/.codex/hooks.json` that call
`agent-office.exe hook`. The other settings stay (the file may be laid out anew), and a copy of the first
version is kept beside each as `*.before-agent-office`. A file that is not plain JSON is left alone.
If you move the program, connect again: right-click the office, or run `agent-office.exe connect`.

**Uninstall.** Right-click the office, choose *Disconnect Claude Code and Codex…* (or run
`agent-office.exe disconnect`), quit, and delete the exe and `%LOCALAPPDATA%\AgentOffice`.

If the office is not running, the hooks do nothing and the agents ask in their own windows as usual.

## How the team works (`src/team.rs`)
1. A task from the list goes to the lead (Claude, or Codex when Claude is out of limit or signed out).
2. A task that one agent can do is done by the lead itself, right away: one session in all.
3. Only big work is split, into at most 4 parts, each for Claude or Codex. Parts without a dependency run
   at the same time, at most 3 agents over all projects. A part gets a new session, or goes on in the
   session of the lead or of an earlier part.
4. A part that fails is tried once more. A refused one (limit, sign-in) goes to the other agent.
5. Parts that depend on each other are checked together once, and work may be sent back once.

What keeps the token use down:
- Every session costs 15-37 thousand tokens before it does anything, so there are as few as possible.
- Parts run without MCP servers and skills (about 10 thousand less) unless the lead says they need them.
- `level` picks the model: Haiku / Sonnet / Opus, or the reasoning effort of Codex.
- A stopped or failed run goes on in its own session. The check starts afresh and sees only short reports.
- Limits come along with the events of running Claude sessions. The board shows the tokens of each task
  (input that was not cached, output, cache writes; Claude's numbers include its subagents).

## Subagents (`World::kid`)
A subagent is a smaller person in the shirt of its agent, beside its desk. It appears with its first step
(`agent_id` in the hook event) and leaves on `SubagentStop`; its name is the description in
`<session>/subagents/agent-<id>.meta.json`. There is room for five per agent, the others are seen as work
of the agent. An agent that ended its turn while they work waits at its desk.
Not checked: what Codex sends for its subagents.

One task at a time per project, the rest waits. Before a task the state of tracked files is kept in `refs/agent-office/task-<id>`;
untracked files are not in it.

## Files
- `src/hook.rs` hook mode, `src/world.rs` people and floors, `src/scene.rs` drawing of the room
- `src/run.rs` starts and stops the agents, reads limits; `src/panel.rs` board, sign and screen; `src/edit.rs` text field
- `src/setup.rs` connects and disconnects the hooks
- `tasks.json` the list, in `%LOCALAPPDATA%\AgentOffice`, or in `data` beside the folder if the exe is in one called `bin`. After a restart unfinished tasks are stopped, never started on their own.

Tests: `cargo test`. Variables for trying it out beside a running office: `AGENT_OFFICE_NAME` (window), `AGENT_OFFICE_DATA`, `AGENT_OFFICE_CLAUDE`, `AGENT_OFFICE_CODEX`.

## License
[MIT](LICENSE)
