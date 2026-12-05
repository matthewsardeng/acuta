#!/usr/bin/env node

import { readFileSync } from "node:fs";
import { performance } from "node:perf_hooks";
import { resolve } from "node:path";

const wasmPath = resolve(
  import.meta.dirname,
  "../../target/wasm32-unknown-unknown/release/motion_core.wasm",
);

const wasmBytes = readFileSync(wasmPath);
const { instance } = await WebAssembly.instantiate(wasmBytes, {});
const { memory, wasm_alloc_f32, wasm_free_f32, wasm_bake_1khz, wasm_hash_tracks } =
  instance.exports;

const SAMPLES_10MIN = 10 * 60 * 1000;
const ptrs = Array.from({ length: 9 }, () => wasm_alloc_f32(SAMPLES_10MIN));
const [pRx, pRy, pCx, pCy, pCa, pCs, pCamX, pCamY, pCamZ] = ptrs;

const rxView = new Float32Array(memory.buffer, pRx, SAMPLES_10MIN);
const ryView = new Float32Array(memory.buffer, pRy, SAMPLES_10MIN);
let state = 0x12345678 >>> 0;
for (let i = 0; i < SAMPLES_10MIN; i++) {
  const seg = Math.floor(i / 2500);
  const idleBlock = seg % 5 === 4;
  if (idleBlock && i > 0) {
    rxView[i] = rxView[i - 1];
    ryView[i] = ryView[i - 1];
  } else {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    const xInt = (state >>> 16) % 1920;
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    const yInt = (state >>> 16) % 1080;
    rxView[i] = xInt;
    ryView[i] = yInt;
  }
}

function runBake(len = SAMPLES_10MIN) {
  wasm_bake_1khz(
    pRx,
    pRy,
    len,
    26.0,
    10.0,
    48.0,
    3000,
    400,
    1.0,
    1.5,
    pCx,
    pCy,
    pCa,
    pCs,
    pCamX,
    pCamY,
    pCamZ,
  );
}

function hashTracks(len = SAMPLES_10MIN) {
  return BigInt.asUintN(64, wasm_hash_tracks(len, pCx, pCy, pCa, pCs, pCamX, pCamY, pCamZ));
}

runBake();
const hash = hashTracks();

const RUNS = 20;
const timesMs = [];
for (let r = 0; r < RUNS; r++) {
  const t0 = performance.now();
  runBake();
  timesMs.push(performance.now() - t0);
}
const hashAfter = hashTracks();
if (hashAfter !== hash) {
  throw new Error(`Non-deterministic WASM hash: ${hashAfter} != ${hash}`);
}

timesMs.sort((a, b) => a - b);
const min = timesMs[0];
const median = timesMs[Math.floor(RUNS / 2)];
const p95 = timesMs[Math.floor(RUNS * 0.95)];
const mean = timesMs.reduce((a, b) => a + b, 0) / RUNS;

const SAMPLES_1MIN = 60_000;
const times1m = [];
for (let r = 0; r < RUNS; r++) {
  const t0 = performance.now();
  wasm_bake_1khz(
    pRx,
    pRy,
    SAMPLES_1MIN,
    26.0,
    10.0,
    48.0,
    3000,
    400,
    1.0,
    1.5,
    pCx,
    pCy,
    pCa,
    pCs,
    pCamX,
    pCamY,
    pCamZ,
  );
  times1m.push(performance.now() - t0);
}
times1m.sort((a, b) => a - b);

for (const p of ptrs) {
  wasm_free_f32(p, SAMPLES_10MIN);
}

const result = {
  wasmBytes: wasmBytes.byteLength,
  samples10Min: SAMPLES_10MIN,
  ms10Min: {
    min: Number(min.toFixed(3)),
    median: Number(median.toFixed(3)),
    mean: Number(mean.toFixed(3)),
    p95: Number(p95.toFixed(3)),
  },
  ms1MinMedian: Number(times1m[Math.floor(RUNS / 2)].toFixed(3)),
  fnv1a64Hex: `0x${hash.toString(16).padStart(16, "0")}`,
  passTargetUnder16ms: median < 16.0,
};

console.log(JSON.stringify(result, null, 2));
