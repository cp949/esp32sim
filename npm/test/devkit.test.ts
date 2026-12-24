/** examples/devkit-check의 프로그램을 에뮬레이터에서 돌린다. 결과를 바꾸는 변경이면 UPDATE_GOLDENS=1로 emulator.txt를 다시 만든다. */
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { test } from 'node:test';
import type { PadState } from '@cp949/esp32sim';
import { Bench, HIGH, INPUT, LOW, PULL_UP } from './bench.ts';

const DIR = new URL('../../examples/devkit-check/', import.meta.url);

test('실물 비교 프로그램의 에뮬레이터 결과가 emulator.txt와 같다', async () => {
  const bench = await Bench.boot();
  // README의 배선 두 가닥: 18과 19, 25와 34.
  const pads: Record<number, PadState> = { 18: INPUT, 19: INPUT };
  bench.parts.onPin = (pin, state) => {
    if (!(pin in pads)) return;
    pads[pin] = state;
    const both = Object.values(pads);
    const high = !both.includes(LOW) && (both.includes(HIGH) || both.includes(PULL_UP));
    bench.sim.setInput(18, high);
    bench.sim.setInput(19, high);
  };
  bench.parts.onDac = (pin, volts) => { if (pin === 25) bench.sim.setAnalogVolts(34, volts ?? 0); };

  const program = readFileSync(new URL('main.py', DIR), 'utf8');
  bench.exec(`f=open('main.py','w')\nf.write(${JSON.stringify(program)})\nf.close()`, 20);
  bench.start('import machine\nmachine.reset()');
  bench.until('CHECK end', 60);
  const result = bench.text.split(/\r?\n/).filter((line) => line.startsWith('CHECK ')).join('\n') + '\n';

  const golden = new URL('emulator.txt', DIR);
  if (process.env.UPDATE_GOLDENS === '1') writeFileSync(golden, result);
  assert.equal(result, readFileSync(golden, 'utf8'));
});
