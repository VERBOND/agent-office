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
Needs Windows 10 or 11, [Rust](https://rustup.rs), and Claude Code and/or Codex, signed in.

```powershell
cargo build --release
mkdir bin; copy target\release\agent-office.exe bin\
.\bin\agent-office.exe
```

The office learns about sessions from hooks. There is no installer for them yet, so add them by hand.

**Claude Code**, in `~/.claude/settings.json`. Add the same entry for `UserPromptSubmit`, `PreToolUse`,
`PostToolBatch`, `SubagentStop`, `Stop`, `StopFailure`, `Interrupt` and `SessionEnd`; `PermissionRequest`
needs the long timeout, because it waits for your click:

```json
{
  "hooks": {
    "UserPromptSubmit": [{ "hooks": [{ "type": "command", "command": "C:\\path\\to\\agent-office.exe", "args": ["hook"], "timeout": 3 }] }],
    "PermissionRequest": [{ "hooks": [{ "type": "command", "command": "C:\\path\\to\\agent-office.exe", "args": ["hook"], "timeout": 3660 }] }]
  }
}
```

**Codex**, in `~/.codex/hooks.json`, for `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `SubagentStop` and `Stop`
(`"timeout": 15, "async": true`), `Interrupt` and `SessionEnd` (`"timeout": 3`), and `PermissionRequest`
(`"timeout": 660`). Codex asks you to trust new hooks before it runs them:

```json
{
  "hooks": {
    "PermissionRequest": [{ "hooks": [{ "type": "command", "command": "& 'C:\\path\\to\\agent-office.exe' hook codex | Out-String -Stream", "timeout": 660 }] }]
  }
}
```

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
- `data/tasks.json` the list. After a restart unfinished tasks are stopped, never started on their own.

Tests: `cargo test`. Variables for trying it out beside a running office: `AGENT_OFFICE_NAME` (window), `AGENT_OFFICE_DATA`, `AGENT_OFFICE_CLAUDE`, `AGENT_OFFICE_CODEX`.

## License
[MIT](LICENSE)
