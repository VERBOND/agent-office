# Agent Office

A tiny always-on-top pixel office for Windows that shows your AI coding agents as little people.
Written in Rust on the plain Win32 API: one small exe, about 5 MB of private memory.

![The office: agents at their desks, one asks to run a command](docs/office.png)

- Every session is a person at a desk: Claude Code, Codex, Gemini CLI, GitHub Copilot CLI, Cursor, Qwen Code,
  Grok Build or OpenCode. Subagents stand beside their agent.
- When an agent needs permission, you can allow or deny it right in the room.
- One floor is one project, with its name over the door. The door or the mouse wheel takes you to the next one.
- The boards over the kitchen show the 5-hour and weekly limits of Claude and Codex.
- Write a task on the chalkboard and a small team of agents does it.
- Make it yours: right-click, *Change the room*, and click the walls, floor, sofa, rug, plants, cat or window.
  Every project keeps its own look.
- The switch by the window, or Ctrl+Alt+O, folds the office into a pill.

![The chalkboard with tasks](docs/board.png)

![Changing the room: every thing in it is a button](docs/room.png)

> **Warning.** Agents started from the chalkboard work in the project folder itself and **ask for nothing**
> (`bypassPermissions` / `--dangerously-bypass-approvals-and-sandbox`). Use the board only in projects
> where you accept that, and keep your work in git. Sessions you start yourself keep their own permissions.

## Install
Needs Windows 10 or 11 and at least one of the agents below. The chalkboard team needs Claude Code and/or Codex, signed in.

1. Download `agent-office.exe` from the [latest release](https://github.com/VERBOND/agent-office/releases/latest)
   and put it in a folder where it can stay.
2. Start it and say yes when it offers to connect the agents it found. Later: right-click, *Agents*.
3. Codex runs new hooks only after you have trusted them, so look at them there when it asks.

The program is not signed, so Windows may warn about an unknown publisher. You can also build it yourself
with [Rust](https://rustup.rs): `cargo build --release`.

## Agents

| Agent | In the office | A request for permission | Hooks go to |
|---|---|---|---|
| Claude Code | yes, with subagents | shown, answered here | `~/.claude/settings.json` |
| Codex | yes | shown, answered here | `~/.codex/hooks.json` |
| Qwen Code | yes, with subagents | shown, answered here | `~/.qwen/settings.json` |
| Gemini CLI | yes | shown | `~/.gemini/settings.json` |
| GitHub Copilot CLI | yes | shown | `~/.copilot/hooks/agent-office.json` |
| OpenCode 1 | yes, with subagents | shown | `~/.config/opencode/plugins/agent-office.js` |
| Cursor | yes | not shown | `~/.cursor/hooks.json` |
| Grok Build (terminal) | yes | not shown | `~/.grok/hooks/agent-office.json` |

Claude Code and Codex are used daily with the office. **The other six are written from their documentation and
tried only with sample events, not with the agents themselves.** If one does not walk in, please open an issue.
OpenCode 2 has another plugin interface and is not supported yet. Copilot and Cursor tell what they did after
each step, not before, because a hook that fails there would block the agent.

**What connecting does.** It adds hooks that call `agent-office.exe hook` to the files above. In a settings file
the other settings stay (it may be laid out anew), and a copy of the first version is kept beside it as
`*.before-agent-office`. A file that is not plain JSON is left alone. Files named `agent-office` are ours alone.
If you move the program, connect again: right-click the office, *Agents*, or run `agent-office.exe connect`
(`connect gemini` for only one: `claude`, `codex`, `gemini`, `copilot`, `cursor`, `qwen`, `grok`, `opencode`).

**Uninstall.** Run `agent-office.exe disconnect` (or untick the agents in the menu), quit, and delete the exe and
`%LOCALAPPDATA%\AgentOffice`.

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
- `src/hook.rs` hook mode, `src/world.rs` people and floors, `src/scene.rs` drawing of the room, `src/font.rs` its pixel letters
- `src/run.rs` starts and stops the agents, reads limits; `src/panel.rs` board and what can be clicked in the room; `src/edit.rs` text field
- `src/setup.rs` connects and disconnects the hooks, `src/opencode.js` the plugin for OpenCode
- `tasks.json` the list, in `%LOCALAPPDATA%\AgentOffice`, or in `data` beside the folder if the exe is in one called `bin`. After a restart unfinished tasks are stopped, never started on their own. `look` beside it keeps the light and the look of every project.

Tests: `cargo test`. Variables for trying it out beside a running office: `AGENT_OFFICE_NAME` (window), `AGENT_OFFICE_DATA`, `AGENT_OFFICE_CLAUDE`, `AGENT_OFFICE_CODEX`, `AGENT_OFFICE_HOME` (where the settings of the agents are).

## License
[MIT](LICENSE)
