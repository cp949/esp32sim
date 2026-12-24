# `fast_mem` for the classic ESP32 under the WASM JIT

The follow-up to [EX282](../../experiments.md#ex282), which left WebAssembly unmeasured. The change removes the
`cfg(not(target_arch = "wasm32"))` gates, so the WASM backend gets the table the native one already had.
[results.json](results.json) has the samples, input hashes and environment.

| Program | Base, s | `fast_mem`, s | Change |
| --- | --- | --- | --- |
| integer loop | 1.584 | 0.858 | −45.8 % |
| floating point | 1.810 | 0.988 | −45.4 % |
| strings and dicts | 1.791 | 0.889 | −50.4 % |
| NeoPixel colours | 2.060 | 1.695 | −17.7 % |
| `sleep_ms(5)` blink, 60 s | 0.091 | 0.099 | +8 % |

CPU seconds per simulated second: medians of five alternating pairs, three runs for blink. Two runs of one file
differ by up to 1.5 %.

## Reproduce

Build `npm/dist/esp32sim.wasm` with `sh tools/wasm-build-host.sh` on both trees and `npm run build --prefix npm`
once. The script resolves the package by its own name, so copy it first:

```sh
cp docs/evidence/classic-fast-mem-wasm-2026-12-24/speed.ts npm/test/zz-speed.ts
node npm/test/zz-speed.ts base.wasm int 1.5     # int, float, str, neo, blink
rm npm/test/zz-speed.ts
```

It prints the CPU time, a hash of the serial, pin and LED events with their times, and the stop time. The last two
were equal between base and change in every pair.

## Limits

- One x86-64 machine under Node. No browser was timed, and other jobs ran at the start (load 7.7, then 2.1).
- The instruction count is not exported by this module; equal event times and stop times stand in for it.
- The first build of the changed module compiles larger JIT code: about 0.2 s more CPU, once per boot.
