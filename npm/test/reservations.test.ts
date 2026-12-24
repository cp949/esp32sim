/** 예약 콜백의 순서. 칩이 필요 없다. 실제 칩에 제때 오는지는 `contract.test.ts`가 본다. */
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { Reservations } from '../dist/reservations.js';

/** `armed`는 보드에 맡긴 시각, `errors`는 콜백이 던진 오류다. */
function make() {
  const armed: number[] = [], errors: unknown[] = [], order: string[] = [];
  const reservations = new Reservations((cycle) => armed.push(cycle), (_cycle, run) => { try { run(); } catch (error) { errors.push(error); } });
  const note = (name: string) => () => { order.push(name); };
  return { reservations, armed, errors, order, note };
}

test('시각 순서로 부르고 같은 시각이면 맡긴 순서다', () => {
  const { reservations, order, note } = make();
  for (const [cycle, name] of [[30, 'c'], [10, 'a'], [20, 'b'], [30, 'd'], [31, '뒤']] as const) reservations.add(cycle, note(name));
  reservations.fire(30);
  assert.deepEqual(order, ['a', 'b', 'c', 'd']);
  reservations.fire(31);
  assert.deepEqual(order, ['a', 'b', 'c', 'd', '뒤']);
});

test('콜백은 맡긴 시각이 아니라 부른 시각을 받는다', () => {
  const { reservations } = make();
  let at = 0;
  reservations.add(10, (cycle) => { at = cycle; });
  reservations.fire(12);
  assert.equal(at, 12);
});

test('보드에는 가장 이른 시각만 맡기고 남은 것이 없으면 Infinity다', () => {
  const { reservations, armed, note } = make();
  reservations.add(20, note('b'));
  reservations.add(30, note('c'));
  const first = reservations.add(10, note('a'));
  assert.deepEqual(armed, [20, 10], '뒤의 예약은 맡긴 시각을 바꾸지 않는다');
  first();
  assert.equal(armed.at(-1), 20);
  reservations.fire(20);
  assert.equal(armed.at(-1), 30);
  reservations.fire(30);
  assert.equal(armed.at(-1), Infinity);
});

test('취소는 그 예약만 지우고 이미 부른 예약에는 아무 일도 하지 않는다', () => {
  const { reservations, armed, order, note } = make();
  const cancelled = reservations.add(10, note('취소'));
  const late = reservations.add(20, note('콜백에서 취소'));
  const fired = reservations.add(20, note('뒤'));
  reservations.add(15, () => { order.push('b'); late(); });
  cancelled();
  reservations.fire(20);
  assert.deepEqual(order, ['b', '뒤']);
  const before = armed.length;
  for (const cancel of [cancelled, late, fired]) cancel();
  assert.equal(armed.length, before);
});

test('부르는 동안 맡긴 것은 지난 시각이라도 다음에 부른다', () => {
  const { reservations, armed, order, note } = make();
  reservations.add(10, () => { order.push('a'); reservations.add(0, note('다시')); });
  reservations.add(10, note('b'));
  reservations.fire(10);
  assert.deepEqual(order, ['a', 'b']);
  assert.equal(armed.at(-1), 0);
  reservations.fire(11);
  assert.deepEqual(order, ['a', 'b', '다시']);
});

test('콜백이 던져도 같은 시각의 다음 예약을 부른다', () => {
  const { reservations, errors, order, note } = make();
  const error = new Error('부품');
  reservations.add(10, () => { throw error; });
  reservations.add(10, note('다음'));
  reservations.fire(10);
  assert.deepEqual([errors, order], [[error], ['다음']]);
});

test('비우면 남은 예약을 부르지 않고 보드도 부르지 않는다', () => {
  const { reservations, armed, order, note } = make();
  const old = reservations.add(10, note('앞 칩'));
  const before = armed.length;
  reservations.clear();
  old();
  assert.equal(armed.length, before, '칩을 버린 뒤라 보드를 부를 수 없다');
  reservations.fire(10);
  assert.deepEqual(order, []);
});
