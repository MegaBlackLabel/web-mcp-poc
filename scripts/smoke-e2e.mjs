// End-to-end plumbing check that does not need Chrome.
// This script plays Chrome on one side (length-prefixed native messaging frames)
// and the MCP client on the other (line-delimited JSON over stdio).
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";

const root = path.resolve(import.meta.dirname, "..");
const exe = (name) =>
  path.join(root, "target", "release", process.platform === "win32" ? `${name}.exe` : name);

const EXTENSION_ID = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const home = mkdtempSync(path.join(tmpdir(), "web-mcp-poc-"));
const env = { ...process.env, USERPROFILE: home, HOME: home, LOCALAPPDATA: home };

function fail(message) {
  console.error(`FAIL: ${message}`);
  process.exitCode = 1;
  throw new Error(message);
}

function assert(condition, message) {
  if (!condition) fail(message);
}

const registered = spawnSync(
  exe("nm-host"),
  ["register", "--extension-id", EXTENSION_ID, "--recipes", path.join(root, "recipes"), "--offline"],
  { env, encoding: "utf8" },
);
if (registered.status !== 0) fail(`register failed: ${registered.stderr || registered.stdout}`);
console.log("ok: config + manifest written (registry untouched)");

const host = spawn(exe("nm-host"), [`chrome-extension://${EXTENSION_ID}/`], {
  env,
  stdio: ["pipe", "pipe", "pipe"],
});

const listening = new Promise((resolve, reject) => {
  let stderr = "";
  const timer = setTimeout(() => reject(new Error(`native host never listened: ${stderr}`)), 10_000);
  host.stderr.on("data", (chunk) => {
    stderr += chunk.toString("utf8");
    if (stderr.includes("listening")) {
      clearTimeout(timer);
      resolve();
    }
  });
  host.on("exit", (code) => reject(new Error(`native host exited early: ${code} ${stderr}`)));
});

// --- Chrome side: read 4-byte framed requests, answer with a canned page result ---
let inbox = Buffer.alloc(0);
host.stdout.on("data", (chunk) => {
  inbox = Buffer.concat([inbox, chunk]);
  for (;;) {
    if (inbox.length < 4) return;
    const length = inbox.readUInt32LE(0);
    if (inbox.length < 4 + length) return;
    const message = JSON.parse(inbox.subarray(4, 4 + length).toString("utf8"));
    inbox = inbox.subarray(4 + length);
    if (message.type !== "call") continue;

    const reply = {
      type: "result",
      id: message.id,
      result: { ok: true, result: { steps: message.tool.steps.length, args: message.args } },
    };
    const body = Buffer.from(JSON.stringify(reply), "utf8");
    const header = Buffer.alloc(4);
    header.writeUInt32LE(body.length, 0);
    host.stdin.write(Buffer.concat([header, body]));
  }
});

// --- MCP client side ---
const bridge = spawn(exe("mcp-bridge"), [], { env, stdio: ["pipe", "pipe", "pipe"] });

const pending = new Map();
let stdout = "";
bridge.stdout.on("data", (chunk) => {
  stdout += chunk.toString("utf8");
  let index;
  while ((index = stdout.indexOf("\n")) >= 0) {
    const line = stdout.slice(0, index).trim();
    stdout = stdout.slice(index + 1);
    if (!line) continue;
    const message = JSON.parse(line);
    const settle = pending.get(message.id);
    if (settle) {
      pending.delete(message.id);
      settle(message);
    }
  }
});
bridge.stderr.on("data", (chunk) => process.stderr.write(`[bridge] ${chunk}`));

function request(payload, timeoutMs = 10_000) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      pending.delete(payload.id);
      reject(new Error(`timeout waiting for ${payload.method}`));
    }, timeoutMs);
    pending.set(payload.id, (message) => {
      clearTimeout(timer);
      resolve(message);
    });
    bridge.stdin.write(`${JSON.stringify(payload)}\n`);
  });
}

try {
  await listening;
  console.log("ok: native host listening on the local socket");

  const init = await request({
    jsonrpc: "2.0",
    id: 1,
    method: "initialize",
    params: {
      protocolVersion: "2025-06-18",
      capabilities: {},
      clientInfo: { name: "smoke", version: "1" },
    },
  });
  assert(init.result.protocolVersion === "2025-06-18", "initialize protocolVersion");
  assert(init.result.serverInfo.name === "web-mcp-poc", "initialize serverInfo");
  console.log("ok: initialize");

  const list = await request({ jsonrpc: "2.0", id: 2, method: "tools/list" });
  const tool = list.result.tools.find((entry) => entry.name === "search");
  assert(tool !== undefined, "tools/list exposes the search tool");
  assert(tool.inputSchema.required.includes("q"), "search requires q");
  console.log(`ok: tools/list -> ${list.result.tools.map((entry) => entry.name).join(", ")}`);

  const call = await request({
    jsonrpc: "2.0",
    id: 3,
    method: "tools/call",
    params: { name: "search", arguments: { q: "ap" } },
  });
  assert(call.result.isError === false, "tool call succeeded");
  const payload = JSON.parse(call.result.content[0].text);
  assert(payload.args.q === "ap", "arguments crossed the pipe");
  assert(payload.steps === 5, `recipe steps crossed the pipe (got ${payload.steps})`);
  console.log("ok: tools/call round-tripped through the native host");

  host.kill();
  await new Promise((resolve) => host.once("exit", resolve));

  const dead = await request({
    jsonrpc: "2.0",
    id: 4,
    method: "tools/call",
    params: { name: "search", arguments: { q: "ap" } },
  });
  assert(dead.result.isError === true, "a missing native host is a tool error");
  assert(
    dead.result.content[0].text.includes("native host"),
    `error message names the native host: ${dead.result.content[0].text}`,
  );
  console.log("ok: missing native host reported as a tool error");
} finally {
  bridge.kill();
  if (host.exitCode === null) host.kill();
}

if (process.exitCode !== 1) console.log("\nsmoke: ok");
