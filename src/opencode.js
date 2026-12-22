// Made by Agent Office: tells the office window what OpenCode is doing.
// Remove it there: right-click the office, Agents, OpenCode.
import { spawn } from "node:child_process"

const EXE = "@EXE@"

export const AgentOffice = async ({ directory }) => {
  const parents = new Map()
  const said = new Map()
  let last = Promise.resolve()
  // One after another, so that the office hears them in order. OpenCode never waits for it.
  const tell = (hook_event_name, id, more = {}) => {
    if (!id) return
    const parent = parents.get(id)
    const who = parent ? { session_id: parent, agent_id: id } : { session_id: id }
    const text = JSON.stringify({ hook_event_name, ...who, cwd: directory, ...more })
    last = last.then(
      () =>
        new Promise((done) => {
          try {
            const p = spawn(EXE, ["hook", "opencode"], { stdio: ["pipe", "ignore", "ignore"], windowsHide: true })
            p.on("error", done)
            p.on("close", done)
            p.stdin.on("error", () => {})
            p.stdin.end(text)
          } catch {
            done()
          }
        }),
    )
  }
  return {
    "chat.message": async (input, output) => {
      const prompt = (output?.parts ?? []).filter((p) => p.type === "text" && !p.synthetic).map((p) => p.text).join(" ")
      if (!parents.has(input.sessionID)) tell("UserPromptSubmit", input.sessionID, { prompt })
    },
    "tool.execute.before": async (input, output) => {
      tell("PreToolUse", input.sessionID, { tool_name: input.tool, tool_input: output?.args ?? {} })
    },
    event: async ({ event }) => {
      const p = event?.properties ?? {}
      const id = p.sessionID
      if (event.type === "session.created" && p.info?.parentID) parents.set(p.info.id, p.info.parentID)
      if (event.type === "message.part.updated" && p.part?.type === "text") said.set(p.part.sessionID, p.part.text)
      if (event.type === "permission.asked") {
        tell("PermissionRequest", id, { message: [p.permission, ...(p.patterns ?? [])].filter(Boolean).join(" ") })
      }
      if (event.type === "permission.replied") tell("PostToolUse", id)
      if (event.type === "session.idle") {
        tell(parents.has(id) ? "SubagentStop" : "Stop", id, { last_assistant_message: said.get(id) ?? "" })
        said.delete(id)
      }
      if (event.type === "session.deleted") tell("SessionEnd", id ?? p.info?.id)
    },
  }
}
