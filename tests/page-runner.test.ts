// @ts-expect-error plain JS module injected by chrome.scripting
import { runInPage } from "../extension/page-runner.js";
import { beforeEach, describe, expect, it } from "vitest";

type PageOutcome =
  | { ok: true; result: unknown }
  | { ok: false; step: number; op: string; message: string };

const run = runInPage as unknown as (payload: unknown) => Promise<PageOutcome>;

function expectOk(outcome: PageOutcome): Record<string, unknown> {
  if (!outcome.ok) throw new Error(`expected ok: ${JSON.stringify(outcome)}`);
  const value = outcome.result;
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new Error(`expected an object result: ${JSON.stringify(value)}`);
  }
  return value as Record<string, unknown>;
}

function expectFail(outcome: PageOutcome): Extract<PageOutcome, { ok: false }> {
  if (outcome.ok) throw new Error(`expected failure: ${JSON.stringify(outcome)}`);
  return outcome;
}

const ITEMS = ["apple", "apricot", "banana", "cherry"];

function setupPage() {
  document.body.innerHTML = `
    <input id="q" />
    <button id="search">search</button>
    <ul id="list"></ul>
    <div id="status"></div>
  `;

  const q = document.querySelector<HTMLInputElement>("#q")!;
  const list = document.querySelector("#list")!;
  const status = document.querySelector("#status")!;

  q.addEventListener("input", () => {
    const n = Number(status.getAttribute("data-input-events") ?? "0") + 1;
    status.setAttribute("data-input-events", String(n));
  });

  // The page renders results one task later, like a real fetch-then-render.
  document.querySelector("#search")!.addEventListener("click", () => {
    queueMicrotask(() => {
      const hits = ITEMS.filter((name) => name.includes(q.value));
      list.innerHTML = hits
        .map((name) => `<li class="item" data-name="${name}">${name}</li>`)
        .join("");
    });
  });
}

beforeEach(setupPage);

describe("runInPage", () => {
  it("runs a search recipe end to end", async () => {
    const value = expectOk(
      await run({
        steps: [
          { op: "fill", sel: "#q", value: "${q}" },
          { op: "click", sel: "#search" },
          { op: "waitFor", sel: "#list .item", timeoutMs: 1000, pollMs: 0 },
          { op: "extractAll", sel: "#list .item", limit: 20, as: "items" },
        ],
        args: { q: "ap" },
        result: {
          items: "${items.items}",
          total: "${items.total}",
          truncated: "${items.truncated}",
        },
      }),
    );

    expect(value.items).toEqual(["apple", "apricot"]);
    expect(value.total).toBe(2);
    expect(value.truncated).toBe(false);
  });

  it("dispatches an input event when filling", async () => {
    expectOk(await run({ steps: [{ op: "fill", sel: "#q", value: "ap" }], args: {} }));
    expect(document.querySelector("#status")!.getAttribute("data-input-events")).toBe("1");
    expect(document.querySelector<HTMLInputElement>("#q")!.value).toBe("ap");
  });

  it("reports the failing step when waitFor times out", async () => {
    const out = expectFail(
      await run({
        steps: [
          { op: "fill", sel: "#q", value: "zzz" },
          { op: "click", sel: "#search" },
          { op: "waitFor", sel: "#list .item", timeoutMs: 1, pollMs: 0 },
        ],
        args: {},
        result: {},
      }),
    );

    expect(out.step).toBe(2);
    expect(out.op).toBe("waitFor");
    expect(out.message).toContain("#list .item");
  });

  it("waits for matching text, not just for the element", async () => {
    document.body.innerHTML = `<div id="status">loading</div>`;
    queueMicrotask(() => {
      document.querySelector("#status")!.textContent = "0 result(s)";
    });

    const value = expectOk(
      await run({
        steps: [{ op: "waitFor", sel: "#status", text: "result(s)", timeoutMs: 1000, pollMs: 0 }],
        args: {},
      }),
    );

    expect(value).toEqual({});
  });

  it("reports the expected text when waitFor never sees it", async () => {
    document.body.innerHTML = `<div id="status">loading</div>`;

    const out = expectFail(
      await run({
        steps: [{ op: "waitFor", sel: "#status", text: "result(s)", timeoutMs: 1, pollMs: 0 }],
        args: {},
      }),
    );

    expect(out.op).toBe("waitFor");
    expect(out.message).toContain("result(s)");
  });

  it("reports the failing step when a selector is missing", async () => {
    const out = expectFail(
      await run({ steps: [{ op: "click", sel: "#does-not-exist" }], args: {} }),
    );

    expect(out.step).toBe(0);
    expect(out.op).toBe("click");
    expect(out.message).toContain("#does-not-exist");
  });

  it("reports assertText mismatches", async () => {
    document.body.innerHTML = `<div id="a">hello</div>`;
    const out = expectFail(
      await run({ steps: [{ op: "assertText", sel: "#a", contains: "goodbye" }], args: {} }),
    );

    expect(out.op).toBe("assertText");
    expect(out.message).toContain("goodbye");
  });

  it("extracts an attribute when asked", async () => {
    document.body.innerHTML = `<div id="a" data-x="42">hi</div>`;
    const value = expectOk(
      await run({
        steps: [{ op: "extract", sel: "#a", attr: "data-x", as: "x" }],
        args: {},
        result: { x: "${x}" },
      }),
    );

    expect(value.x).toBe("42");
  });

  it("returns the variables when no result template is given", async () => {
    document.body.innerHTML = `<div id="a">hi</div>`;
    const value = expectOk(
      await run({ steps: [{ op: "extract", sel: "#a", as: "text" }], args: { q: "ap" } }),
    );

    expect(value).toEqual({ q: "ap", text: "hi" });
  });

  it("flattens unknown variables to undefined or empty string", async () => {
    const value = expectOk(
      await run({
        steps: [],
        args: {},
        result: { whole: "${missing}", mixed: "a-${missing}-b" },
      }),
    );

    expect(value.whole).toBeUndefined();
    expect(value.mixed).toBe("a--b");
  });

  it("interpolates arrays inside a string", async () => {
    const value = expectOk(
      await run({
        steps: [],
        args: { list: ["a", "b"] },
        result: { joined: "x:${list}" },
      }),
    );

    expect(value.joined).toBe("x:a,b");
  });
});
