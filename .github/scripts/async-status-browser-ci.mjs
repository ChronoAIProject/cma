import assert from "node:assert/strict";
import { runBrowserScenarios } from "./browser-contract-scenarios.mjs";

export const asyncStatusBrowserContract = {
  config: "e2e/async-status.config.ts",
  file: "async-status.check.ts",
  project: "chromium",
  titles: [
    "Consumer skill picker announces zero results and preserves the search tab order",
    "Agent Skills announces empty, failure, and recovered results in place",
    "Technical details announces Events loading and empty without moving dialog focus",
    "Sandbox Activity announces sync, reconnect, and completion outside its event list",
  ].flatMap((scenario) =>
    [390, 1600].flatMap((width) =>
      ["light", "dark"].map((theme) => `${scenario} (${width}px, ${theme})`),
    ),
  ),
};

if (import.meta.main) {
  const args = process.argv.slice(2);
  assert.ok(
    args.length === 0 || (args.length === 1 && args[0] === "--list"),
    "Run the entire AsyncStatus contract or use --list to check discovery",
  );
  runBrowserScenarios(asyncStatusBrowserContract, args[0] === "--list");
}
