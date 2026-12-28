// debug 版の `plumivox --stdio` を隔離した設定・状態で起動し、initialize -> tools/list -> list_accounts を通す。
// 架空のアカウントを設定して応答が変わることまで確かめる。Chrome を開かず、X には接続しない。画面は出ない。
// 使い方（リポジトリ直下）: bun --no-env-file .claude/skills/run-plumivox/driver.mjs
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import readline from "node:readline";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../../..");
const EXE = path.join(REPO, "target/debug/plumivox.exe");
const work = fs.mkdtempSync(path.join(os.tmpdir(), "run-plumivox-"));
const home = path.join(work, "home");
fs.mkdirSync(home);
const settings = path.join(work, "settings.json");

const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^PLUMIVOX_/i.test(k)));
Object.assign(env, { PLUMIVOX_SECRETS_FILE: settings, PLUMIVOX_STATE_DIR: path.join(work, "state"),
  PLUMIVOX_LANGUAGE: "en", USERPROFILE: home, HOME: home, APPDATA: path.join(home, "Roaming"),
  LOCALAPPDATA: path.join(home, "Local") });

let mcp;
try {
  mcp = spawn(EXE, ["--stdio"], { env, cwd: work, windowsHide: true });
  mcp.stderr.on("data", (d) => process.stderr.write(d));
  const pending = new Map();
  readline.createInterface({ input: mcp.stdout }).on("line", (l) => { const m = JSON.parse(l); pending.get(m.id)?.(m); });
  let id = 0;
  const rpc = (method, params) => new Promise((ok, ng) => {
    const timer = setTimeout(() => ng(new Error(`MCP 応答なし: ${method}`)), 30000);
    pending.set(++id, (m) => { clearTimeout(timer); m.error ? ng(new Error(JSON.stringify(m))) : ok(m.result); });
    mcp.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
  });
  const accounts = async () => (await rpc("tools/call", { name: "list_accounts", arguments: {} })).content.map((c) => c.text).join("\n");

  const init = await rpc("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "driver", version: "1" } });
  console.log(`起動: PID ${mcp.pid} ${init.serverInfo.name} ${init.serverInfo.version}`);
  console.log(`tools/list: ${(await rpc("tools/list", {})).tools.map((t) => t.name).join(", ")}`);
  console.log(`list_accounts（設定なし）: ${await accounts()}`);
  fs.writeFileSync(settings, JSON.stringify({ x_accounts: { default_account: "main", main: { user_name: "paper_crane_example" } } }));
  const after = await accounts();
  console.log(`list_accounts（架空のアカウント）: ${after}`);
  if (!after.includes('"account":"main"')) throw new Error("設定したアカウントが出ない");
  console.log("OK");
} finally {
  if (mcp && mcp.exitCode === null) {
    mcp.stdin.end();
    const t = setTimeout(() => mcp.kill(), 5000);
    await new Promise((r) => mcp.once("exit", r));
    clearTimeout(t);
  }
  await new Promise((r) => setTimeout(r, 300));
  fs.rmSync(work, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 });
}
