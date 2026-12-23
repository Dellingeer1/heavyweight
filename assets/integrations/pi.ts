import { spawn } from "node:child_process";

const BIN = process.env.HEAVYWEIGHT_BIN || "hw";
const IN_PANE = Boolean(process.env.HEAVYWEIGHT_PANE_ID);

let queue: Promise<unknown> = Promise.resolve();

function report(event: string, payload: Record<string, unknown>) {
  if (!IN_PANE) return;
  queue = queue.then(
    () =>
      new Promise((resolve) => {
        try {
          const child = spawn(BIN, ["hook", event, "--agent", "pi"], {
            stdio: ["pipe", "ignore", "ignore"],
          });
          child.on("error", resolve);
          child.on("close", resolve);
          child.stdin.on("error", () => {});
          child.stdin.end(JSON.stringify(payload));
        } catch {
          resolve(undefined);
        }
      }),
  );
}

export default function (pi: any) {
  pi.on("agent_start", async (_event: unknown, ctx: any) => {
    report("prompt", {
      session_id: ctx?.sessionManager?.getSessionId?.(),
      cwd: ctx?.cwd ?? process.cwd(),
    });
  });
  pi.on("agent_settled", async () => report("idle", {}));
}
