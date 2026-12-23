import { spawn } from "node:child_process";

const BIN = process.env.HEAVYWEIGHT_BIN || "hw";
const IN_PANE = Boolean(process.env.HEAVYWEIGHT_PANE_ID);

let queue = Promise.resolve();

function report(event, payload) {
  if (!IN_PANE) return;
  queue = queue.then(
    () =>
      new Promise((resolve) => {
        try {
          const child = spawn(BIN, ["hook", event, "--agent", "opencode"], {
            stdio: ["pipe", "ignore", "ignore"],
          });
          child.on("error", resolve);
          child.on("close", resolve);
          child.stdin.on("error", () => {});
          child.stdin.end(JSON.stringify(payload));
        } catch {
          resolve();
        }
      }),
  );
}

export const Heavyweight = async ({ client, directory }) => {
  const parents = new Map();
  const busy = new Set();

  const parentOf = async (id) => {
    if (!parents.has(id)) {
      try {
        const { data } = await client.session.get({ path: { id } });
        if (!data) return undefined;
        parents.set(id, data.parentID ?? null);
      } catch {
        return undefined;
      }
    }
    return parents.get(id);
  };

  const started = async (id) => {
    if (busy.has(id)) return;
    busy.add(id);
    const parent = await parentOf(id);
    if (parent) report("subagent-start", { agent_id: id });
    else if (parent === null) report("prompt", { session_id: id, cwd: directory });
    else report("working", {});
  };

  const finished = async (id) => {
    if (!busy.delete(id)) return;
    if (await parentOf(id)) report("subagent-stop", { agent_id: id });
    else report("idle", {});
  };

  return {
    event: async ({ event }) => {
      const p = event.properties ?? {};
      if (event.type === "session.created" && p.info?.id) {
        parents.set(p.info.id, p.info.parentID ?? null);
      } else if (event.type === "session.status" && p.sessionID) {
        if (p.status?.type === "idle") await finished(p.sessionID);
        else await started(p.sessionID);
      } else if (event.type === "session.idle" && p.sessionID) {
        await finished(p.sessionID);
      } else if (event.type === "permission.asked") {
        report("blocked", {});
      } else if (event.type === "permission.replied") {
        report("working", {});
      }
    },
    "experimental.chat.system.transform": async (input, output) => {
      const text = process.env.HEAVYWEIGHT_INSTRUCTIONS;
      if (!text) return;
      if (input?.sessionID && (await parentOf(input.sessionID))) return;
      output.system.push(text);
    },
  };
};
