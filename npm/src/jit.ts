/** 자주 도는 게스트 코드를 wasm 모듈로 컴파일해 에뮬레이터의 함수 표에 꽂는다. `web/wasm/jit.mjs`와 같은 동작이다. */

export interface JitExports {
  readonly memory: WebAssembly.Memory;
  readonly __indirect_function_table: WebAssembly.Table;
}

/** `v128`을 돌려주는 함수 하나인 모듈. */
const SIMD_MODULE = Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11);

/** JIT이 만드는 코드는 SIMD를 쓴다. Chrome은 91부터 있다. */
export function jitSupported(): boolean {
  return WebAssembly.validate(SIMD_MODULE);
}

export function createJitImports(exports: () => JitExports, log: (message: string) => void) {
  const free: number[] = [];
  const live = new Set<number>();
  return {
    host_jit_compile(ptr: number, length: number): number {
      try {
        const { memory, __indirect_function_table: table } = exports();
        const module = new WebAssembly.Module(new Uint8Array(memory.buffer, ptr, length).slice());
        const instance = new WebAssembly.Instance(module, { env: { memory, table } });
        const slot = free.length > 0 ? free.pop()! : table.grow(1);
        table.set(slot, instance.exports.run);
        live.add(slot);
        return slot;
      } catch (error) {
        // 0이면 에뮬레이터가 이 코드를 해석해서 돈다. 게스트의 명령은 아직 하나도 돌지 않았다.
        log(`[jit] 컴파일하지 못해 해석해서 돕니다: ${error}`);
        return 0;
      }
    },
    host_jit_release(slot: number): void {
      if (!live.delete(slot)) return;
      exports().__indirect_function_table.set(slot, null);
      free.push(slot);
    },
  };
}
