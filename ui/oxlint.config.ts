import cloudflare from "@cloudflare/oxlint-config";
import { defineConfig } from "oxlint";

export default defineConfig({
  extends: [cloudflare],
  env: cloudflare.env,
  ignorePatterns: [
    ...(cloudflare.ignorePatterns ?? []),
    "dist/**",
    "playwright-report/**",
    "test-results/**",
  ],
  rules: {
    // Acuta uses SolidJS (`jsxImportSource: "solid-js"`), not React:
    // DOM attributes (`class`, `for`, SVG kebab-case), mutable element refs,
    // signal-driven setup functions, and non-hook `use*`/`create*` helpers.
    "react-hooks/rules-of-hooks": "off",
    "react/immutability": "off",
    "react/no-unknown-property": "off",
    "react/purity": "off",
    "react/refs": "off",

    // DOM/WebGPU/WASM/SolidJS <Match> boundaries use narrow type assertions
    // where runtime guards would add noise; unsafe-arg/assign/call/member/return stay on.
    "typescript/no-unsafe-type-assertion": "off",

    // SolidJS onMount/createEffect handlers capture component-scope signals
    // and cannot be hoisted to module scope.
    "unicorn/consistent-function-scoping": "off",

    // Standard DOM `instanceof HTMLElement` checks are used in event handlers.
    "@nkzw/no-instanceof": "off",

    // WebGPU, WASM exports, and Tauri/E2E window shims require `as unknown as`
    // and opaque `unknown` / `Record<string, unknown>` boundary types.
    "quality/no-chained-type-assertions": "off",
    "quality/no-unknown-returns": "off",
    "quality/no-unsafe-dictionary-type": "off",

    // Allow explicit inline return types on helper functions for readability.
    "quality/no-known-value-widening": "off",
  },
  overrides: [
    {
      files: ["**/*.test.ts"],
      rules: {
        "no-console": "off",
      },
    },
  ],
});
