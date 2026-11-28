// Service worker: native messaging port <-> page step runner.
import { matchUrl } from "./shared.js";
import { runInPage } from "./page-runner.js";

const HOST_NAME = "com.webmcp.poc";
const RETRY_MS = 1000;
const TAB_TIMEOUT_MS = 15_000;

let port = null;

function connect() {
  if (port) return;

  try {
    port = chrome.runtime.connectNative(HOST_NAME);
  } catch (error) {
    console.error("[mcp] connectNative failed:", String(error));
    port = null;
    setTimeout(connect, RETRY_MS);
    return;
  }

  port.onMessage.addListener(onNativeMessage);

  port.onDisconnect.addListener(() => {
    const message = chrome.runtime.lastError?.message ?? "native port closed";
    console.error("[mcp] native port closed:", message);
    port = null;
    setTimeout(connect, RETRY_MS);
  });
}

function reply(payload) {
  try {
    port?.postMessage(payload);
  } catch (error) {
    console.error("[mcp] reply failed:", String(error));
  }
}

function onNativeMessage(message) {
  if (!message || message.type !== "call") return;

  handleCall(message.tool, message.args ?? {})
    .then((result) => reply({ type: "result", id: message.id, result }))
    .catch((error) => reply({ type: "error", id: message.id, error: String(error?.message ?? error) }));
}

async function handleCall(tool, args) {
  const tabId = await resolveTab(tool.match);

  const [injection] = await chrome.scripting.executeScript({
    target: { tabId },
    func: runInPage,
    args: [{ steps: tool.steps, args, result: tool.result }],
  });

  return injection.result;
}

async function resolveTab(pattern) {
  const tabs = await chrome.tabs.query({});

  for (const tab of tabs) {
    if (tab.id !== undefined && matchUrl(pattern, tab.url ?? "")) return tab.id;
  }

  const url = pattern.replace(/\*.*$/, "") || "about:blank";
  const created = await chrome.tabs.create({ url });

  if (created.id === undefined) throw new Error("could not open a tab");

  await waitForComplete(created.id);
  return created.id;
}

function waitForComplete(tabId) {
  return new Promise((resolve, reject) => {
    const deadline = Date.now() + TAB_TIMEOUT_MS;

    const tick = async () => {
      try {
        const tab = await chrome.tabs.get(tabId);
        if (tab.status === "complete") return resolve();
        if (Date.now() > deadline) return reject(new Error(`tab ${tabId} did not finish loading`));
        setTimeout(tick, 100);
      } catch (error) {
        reject(error);
      }
    };

    tick();
  });
}

chrome.runtime.onStartup.addListener(connect);
chrome.runtime.onInstalled.addListener(connect);
chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === "mcp-reconnect") connect();
});
chrome.alarms.create("mcp-reconnect", { periodInMinutes: 1 });

connect();
