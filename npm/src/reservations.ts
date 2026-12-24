/** 예약 콜백을 시각 순서로 부른다. 시각은 모두 사이클이다. 보드에는 하나만 맡길 수 있어 가장 이른 시각을 맡긴다. */

interface Reservation {
  readonly cycle: number;
  /** 맡긴 순서. */
  readonly order: number;
  readonly run: (cycle: number) => void;
}

export class Reservations {
  /** 이른 시각부터다. 같으면 맡긴 순서다. */
  private readonly queue: Reservation[] = [];
  private order = 0;

  /**
   * @param arm 다음에 `fire`를 부를 시각을 보드에 맡긴다. 앞에 맡긴 시각을 대신하고, `Infinity`면 지운다.
   * @param call 콜백을 부르고 오류를 붙잡는다. 여기서 던지면 남은 예약을 부르지 않는다.
   */
  constructor(private readonly arm: (cycle: number) => void, private readonly call: (cycle: number, run: () => void) => void) {}

  /** @returns 취소하는 함수. 이미 불렀거나 버려진 예약이면 아무 일도 하지 않는다. */
  add(cycle: number, run: (cycle: number) => void): () => void {
    const { queue } = this;
    const entry: Reservation = { cycle, order: this.order++, run };
    let index = queue.length;
    while (index > 0 && queue[index - 1]!.cycle > cycle) index--;
    queue.splice(index, 0, entry);
    if (index === 0) this.armNext();
    return () => {
      const found = queue.indexOf(entry);
      if (found < 0) return;
      queue.splice(found, 1);
      if (found === 0) this.armNext();
    };
  }

  /** `cycle`까지의 예약을 부른다. 부르는 동안 맡긴 것은 지난 시각이라도 다음 차례다. 지난 시각을 되풀이해 맡겨도 칩의 시간이 간다. */
  fire(cycle: number): void {
    const { queue, order } = this;
    for (;;) {
      const index = queue.findIndex((entry) => entry.cycle > cycle || entry.order < order);
      const entry = queue[index];
      if (!entry || entry.cycle > cycle) break;
      queue.splice(index, 1);
      this.call(cycle, () => entry.run(cycle));
    }
    this.armNext();
  }

  /** 남은 예약을 버린다. 칩을 버릴 때 부르므로 보드에는 알리지 않는다. */
  clear(): void {
    this.queue.length = 0;
  }

  private armNext(): void {
    this.arm(this.queue[0]?.cycle ?? Infinity);
  }
}
