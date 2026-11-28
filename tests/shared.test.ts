// @ts-expect-error plain JS module shared with the service worker
import { matchUrl } from "../extension/shared.js";
import { describe, expect, it } from "vitest";

const match = matchUrl as unknown as (pattern: string, url: string) => boolean;

describe("matchUrl", () => {
  it("matches the exact origin root through a trailing wildcard", () => {
    expect(match("http://127.0.0.1:8787/*", "http://127.0.0.1:8787/")).toBe(true);
  });

  it("matches nested paths", () => {
    expect(match("http://127.0.0.1:8787/*", "http://127.0.0.1:8787/shop/item/3")).toBe(true);
    expect(match("http://127.0.0.1:8787/*", "http://127.0.0.1:8787")).toBe(true);
  });

  it("rejects a different port", () => {
    expect(match("http://127.0.0.1:8787/*", "http://127.0.0.1:9999/")).toBe(false);
  });

  it("treats the wildcard as any run of characters", () => {
    expect(match("https://example.com/*/item/*", "https://example.com/shop/item/9")).toBe(true);
  });

  it("does not let regex metacharacters leak through", () => {
    expect(match("https://a.example/x", "https://aXexample/x")).toBe(false);
  });

  it("is case sensitive on the path", () => {
    expect(match("https://example.com/*", "https://EXAMPLE.com/")).toBe(false);
  });
});
