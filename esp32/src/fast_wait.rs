//! 시각만 보며 도는 기다림을 실행하지 않고 건너뛴다(feature `host-board`).
//!
//! MicroPython의 `sleep_ms`는 마지막 FreeRTOS 틱을 `esp_timer_get_time()`을 되풀이해 부르며 기다린다. 그 함수는 TIMG0의
//! LACT를 읽는다. 여기서는 펌웨어의 주소나 명령 모양을 보지 않고, 루프 한 바퀴를 값의 구간으로 실행해 다음을 증명한다.
//! "LACT가 `T`에 닿기 전에는 갈래가 바뀌지 않고 같은 상태로 돌아온다." 증명한 시각까지만 건너뛴다.
//!
//! - 읽는 것은 RAM, ROM, flash와 LACT뿐이다. 쓰는 것은 LACT의 UPDATE뿐이다. 다른 레지스터나 메모리 쓰기, 모르는 명령을 만나면 포기한다.
//! - 바퀴마다 달라지는 레지스터는 다시 쓰기 전에 읽거나, 새로 쓰지 않는 갈래가 하나라도 있으면 포기한다. 그래서 도는 수를 세는 루프와 지나간 조건의 흔적을 남기는 루프는 건너뛰지 않는다.
//! - 시각이 지나며 결과가 바뀌는 비교를 만나면, 나가는 비교가 아니어도 구간을 그 앞으로 줄인다. 코어는 앞 바퀴에서 읽은 시각을 든 채 멈춰 있으므로,
//!   넘어가면 그 뒤에 온 인터럽트를 옛 갈래로 처리한다. `mp_hal_delay_us`가 처리기를 부르지 않는 마지막 150 us가 그런 곳이다.
//! - 앞 바퀴와 LACT가 같은지 묻는 비교만 두 갈래를 다 돈다. 바퀴마다 어느 쪽이든 나올 수 있다.
//! - 마지막 바퀴들은 실제로 실행해 루프가 스스로 나간다.
use crate::bus::SocBus;
use xtensa_lx7::state::{ps, sr};
use xtensa_lx7::{decode, Core as _, Cpu, Insn, Op};

// TIMG0의 LACT. IDF v5.5.4 soc/esp32/register/soc/timer_group_reg.h: CONFIG 0x70(EN 31, INCREASE 30, AUTORELOAD 29, DIVIDER 28:13, ALARM_EN 10),
// LO 0x78, HI 0x7c, UPDATE 0x80. esp_timer가 쓰는 자리는 esp_timer/src/esp_timer_impl_lac.c다.
const CONFIG: u32 = 0x3ff5_f070;
const LO: u32 = 0x3ff5_f078;
const HI: u32 = 0x3ff5_f07c;
pub(crate) const UPDATE: u32 = 0x3ff5_f080;

/// 이어진 읽기로 보는 간격과 증명을 시도할 횟수. 실패하면 횟수를 늘려 보통 프로그램의 `ticks_us()`에 드는 값을 줄인다.
const POLL_GAP: u64 = 8192;
const POLLS: u32 = 3;
const POLLS_MAX: u32 = 1024;
/// 이보다 짧으면 건너뛰지 않는다(CPU 사이클).
const LEAST: u64 = 1024;
/// 한 번의 증명에 쓰는 명령과 갈래의 상한. 게스트가 무엇을 넣어도 여기서 끝난다.
const STEPS: u32 = 4096;
const FORKS: usize = 32;

/// `lo..=hi`에 든 값 하나. `id`가 같고 0이 아니면 같은 값이다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Val { lo: u32, hi: u32, id: u32 }
/// 지난 바퀴가 남긴 값. 읽거나 바퀴 끝까지 남으면 증명을 포기한다.
const STALE: Val = Val { lo: 0, hi: u32::MAX, id: u32::MAX };

impl Val {
    const ANY: Self = Self { lo: 0, hi: u32::MAX, id: 0 };
    fn exact(v: u32) -> Self { Self { lo: v, hi: v, id: 0 } }
    fn get(self) -> Option<u32> { (self.lo == self.hi).then_some(self.lo) }
    fn same(self, o: Self) -> bool { self.id != 0 && self.id == o.id }
    fn map(self, f: impl Fn(u32) -> u32) -> Self { self.get().map_or(Self::ANY, |v| Self::exact(f(v))) }
    fn zip(self, o: Self, f: impl Fn(u32, u32) -> u32) -> Self { match (self.get(), o.get()) { (Some(a), Some(b)) => Self::exact(f(a, b)), _ => Self::ANY } }
    /// 두 끝이 함께 넘치거나 함께 넘치지 않을 때만 구간이 이어진다.
    fn ends((lo, a): (u32, bool), (hi, b): (u32, bool)) -> Self { if a == b { Self { lo, hi, id: 0 } } else { Self::ANY } }
    fn add(self, o: Self) -> Self { Self::ends(self.lo.overflowing_add(o.lo), self.hi.overflowing_add(o.hi)) }
    fn sub(self, o: Self) -> Self { if self.same(o) { Self::exact(0) } else { Self::ends(self.lo.overflowing_sub(o.hi), self.hi.overflowing_sub(o.lo)) } }
    fn shr(self, n: u32) -> Self { Self { lo: self.lo >> n, hi: self.hi >> n, id: 0 } }
    /// 부호 있는 비교를 부호 없는 비교로 바꾼다.
    fn flip(self) -> Self { Self::ends((self.lo ^ 1 << 31, self.lo >> 31 != 0), (self.hi ^ 1 << 31, self.hi >> 31 != 0)) }
    fn eq(self, o: Self) -> Option<bool> {
        if self.same(o) { return Some(true); }
        if self.hi < o.lo || o.hi < self.lo { return Some(false); }
        Some(self.get()? == o.get()?)
    }
    fn less(self, o: Self) -> Option<bool> {
        if self.same(o) || self.lo >= o.hi { Some(false) } else if self.hi < o.lo { Some(true) } else { None }
    }
}

// `Path::regs`의 자리. 앞의 64개는 AR이다.
const SAR: usize = 64;
const LBEG: usize = 65;
const LEND: usize = 66;
const LCOUNT: usize = 67;

/// 실행하는 갈래 하나. FPU, 불 레지스터 등 여기 없는 상태는 읽거나 쓰는 명령을 만나면 포기하므로 바뀌지 않는다.
#[derive(Clone, Debug)]
struct Path {
    pc: u32, ps: u32, wb: u32, ws: u32, prid: u32,
    regs: [Val; 68],
    /// LACT의 LO, HI.
    latch: [Val; 2],
    /// 구간의 길이(LACT 틱).
    span: u64,
    /// 마지막으로 갈라진 비교가 뒤집히는 곳(구간의 앞에서부터, LACT 틱). 다음에 시도할 길이의 짐작일 뿐 증명에는 쓰지 않는다.
    flip: Option<u64>,
    steps: u32,
}

/// `Fork`의 둘째 값은 앞 바퀴와 LACT가 같은지 묻는 비교인가이다.
enum Next { On, Fork(Box<Path>, bool), Update }

impl Path {
    fn new(cpu: &Cpu, latch: u64) -> Self {
        let mut regs = [Val::ANY; 68];
        for (reg, &v) in regs.iter_mut().zip(cpu.ar.iter().chain([&cpu.sar, &cpu.lbeg, &cpu.lend, &cpu.lcount])) { *reg = Val::exact(v); }
        Self { pc: cpu.pc, ps: cpu.ps, wb: cpu.windowbase, ws: cpu.windowstart, prid: cpu.prid, regs, latch: Self::latched(latch, latch, 0), span: 0, flip: None, steps: 0 }
    }
    fn latched(from: u64, to: u64, id: u32) -> [Val; 2] {
        let (a, b) = ((from >> 32) as u32, (to >> 32) as u32);
        let lo = if a == b { Val { lo: from as u32, hi: to as u32, id } } else { Val { id, ..Val::ANY } };
        [lo, Val { lo: a, hi: b, id: if id == 0 { 0 } else { id + 1 } }]
    }
    fn at(&self, n: u8) -> usize { (self.wb as usize * 4 + n as usize) & 63 }
    fn reg(&self, i: usize) -> Option<Val> { Some(self.regs[i]).filter(|&v| v != STALE) }
    fn ar(&self, n: u8) -> Option<Val> { self.reg(self.at(n)) }
    fn set(&mut self, n: u8, v: Val) { let i = self.at(n); self.regs[i] = v; }
    fn live(&self, n: u32) -> bool { self.ws >> ((self.wb + n) & 15) & 1 != 0 }
    /// 주소가 정해진 읽기. 값이 시각으로만 바뀌는 곳이 아니면 `None`이다.
    fn load(&self, bus: &mut SocBus, addr: u32, size: usize) -> Option<Val> {
        match addr {
            CONFIG if size == 4 => Some(Val::exact(bus.periph.timg[0].lact.config)),
            LO if size == 4 => Some(self.latch[0]),
            HI if size == 4 => Some(self.latch[1]),
            _ => Some(Val::exact(bus.peek(addr, size)?)),
        }
    }

    /// 명령 하나. 증명할 수 없는 명령이면 `None`이다. LACT UPDATE 쓰기 앞에서는 실행하지 않고 `Update`를 준다.
    fn step(&mut self, bus: &mut SocBus) -> Option<Next> {
        use Op::*;
        self.steps += 1;
        let i = decode(self.pc, bus.peek(self.pc, 4)?.to_le_bytes());
        let (r, s, t, imm) = (i.r, i.s, i.t, i.imm as u32);
        // 창이 넘치면 예외가 나서 스택에 쓴다.
        if self.ps & (ps::WOE | ps::EXCM) == ps::WOE && (1..=u32::from(i.gpr_effects().max_ar() / 4)).any(|n| self.live(n)) { return None; }
        let next = self.pc.wrapping_add(i.len.into());
        let mut jump = None;
        match i.op {
            Nop | NopN | Isync | Rsync | Esync | Dsync | Excw | Memw | Extw => {}
            Movi => self.set(t, Val::exact(imm)),
            MoviN => self.set(s, Val::exact(imm)),
            Mov | MovN => self.set(t, self.ar(s)?),
            Add | AddN => self.set(r, self.ar(s)?.add(self.ar(t)?)),
            Addi | Addmi => self.set(t, self.ar(s)?.add(Val::exact(imm))),
            AddiN => self.set(r, self.ar(s)?.add(Val::exact(imm))),
            Sub => self.set(r, self.ar(s)?.sub(self.ar(t)?)),
            Addx2 | Addx4 | Addx8 => { let n = match i.op { Addx2 => 1, Addx4 => 2, _ => 3 }; self.set(r, self.ar(s)?.map(|v| v << n).add(self.ar(t)?)); }
            And => self.set(r, self.ar(s)?.zip(self.ar(t)?, |a, b| a & b)),
            Or => self.set(r, self.ar(s)?.zip(self.ar(t)?, |a, b| a | b)),
            Xor => self.set(r, self.ar(s)?.zip(self.ar(t)?, |a, b| a ^ b)),
            Mull => self.set(r, self.ar(s)?.zip(self.ar(t)?, u32::wrapping_mul)),
            Neg => self.set(r, self.ar(t)?.map(u32::wrapping_neg)),
            Sext => self.set(r, self.ar(s)?.map(|v| ((v << (31 - (imm & 31))) as i32 >> (31 - (imm & 31))) as u32)),
            Extui => {
                let (v, mask) = (self.ar(t)?.shr(imm & 31), if i.imm2 >= 32 { u32::MAX } else { (1 << i.imm2) - 1 });
                self.set(r, if v.lo & !mask == v.hi & !mask { Val { lo: v.lo & mask, hi: v.hi & mask, id: 0 } } else { Val { lo: 0, hi: mask, id: 0 } });
            }
            Slli => self.set(r, self.ar(s)?.map(|v| v << (imm & 31))),
            Srai => self.set(r, self.ar(t)?.map(|v| (v as i32 >> (imm & 31)) as u32)),
            Srli => self.set(r, self.ar(t)?.shr(imm & 31)),
            Ssai => self.regs[SAR] = Val::exact(imm & 31),
            Src => {
                let (hi, lo, n) = (self.ar(s)?, self.ar(t)?, self.reg(SAR)?.get()? & 63);
                // 위쪽이 하나로 정해지면 결과는 아래쪽을 따라 늘어나기만 한다.
                let v = hi.get().map(|hi| [lo.lo, lo.hi].map(|lo| ((u64::from(hi) << 32 | u64::from(lo)) >> n) as u32));
                self.set(r, v.map_or(Val::ANY, |[lo, hi]| Val { lo, hi, id: 0 }));
            }
            L32r => self.set(t, self.load(bus, imm, 4)?),
            L32i | L32iN | L32ai | L16ui | L16si | L8ui => {
                let size = match i.op { L8ui => 1, L16ui | L16si => 2, _ => 4 };
                let v = self.load(bus, self.ar(s)?.get()?.wrapping_add(imm), size)?;
                self.set(t, if i.op == L16si { v.map(|v| v as u16 as i16 as u32) } else { v });
            }
            S32i | S32iN | S32ri => { if self.ar(s)?.get()?.wrapping_add(imm) != UPDATE { return None; } return Some(Next::Update); }
            Rsil => { let old = self.ps; self.ps = old & !ps::INTLEVEL_MASK | imm & 15; self.set(t, Val::exact(old)); }
            Rsr if imm == sr::PS => self.set(t, Val::exact(self.ps)),
            Rsr if imm == sr::PRID => self.set(t, Val::exact(self.prid)),
            // `Cpu::write_sr`의 PS
            Wsr if imm == sr::PS => self.ps = self.ar(t)?.get()? & 0x0007_ff3f,
            J => jump = Some(imm),
            Jx => jump = Some(self.ar(s)?.get()?),
            Call0 | Callx0 => { jump = Some(if i.op == Call0 { imm } else { self.ar(s)?.get()? }); self.set(0, Val::exact(next)); }
            Call4 | Call8 | Call12 | Callx4 | Callx8 | Callx12 if self.ps & ps::WOE != 0 => {
                let n = match i.op { Call4 | Callx4 => 1, Call8 | Callx8 => 2, _ => 3 };
                jump = Some(if matches!(i.op, Call4 | Call8 | Call12) { imm } else { self.ar(s)?.get()? });
                self.ps = self.ps & !ps::CALLINC_MASK | n << ps::CALLINC_SHIFT;
                self.set(n as u8 * 4, Val::exact(n << 30 | next & 0x3fff_ffff));
            }
            Entry if self.ps & ps::WOE != 0 && s <= 3 => {
                let sp = self.ar(s)?.sub(Val::exact(imm));
                self.wb = (self.wb + ((self.ps & ps::CALLINC_MASK) >> ps::CALLINC_SHIFT)) & 15;
                self.ws |= 1 << self.wb;
                self.set(s, sp);
            }
            Ret | RetN => jump = Some(self.ar(0)?.get()?),
            Retw | RetwN => {
                let a0 = self.ar(0)?.get()?;
                let n = a0 >> 30;
                if self.ps & ps::WOE == 0 || n == 0 || !self.live(16 - n) { return None; }
                self.ws &= !(1 << self.wb);
                self.wb = (self.wb + 16 - n) & 15;
                self.ps = self.ps & !ps::CALLINC_MASK | n << ps::CALLINC_SHIFT;
                jump = Some(a0 & 0x3fff_ffff | self.pc & 0xc000_0000);
            }
            Loop | Loopnez | Loopgtz => {
                let n = self.ar(s)?.get()?;
                self.regs[LCOUNT] = Val::exact(n.wrapping_sub(1));
                self.regs[LBEG] = Val::exact(next);
                self.regs[LEND] = Val::exact(imm);
                if i.op == Loopnez && n == 0 || i.op == Loopgtz && n as i32 <= 0 { jump = Some(imm); }
            }
            _ => return self.branch(&i, next),
        }
        self.pc = match jump { Some(to) => to, None => self.fall(next)? };
        Some(Next::On)
    }

    /// 다음 명령으로 이어질 때의 자리. LEND면 루프의 처음으로 돌아간다.
    fn fall(&mut self, next: u32) -> Option<u32> {
        if next != self.reg(LEND)?.get()? { return Some(next); }
        let n = self.reg(LCOUNT)?.get()?;
        if n == 0 { return Some(next); }
        self.regs[LCOUNT] = Val::exact(n - 1);
        self.reg(LBEG)?.get()
    }

    fn branch(&mut self, i: &Insn, next: u32) -> Option<Next> {
        use Op::*;
        let (a, zero) = (self.ar(i.s), Val::exact(0));
        let b = match i.op {
            Beqz | BeqzN | Bnez | BnezN | Bltz | Bgez => zero,
            Beqi | Bnei | Blti | Bgei | Bltui | Bgeui => Val::exact(i.imm2 as u32),
            Bbci | Bbsi => Val::exact(1 << (i.imm2 & 31)),
            Beq | Bne | Blt | Bge | Bltu | Bgeu | Bnone | Bany | Ball | Bnall | Bbc | Bbs => self.ar(i.t)?,
            _ => return None,
        };
        let a = a?;
        // (조건, 그 조건이 거짓일 때 가는 명령인가, 견주는 두 값)
        let (holds, not, order) = match i.op {
            Beqz | BeqzN | Beqi | Beq => (a.eq(b), false, (a, b)),
            Bnez | BnezN | Bnei | Bne => (a.eq(b), true, (a, b)),
            Bltui | Bltu => (a.less(b), false, (a, b)),
            Bgeui | Bgeu => (a.less(b), true, (a, b)),
            Bltz | Blti | Blt => (a.flip().less(b.flip()), false, (a.flip(), b.flip())),
            Bgez | Bgei | Bge => (a.flip().less(b.flip()), true, (a.flip(), b.flip())),
            _ => {
                let (order, a, b) = ((a, b), a.get()?, b.get()?);
                let bit = if matches!(i.op, Bbc | Bbs) { 1 << (b & 31) } else { b };
                match i.op { Bnone | Bbc | Bbci => (Some(a & bit == 0), false, order), Bany | Bbs | Bbsi => (Some(a & bit == 0), true, order), Ball => (Some(!a & b == 0), false, order), _ => (Some(!a & b == 0), true, order) }
            }
        };
        let target = i.imm as u32;
        let Some(holds) = holds else {
            let mut other = Box::new(self.clone());
            let turn = match (order.0.get(), order.1.get()) { (None, Some(c)) => Some((order.0, c)), (Some(c), None) => Some((order.1, c)), _ => None };
            self.flip = turn.map(|(v, c)| (u128::from(self.span) * u128::from(c.saturating_sub(v.lo)) / u128::from(v.hi - v.lo)) as u64);
            self.pc = target;
            other.pc = other.fall(next)?;
            // 같다고 본 갈래에서는 두 레지스터가 한 값이다.
            let equal = matches!(i.op, Beq | Bne);
            if equal {
                let path = if not { &mut *other } else { &mut *self };
                let v = if a.id > b.id { a } else { b };
                path.set(i.s, v);
                path.set(i.t, v);
            }
            return Some(Next::Fork(other, equal && matches!((a.id, b.id), (PREV, THIS) | (THIS, PREV))));
        };
        self.pc = if holds != not { target } else { self.fall(next)? };
        Some(Next::On)
    }
}

/// 바퀴마다 달라지는 레지스터. `prev`는 앞 바퀴가 읽은 LACT의 LO를, `stale`은 읽으면 안 되는 값을 든다.
#[derive(Clone, Copy, Default, PartialEq)]
struct Vary { stale: u128, prev: u128 }
enum Round { Closed(u32), Vary(Vary), Fail(Option<u64>) }
// `Val::id`: 앞 바퀴의 LO와 이 바퀴의 LO. HI는 하나 크다.
const PREV: u32 = 1;
const THIS: u32 = 3;

/// `start`(UPDATE 쓰기 앞)에서 다음 UPDATE 쓰기까지 모든 갈래를 돈다. LACT의 값은 `from..=from + span`이다. 그 사이에 결과가 바뀌는 비교가 있으면 `Fail`이다.
/// `guess`면 `from`과 값이 같은 레지스터를 앞 바퀴의 LO로 본다. 같은 값의 상수일 수도 있으므로 이때의 `Closed`는 증명이 아니다.
/// `Closed`는 어느 갈래로 가도 `vary`만 다른 `start`로 돌아왔고 `vary`는 모두 새로 썼다는 뜻이다. 가장 긴 갈래의 명령 수를 든다.
fn round(bus: &mut SocBus, start: &Path, vary: Vary, guess: bool, from: u64, span: u64) -> Round {
    let Some(to) = from.checked_add(span) else { return Round::Fail(None) };
    let mut first = start.clone();
    let prev = Path::latched(from, to, PREV)[0];
    for (n, reg) in first.regs.iter_mut().enumerate() {
        if vary.stale >> n & 1 != 0 { *reg = STALE; } else if vary.prev >> n & 1 != 0 { *reg = prev; }
        else if guess && reg.get() == Some(from as u32) { reg.id = PREV; }
    }
    (first.span, first.steps, first.flip, first.latch) = (span, 0, None, Path::latched(from, to, THIS));
    // UPDATE 쓰기를 마친 자리에서 시작한다.
    let Some(pc) = bus.peek(start.pc, 4).and_then(|b| first.fall(start.pc.wrapping_add(decode(start.pc, b.to_le_bytes()).len.into()))) else { return Round::Fail(None) };
    first.pc = pc;
    let (mut work, mut left, mut seen, mut longest) = (vec![first], STEPS, vary, 0);
    while let Some(mut path) = work.pop() {
        loop {
            if left == 0 { return Round::Fail(None); }
            left -= 1;
            match path.step(bus) {
                Some(Next::On) => {}
                Some(Next::Fork(other, true)) if work.len() < FORKS => work.push(*other),
                Some(Next::Update) => break,
                _ => return Round::Fail(path.flip),
            }
        }
        if (path.pc, path.ps, path.wb, path.ws) != (start.pc, start.ps, start.wb, start.ws) { return Round::Fail(None); }
        longest = longest.max(path.steps);
        for (n, (a, b)) in path.regs.iter().zip(&start.regs).enumerate() {
            let bit = 1 << n;
            // 이 갈래가 쓰지 않았다. 다른 갈래로 간 바퀴를 건너뛰면 그 바퀴가 썼을 값을 잃는다.
            if *a == STALE { return Round::Fail(None); }
            if vary.stale & bit != 0 || vary.prev & bit != 0 && a.id == THIS { continue; }
            if vary.prev & bit == 0 {
                if (a.lo, a.hi) == (b.lo, b.hi) { continue; }
                if a.id == THIS && b.get() == Some(bus.periph.timg[0].lact.latch as u32) { seen.prev |= bit; continue; }
            }
            seen.stale |= bit;
        }
    }
    if seen == vary { Round::Closed(longest) } else { Round::Vary(seen) }
}

/// 지금 상태의 `cpu`가 앞으로 적어도 몇 버스 사이클 동안 시각만 보며 도는지 증명한다. `want`까지만 본다. 다른 코어는 쉬고 있어야 한다.
/// 바퀴마다 달라지는 레지스터는 모든 갈래가 이번과 앞 바퀴의 LACT만으로 새로 쓴다(`round`가 확인한다). 그래서 건너뛴 뒤 두 바퀴를 실행하면
/// 건너뛴 바퀴들의 흔적이 남지 않는다. 나가기까지 두 바퀴 넘게 남긴다.
fn prove(bus: &mut SocBus, cpu: &Cpu, want: u64) -> Option<u64> {
    let lact = &bus.periph.timg[0].lact;
    // 코어가 든 시각은 `latch`다. 거기서부터 갈래가 같아야 돌던 바퀴도 건너뛴 뒤의 바퀴와 같은 길로 간다. 되돌린 LACT면 다음 읽기를 기다린다.
    let (config, latch) = (lact.config, lact.latch);
    let read = lact.count.checked_sub(latch)?;
    // 켜져 있고 늘어나며, 알람이 값을 되돌리지 않는다.
    if config >> 30 != 3 || config & (1 << 29 | 1 << 10) == 1 << 29 | 1 << 10 { return None; }
    let tick = bus.lact_tick();
    let mut start = Path::new(cpu, latch);
    loop {
        match start.step(bus)? { Next::On if start.steps < STEPS => {} Next::Update => break, _ => return None }
    }
    let (mut span, mut vary) = ((want / tick + 2).checked_add(read)?, Vary::default());
    let mut guess = true;
    for _ in 0..8 {
        match round(bus, &start, vary, guess, latch, span) {
            Round::Closed(_) if guess => guess = false,
            Round::Closed(longest) => {
                // 이만큼 지나도 LACT는 `latch + span`을 넘지 않는다. 앞부분, 두 바퀴, 스케줄러의 한 차례를 남긴다.
                let rest = (u64::from(start.steps) + 2 * u64::from(longest) + 256) * bus.periph.cpu_scale_half() / 2;
                return (span.checked_sub(read + 1)? * tick).checked_sub(rest);
            }
            Round::Vary(more) => (vary, guess) = (more, false),
            Round::Fail(flip) => span = flip.filter(|&at| at < span)?.checked_sub(2).filter(|&at| at > 0)?,
        }
    }
    None
}

/// 증명한 기다림. 코어가 그 자리에 있고 메모리가 그대로인 동안만 쓴다.
struct Proof { until: u64, prid: u32, pc: u32, insns: u64, writes: u32 }

pub(crate) struct FastWait {
    last: u64, polls: u32, need: u32, proof: Option<Proof>,
    /// 메모리가 바뀌었을 수 있는 횟수. CPU, DMA, 호스트의 쓰기는 `SocBus::written`에서, 네이티브 JIT이 직접 쓰는 것은 `SocBus::published`에서 센다.
    pub(crate) writes: u32,
}
impl Default for FastWait { fn default() -> Self { Self { last: 0, polls: 0, need: POLLS, proof: None, writes: 0 } } }
impl FastWait {
    /// LACT UPDATE를 썼다. `esp_timer_get_time()` 한 번이다.
    pub(crate) fn polled(&mut self, now: u64) {
        self.polls = if now.saturating_sub(self.last) < POLL_GAP { self.polls.saturating_add(1) } else { 1 };
        self.last = now;
    }
}

/// `Soc::timed_wait`. 다른 코어가 쉬는 동안 `cpu`가 실행하지 않아도 되는 CPU 사이클(최대 `limit`). 0이면 실행한다.
/// 부르는 쪽이 장치의 다음 일마다 끊어 가고 그때마다 다시 부르므로, 인터럽트가 걸리거나 DMA가 RAM을 바꾸면 거기서 멈춘다.
pub(crate) fn timed_wait(bus: &mut SocBus, cpu: &Cpu, limit: u64) -> u64 {
    let (now, half) = (bus.cycles, bus.periph.cpu_scale_half());
    // 지금 마스크된 인터럽트도 루프 안에서 풀리면 바로 걸리므로 함께 본다.
    let quiet = cpu.interrupt & cpu.intenable == 0 && !cpu.irq_pending();
    let writes = bus.wait.writes;
    let left = |until: u64| {
        // 이 코어의 틱(CCOMPARE)도 넘지 않는다. 꺼진 비교기도 함께 센다.
        let timer = cpu.ccompare.iter().map(|c| u64::from(c.wrapping_sub(cpu.ccount).wrapping_sub(1)) + 1).min().unwrap_or(limit);
        ((until - now) * 2 / half).min(timer)
    };
    if let Some(p) = &bus.wait.proof {
        if quiet && now < p.until && (p.prid, p.pc, p.insns, p.writes) == (cpu.prid, cpu.pc, cpu.insn_count, writes) { return left(p.until).min(limit); }
        bus.wait.proof = None;
    }
    if bus.wait.polls < bus.wait.need || now.saturating_sub(bus.wait.last) >= POLL_GAP || !quiet || limit < LEAST { return 0; }
    bus.wait.polls = 0;
    let want = limit.saturating_mul(half) / 2;
    match prove(bus, cpu, want).map(|cycles| cycles.min(want)).filter(|&cycles| cycles * 2 / half >= LEAST) {
        Some(cycles) => {
            bus.wait.need = POLLS;
            let until = now + cycles;
            bus.wait.proof = Some(Proof { until, prid: cpu.prid, pc: cpu.pc, insns: cpu.insn_count, writes });
            left(until).min(limit)
        }
        None => { bus.wait.need = (bus.wait.need * 2).min(POLLS_MAX); 0 }
    }
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;
    use crate::board::host::{HostBoard, HostPort, HostSink, I2cOp};
    use emu_core::Bus as _;
    use esp_soc::board::PadState;
    use std::rc::Rc;

    const CODE: u32 = 0x4008_0400;
    const DATA: u32 = 0x3ffb_0000;
    /// 240 MHz, 나눗수 40이면 LACT 한 틱은 120사이클이다.
    const TICK: u64 = 120;

    // 시험 프로그램의 명령. 분기의 `to`와 자리는 바이트다.
    fn rrr(op2: u32, r: u32, s: u32, t: u32) -> u32 { op2 << 20 | r << 12 | s << 8 | t << 4 }
    fn lsai(r: u32, s: u32, t: u32, imm8: u32) -> u32 { (imm8 & 255) << 16 | r << 12 | s << 8 | t << 4 | 2 }
    fn l32i(t: u32, s: u32, off: u32) -> u32 { lsai(2, s, t, off / 4) }
    fn s32i(t: u32, s: u32, off: u32) -> u32 { lsai(6, s, t, off / 4) }
    fn addi(t: u32, s: u32, imm: i32) -> u32 { lsai(12, s, t, imm as u32) }
    fn add(r: u32, s: u32, t: u32) -> u32 { rrr(8, r, s, t) }
    fn sub(r: u32, s: u32, t: u32) -> u32 { rrr(12, r, s, t) }
    fn or(r: u32, s: u32, t: u32) -> u32 { rrr(2, r, s, t) }
    fn branch(r: u32, s: u32, t: u32, at: i32, to: i32) -> u32 { ((to - at - 4) as u32 & 255) << 16 | r << 12 | s << 8 | t << 4 | 7 }
    fn jump(at: i32, to: i32) -> u32 { ((to - at - 4) as u32 & 0x3_ffff) << 6 | 6 }
    const BLTU: u32 = 3;
    const BGEU: u32 = 11;
    const BNE: u32 = 9;
    const MEMW: u32 = 0x00_20c0;
    // 시험이 정하는 레지스터: a2 시작 시각, a3 기다릴 틱, a4 UPDATE, a5 LO, a6 DATA, a7 결과를 둘 자리.
    /// `do { UPDATE = 1; now = LO; } while (now - a2 < a3)`. 나가면 `[DATA] = now`를 쓰고 멈춰 돈다.
    fn wait_loop(extra: &[u32]) -> Vec<u32> {
        let n = extra.len() as i32 * 3;
        let mut code = vec![MEMW, s32i(3, 4, 0), l32i(8, 5, 0)];
        code.extend(extra);
        code.extend([sub(9, 8, 2), branch(BLTU, 9, 3, 12 + n, 0), s32i(8, 6, 0), jump(18 + n, 18 + n)]);
        code
    }

    struct Quiet;
    impl HostSink for Quiet {
        fn pin(&self, _: u64, _: u8, _: PadState) {}
        fn pixels(&self, _: u64, _: u8, _: &[bool]) {}
        fn due(&self, _: u64) {}
        fn i2c(&self, _: I2cOp, _: u8, _: u8, _: Option<(u8, u8)>) -> u8 { 0 }
        fn spi(&self, _: esp_soc::board::SpiPins, _: &[u8], _: &mut [u8]) {}
        fn uart(&self, _: u64, _: u64, _: Option<u32>, _: u8) {}
        fn dac(&self, _: u64, _: u8, _: Option<u32>) {}
    }

    /// 코어 0이 `code`의 앞에 선 칩. `host`가 아니면 건너뛰기가 꺼진다.
    fn chip(code: &[u32], host: bool, ticks: u32) -> (crate::Machine, Rc<HostPort>) {
        let mut m = crate::machine([0; 6], 0);
        let port = Rc::new(HostPort::default());
        m.bus.write32(0x3ff4_8070, 1 << 27).unwrap();   // PLL, 240 MHz: `board::host::tests`와 같다
        m.bus.write32(0x3ff0_003c, 2).unwrap();
        if host { m.bus.board = Box::new(HostBoard::new(port.clone(), Box::new(Quiet))); }
        m.bus.attach_board_devices();
        m.bus.write32(CONFIG, 3 << 30 | 40 << 13).unwrap();
        for (i, word) in code.iter().enumerate() { m.bus.load_bytes(CODE + 3 * i as u32, &word.to_le_bytes()[..3]).unwrap(); }
        let cpu = &mut m.cores[0];
        (cpu.pc, cpu.ps) = (CODE, 0);
        for (n, v) in [(3, ticks), (4, UPDATE), (5, LO), (6, DATA)] { cpu.set_ar(n, v); }
        (m, port)
    }
    /// `cycles`까지 `slice`씩 돌고, DATA에 값이 쓰인 때를 돌려준다(한 번에 돈 단위로 잰다).
    fn run(m: &mut crate::Machine, cycles: u64, slice: u64) {
        while m.bus.cycles < cycles { m.max_cycles = (m.bus.cycles + slice).min(cycles); m.run(u64::MAX); }
    }
    fn word(m: &mut crate::Machine, n: u32) -> u32 { m.bus.read32(DATA + 4 * n).unwrap() }
    /// 실행한 명령의 비율.
    fn busy(m: &crate::Machine) -> f64 { m.cores[0].insn_count as f64 / m.bus.cycles as f64 }

    #[test]
    fn 시각만_보는_루프는_건너뛰고_제시각에_나간다() {
        for ticks in [500, 1999, 5000, 20_000] {
            for slice in [7_777, 240_000, u64::from(u32::MAX)] {
                let mut left = [0; 2];
                for (host, left) in [false, true].into_iter().zip(&mut left) {
                    let (mut m, _) = chip(&wait_loop(&[]), host, ticks);
                    let end = u64::from(ticks) * TICK;
                    run(&mut m, end - 300, slice);
                    assert_eq!(word(&mut m, 0), 0, "일찍 나가지 않는다: {ticks} {slice} {host}");
                    assert_eq!(m.cores[0].ccount as u64, m.bus.cycles, "CCOUNT가 함께 간다");
                    if host && slice > 100_000 && ticks > 1000 { assert!(busy(&m) < 0.1, "{ticks} {slice}: {}", busy(&m)); }
                    if !host { assert_eq!(busy(&m), 1.0); }
                    run(&mut m, end + 600, slice);
                    *left = word(&mut m, 0);
                }
                let [plain, fast] = left;
                assert!(plain >= ticks && fast >= ticks && plain.abs_diff(fast) <= 3, "{ticks} {slice}: {plain} {fast}");
            }
        }
    }

    /// `extra`를 넣은 루프는 한 사이클도 건너뛰지 않고, 끈 것과 똑같이 끝난다.
    fn never_skips(name: &str, code: &[u32]) {
        let mut ends = Vec::new();
        for host in [false, true] {
            let (mut m, _) = chip(code, host, 5000);
            m.cores[0].set_ar(12, 0x3ff4_403c);   // GPIO_IN
            m.cores[0].set_ar(13, 4096);
            run(&mut m, 700_000, 240_000);
            assert_eq!(busy(&m), 1.0, "{name}");
            ends.push((m.cores[0].ar, m.cores[0].pc, m.bus.dram.clone()));
        }
        assert!(ends[0] == ends[1], "{name}");
    }

    #[test]
    fn 시각_말고_다른_일을_하는_루프는_건너뛰지_않는다() {
        never_skips("레지스터로 도는 수를 센다", &wait_loop(&[addi(10, 10, 1)]));
        never_skips("RAM으로 도는 수를 센다", &wait_loop(&[l32i(10, 6, 8), addi(10, 10, 1), s32i(10, 6, 8)]));
        never_skips("같은 값이라도 RAM에 쓴다", &wait_loop(&[s32i(3, 6, 8)]));
        never_skips("GPIO를 읽는다", &wait_loop(&[l32i(10, 12, 0)]));
        never_skips("가장 긴 간격을 잰다", &wait_loop(&[sub(11, 8, 10), or(10, 8, 8), add(14, 14, 11)]));
        // 14는 앞 바퀴와 같은 틱에서만 쓴다. bne a8, a10, 2f; or a14, a8, a8; 2: or a10, a8, a8
        never_skips("틱이 그대로일 때만 쓴다", &wait_loop(&[branch(BNE, 8, 10, 9, 15), or(14, 8, 8), or(10, 8, 8)]));
        never_skips("CCOUNT를 읽는다", &wait_loop(&[0x03 << 16 | 0xea << 8 | 10 << 4]));
    }

    #[test]
    fn 정해진_값이나_비트를_기다리는_루프는_지나치지_않는다() {
        // 나가는 조건이 `now == a3`이다. 지나치면 32비트가 한 바퀴 돌 때까지 갇힌다.
        let equal = [MEMW, s32i(3, 4, 0), l32i(8, 5, 0), sub(9, 8, 2), branch(BNE, 9, 3, 12, 0), s32i(8, 6, 0), jump(18, 18)];
        // `now & 4096`이 켜지면 나간다. BBC a9, a13은 비트 번호를 보므로 AND와 BLTU(0 < 값)를 쓴다.
        let bit = [MEMW, s32i(3, 4, 0), l32i(8, 5, 0), rrr(1, 9, 8, 13), branch(BGEU, 10, 9, 12, 0), s32i(8, 6, 0), jump(18, 18)];
        for (name, code) in [("같은 값", equal), ("비트", bit)] {
            let mut ends = Vec::new();
            for host in [false, true] {
                let (mut m, _) = chip(&code, host, 5000);
                m.cores[0].set_ar(13, 4096);
                run(&mut m, 700_000, 240_000);
                ends.push(word(&mut m, 0));
            }
            assert!(ends[0] != 0 && ends[0].abs_diff(ends[1]) <= 3, "{name}: {ends:?}");
        }
    }

    #[test]
    fn 앞_바퀴의_시각을_들고_도는_루프도_건너뛴다() {
        // IDF의 LO_START처럼 UPDATE 앞에서 읽은 값을 뒤에서 비교한다. 같으면 네 번까지 다시 읽는다.
        // l32i a10, LO; UPDATE; movi a11, 4; 1: l32i a8, LO; bne a8, a10, 2f; addi a11, -1; bnez a11, 1b; 2: ...
        let code = [
            l32i(10, 5, 0), s32i(3, 4, 0), 4 << 16 | 0xa0 << 8 | 11 << 4 | 2,
            l32i(8, 5, 0), branch(BNE, 8, 10, 12, 21), addi(11, 11, -1), ((9 - 18 - 4) as u32 & 0xfff) << 12 | 11 << 8 | 0x56,
            sub(9, 8, 2), branch(BLTU, 9, 3, 24, 0), s32i(8, 6, 0), jump(30, 30),
        ];
        let mut left = Vec::new();
        for host in [false, true] {
            let (mut m, _) = chip(&code, host, 5000);
            run(&mut m, 5000 * TICK + 900, 240_000);
            left.push(word(&mut m, 0));
            assert!(if host { busy(&m) < 0.1 } else { busy(&m) == 1.0 }, "{}", busy(&m));
        }
        assert!(left[0] >= 5000 && left[1] >= 5000 && left[0].abs_diff(left[1]) <= 3, "{left:?}");
    }

    /// `do { UPDATE = 1; now = LO; dt = now - a2; body } while (dt < 5000)`를 끈 것과 켠 것에서 돌려 나간 뒤의 a10, a15를 견준다. 켠 쪽이 실행한 명령의 비율을 준다.
    /// a12 = 3000, a13 = 500, a14 = 5000. `body`는 12바이트에서 시작한다.
    fn same_after(name: &str, body: &[u32], slice: u64) -> f64 {
        let n = 12 + 3 * body.len() as i32;
        let mut code = vec![MEMW, s32i(3, 4, 0), l32i(8, 5, 0), sub(9, 8, 2)];
        code.extend(body);
        code.extend([branch(BLTU, 9, 3, n, 0), s32i(10, 6, 0), s32i(15, 6, 4), jump(n + 9, n + 9)]);
        let (mut ends, mut work) = (Vec::new(), 0.0);
        for host in [false, true] {
            let (mut m, _) = chip(&code, host, 5000);
            for (n, v) in [(12, 3000), (13, 500), (14, 5000)] { m.cores[0].set_ar(n, v); }
            run(&mut m, 5000 * TICK + 900, slice);
            ends.push([word(&mut m, 0), word(&mut m, 1)]);
            work = busy(&m);
        }
        assert!((0..2).all(|i| ends[0][i].abs_diff(ends[1][i]) <= 3), "{name} {slice}: {ends:?}");
        work
    }

    #[test]
    fn 한_갈래에서만_쓰는_레지스터도_끈_것과_같은_값으로_남는다() {
        for slice in [240_000, u64::from(u32::MAX)] {
            same_after("if (dt < 3000) x = now", &[branch(BGEU, 9, 12, 12, 18), or(10, 8, 8)], slice);
            same_after("if (dt < 3000) x = LO", &[branch(BGEU, 9, 12, 12, 18), l32i(10, 5, 0)], slice);
            same_after("if (dt - 3000 < 500) x = 5000", &[sub(11, 9, 12), branch(BGEU, 11, 13, 15, 21), or(10, 14, 14)], slice);
            // 다른 갈래가 나중에 읽는다. a11은 4000이다.
            same_after("if (dt < 3000) x = now; if (dt >= 4000) y = x", &[branch(BGEU, 9, 12, 12, 18), or(10, 8, 8), addi(11, 12, 100), rrr(8, 11, 11, 13), rrr(8, 11, 11, 13), branch(BLTU, 9, 11, 27, 33), or(15, 10, 10)], slice);
        }
    }

    #[test]
    fn 모든_갈래에서_쓰는_레지스터는_건너뛰어도_된다() {
        // x = dt < 3000 ? now : 500
        let body = [branch(BGEU, 9, 12, 12, 21), or(10, 8, 8), jump(18, 24), or(10, 13, 13)];
        for slice in [240_000, u64::from(u32::MAX)] {
            let work = same_after("두 갈래가 모두 쓴다", &body, slice);
            assert!(work < 0.1, "{slice}: {work}");
        }
    }

    /// 앞으로만 가는 분기와 옮기기, 더하기, 빼기를 아무렇게나 섞은 루프. 갈래의 조건은 `dt`나 `dt - a12`를 500틱 단위의 값과 견준다.
    /// 앞 바퀴의 값은 `SLOTS`의 뒤쪽으로만 옮기므로 도는 수를 세지 않는다. 나간 뒤의 모든 AR이 폴링 몇 바퀴 안에서 같아야 한다.
    #[test]
    fn 아무_갈래나_섞은_루프도_끈_것과_같은_레지스터로_나간다() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut rand = move |n: u32| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed >> 16) as u32 % n };
        const SLOTS: [u32; 4] = [0, 1, 7, 10];
        let mut skipped = 0;
        for round in 0..300 {
            let mut code = vec![MEMW, s32i(3, 4, 0), l32i(8, 5, 0), sub(9, 8, 2), sub(11, 9, 12)];
            let len = 7 + rand(6) as i32;
            while (code.len() as i32) < len {
                let at = code.len() as i32;
                let slot = rand(4);
                let from = |v: u32| if v < slot { SLOTS[v as usize] } else { [8, 9, 11, 12, 13, 14, 15][v as usize % 7] };
                code.push(match rand(5) {
                    0 | 1 if at + 1 < len => branch([BLTU, BGEU][rand(2) as usize], [9, 11][rand(2) as usize], 13 + rand(3), 3 * at, 3 * (at + 2 + rand((len - at - 1) as u32) as i32)),
                    2 => add(SLOTS[slot as usize], from(rand(8)), from(rand(8))),
                    3 => sub(SLOTS[slot as usize], from(rand(8)), from(rand(8))),
                    _ => { let v = from(rand(8)); or(SLOTS[slot as usize], v, v) }
                });
            }
            code.extend([branch(BLTU, 9, 3, 3 * len, 0), jump(3 * len + 3, 3 * len + 3)]);
            let consts = [12, 13, 14, 15].map(|n| (n, 500 * (1 + rand(9))));
            let mut ends = Vec::new();
            for host in [false, true] {
                let (mut m, _) = chip(&code, host, 5000);
                for (n, v) in consts { m.cores[0].set_ar(n, v); }
                run(&mut m, 5000 * TICK + 900, 240_000);
                if host && busy(&m) < 0.5 { skipped += 1; }
                ends.push(m.cores[0].ar);
            }
            for n in 0..16 { assert!(ends[0][n].wrapping_sub(ends[1][n]).wrapping_add(24) <= 48, "{round}: a{n} {} {} {consts:?} {code:x?}", ends[0][n], ends[1][n]); }
        }
        assert!(skipped > 100, "{skipped}");
    }

    /// LACT를 `count`까지 세고 마지막으로 `latch`를 읽은 때의 `timed_wait`.
    fn ask(m: &mut crate::Machine, latch: u64, count: u64) -> u64 {
        (m.bus.periph.timg[0].lact.latch, m.bus.periph.timg[0].lact.count) = (latch, count);
        (m.bus.wait.proof, m.bus.wait.polls, m.bus.wait.need, m.bus.wait.last) = (None, POLLS, POLLS, m.bus.cycles);
        timed_wait(&mut m.bus, &m.cores[0], 1 << 21)
    }

    /// 두 갈래가 같은 상태로 돌아와도 갈래가 바뀌는 시각은 넘지 않는다. 넘으면 앞 바퀴에서 읽은 시각을 든 채 멈췄다가, 그 뒤에 온 인터럽트를 옛 갈래로 처리한다.
    #[test]
    fn 갈래가_바뀌는_시각을_넘겨_건너뛰지_않는다() {
        const BEQ: u32 = 1;
        const BLT: u32 = 2;
        const BGE: u32 = 10;
        // a9 = now - a2, a10 = a9 >> 12, a12 = 5000, a13 = 1, a14 = 0. 이름, 비교, a2, 바뀌는 시각, 바로 앞까지 건너뛰어야 하는가.
        let cases = [
            ("dt < K", (BLTU, 9, 12), 0, 5000, true), ("dt >= K", (BGEU, 9, 12), 0, 5000, true), ("K < dt", (BLTU, 12, 9), 0, 5001, true), ("K >= dt", (BGEU, 12, 9), 0, 5001, true),
            ("부호 dt < K", (BLT, 9, 12), 0, 5000, true), ("부호 dt >= K", (BGE, 9, 12), 0, 5000, true), ("부호 K < dt", (BLT, 12, 9), 0, 5001, true), ("부호 K >= dt", (BGE, 12, 9), 0, 5001, true),
            ("dt == K", (BEQ, 9, 12), 0, 5000, true), ("dt != K", (BNE, 9, 12), 0, 5000, true), ("K == dt", (BEQ, 12, 9), 0, 5000, true),
            ("dt >> 12 == 1", (BEQ, 10, 13), 0, 4096, false), ("dt >> 12 != 0", (BNE, 10, 14), 0, 4096, false),
            // 음수에서 0으로, 0xffff_ffff에서 0으로 넘어간다.
            ("부호 dt < 0", (BLT, 9, 14), 5000, 5000, false), ("감긴 dt < K", (BLTU, 9, 12), 5000, 5000, false), ("감긴 dt >= K", (BGEU, 9, 12), 5000, 5000, false),
        ];
        for (name, (op, s, t), base, at, near) in cases {
            let code = [MEMW, s32i(3, 4, 0), l32i(8, 5, 0), sub(9, 8, 2), 0x41 << 16 | 10 << 12 | 12 << 8 | 9 << 4, branch(op, s, t, 15, 21), or(11, 11, 11), jump(21, 0)];
            let (mut m, _) = chip(&code, true, 0);
            for (n, v) in [(2, base), (12, 5000), (13, 1), (14, 0)] { m.cores[0].set_ar(n, v); }
            let before = ask(&mut m, 1000, 1000);
            assert!(before <= (at - 1000) * TICK, "{name}: {before}");
            if near { assert!(before + 2000 > (at - 1000) * TICK, "{name}: {before}"); }
            assert!(ask(&mut m, 20_000, 20_000) > 1 << 20, "{name}: 지난 뒤에는 다시 건너뛴다");
            // 바뀌기 전의 시각을 읽어 두고 비교 앞에 서 있다. 지금은 이미 바뀐 뒤다.
            m.cores[0].pc = CODE + 15;
            for (n, v) in [(8, at - 10), (9, at - 10 - u64::from(base)), (10, 0)] { m.cores[0].set_ar(n, v as u32); }
            assert_eq!(ask(&mut m, at - 10, at + 10), 0, "{name}: 읽은 뒤에 바뀌었다");
        }
    }

    #[test]
    fn LACT를_되돌린_직후의_옛_시각을_새_시각으로_보지_않는다() {
        // 1: UPDATE; 앞 바퀴의 a10이 a3 이상이면 나간다; a10 = LO; j 1b. LACT를 0으로 되돌렸으므로 a10에는 되돌리기 전의 큰 값이 있다.
        let code = [s32i(3, 4, 0), branch(BGEU, 10, 3, 3, 12), l32i(10, 5, 0), jump(9, 0), s32i(3, 6, 0), jump(15, 15)];
        let (mut m, _) = chip(&code, true, 50_000);
        (m.bus.periph.timg[0].lact.latch, m.bus.periph.timg[0].lact.count) = (60_000, 0);
        m.cores[0].set_ar(10, 60_000);
        (m.bus.wait.polls, m.bus.wait.last) = (POLLS, m.bus.cycles);
        assert_eq!(timed_wait(&mut m.bus, &m.cores[0], 1 << 20), 0);
        // 되돌리지 않았으면 건너뛴다.
        (m.bus.periph.timg[0].lact.latch, m.bus.periph.timg[0].lact.count) = (100, 101);
        m.cores[0].set_ar(10, 100);
        (m.bus.wait.polls, m.bus.wait.need) = (POLLS, POLLS);
        assert!(timed_wait(&mut m.bus, &m.cores[0], 1 << 20) > LEAST);
    }

    #[test]
    fn CPU_틱_인터럽트가_같은_CCOUNT에_걸린다() {
        for host in [false, true] {
            let (mut m, _) = chip(&wait_loop(&[]), host, 20_000);
            // 레벨 1 벡터(VECBASE + 0x300, UM = 0)에서 CCOUNT를 [DATA + 4]에 남기고 멈춘다: rsr.ccount a10; s32i; j .
            let vec = 0x4008_0000;
            for (i, w) in [0x03 << 16 | 0xea << 8 | 10 << 4, s32i(10, 6, 4), jump(6, 6)].into_iter().enumerate() { m.bus.load_bytes(vec + 0x300 + 3 * i as u32, &w.to_le_bytes()[..3]).unwrap(); }
            let cpu = &mut m.cores[0];
            cpu.vecbase = vec;
            assert!(cpu.write_sr(sr::CCOMPARE0, 1_000_000).is_some());
            cpu.intenable = 1 << 6;
            run(&mut m, 1_100_000, 240_000);
            assert_eq!(word(&mut m, 1), 1_000_000, "{host}");
        }
    }

    #[test]
    fn 예약_입력의_인터럽트가_기다림을_끊는다() {
        for host in [false, true] {
            let (mut m, port) = chip(&wait_loop(&[]), host, 20_000);
            let vec = 0x4008_0000;
            for (i, w) in [0x03 << 16 | 0xea << 8 | 10 << 4, s32i(10, 6, 4), jump(6, 6)].into_iter().enumerate() { m.bus.load_bytes(vec + 0x300 + 3 * i as u32, &w.to_le_bytes()[..3]).unwrap(); }
            m.cores[0].vecbase = vec;
            m.cores[0].intenable = 1;
            // GPIO18 상승을 PRO 코어의 0번 선으로 보낸다. IDF v5.5.4 gpio_reg.h GPIO_PINn_REG 0x88 + 4n(INT_TYPE 9:7, INT_ENA의 PRO는 비트 15),
            // io_mux_reg.h FUN_IE 비트 9(GPIO18은 0x70), dport_reg.h PRO 인터럽트 맵 0x104 + 4 * 원천(GPIO는 22).
            m.bus.write32(0x3ff4_9070, 2 << 12 | 1 << 9).unwrap();
            m.bus.periph.gpio.set_input(18, false);
            m.bus.write32(0x3ff4_4088 + 4 * 18, 1 << 7 | 1 << 15).unwrap();
            for source in 0..69 { m.bus.write32(0x3ff0_0104 + 4 * source, if source == 22 { 0 } else { 16 }).unwrap(); }
            if host { port.edge(1_234_567, 18, true); } else { run(&mut m, 1_234_567, 240_000); m.bus.periph.gpio.set_input(18, true); m.bus.irq_dirty = true; }
            run(&mut m, 1_300_000, 240_000);
            let at = word(&mut m, 1);
            assert!((1_234_567..1_234_567 + 600).contains(&at), "{host}: {at}");
        }
    }

    #[test]
    fn 다른_코어가_일하면_건너뛰지_않는다() {
        let (mut m, _) = chip(&wait_loop(&[]), true, 5000);
        // DPORT_APPCPU_CTRL_A~C 0x2c, 0x30, 0x34(IDF v5.5.4 dport_reg.h): 리셋을 풀고 클럭을 켠다. 리셋 벡터 대신 `j .`에 세운다.
        m.bus.write32(0x3ff0_0030, 1).unwrap();
        m.bus.write32(0x3ff0_002c, 0).unwrap();
        m.max_cycles = 1;
        m.run(u64::MAX);
        m.bus.load_bytes(CODE + 0x100, &jump(0, 0).to_le_bytes()[..3]).unwrap();
        (m.cores[1].pc, m.cores[1].ps) = (CODE + 0x100, 0);
        run(&mut m, 400_000, 240_000);
        assert!(busy(&m) > 0.99, "{}", busy(&m));
    }

    #[test]
    fn 마스크된_인터럽트가_걸려_있으면_건너뛰지_않는다() {
        let (mut m, _) = chip(&wait_loop(&[]), true, 5000);
        (m.cores[0].ps, m.cores[0].intenable, m.cores[0].interrupt) = (3, 1 << 7, 1 << 7);
        run(&mut m, 400_000, 240_000);
        assert!(busy(&m) > 0.99, "{}", busy(&m));
    }

    #[test]
    fn RAM이_바뀌면_증명을_버린다() {
        // [DATA + 8]이 0이면 돈다. 그 밖에서 누가 쓰면 바로 나간다.
        let code = [MEMW, s32i(3, 4, 0), l32i(10, 6, 8), branch(BNE, 10, 11, 9, 15), jump(12, 0), l32i(8, 5, 0), s32i(8, 6, 0), jump(21, 21)];
        let (mut m, _) = chip(&code, true, 0);
        run(&mut m, 200_000, 50_000);
        assert!(busy(&m) < 0.2, "{}", busy(&m));
        let pc = m.cores[0].pc;
        m.bus.wait.polls = POLLS;
        m.bus.wait.last = m.bus.cycles;
        assert!(timed_wait(&mut m.bus, &m.cores[0], 1 << 20) > LEAST);
        assert!(m.bus.wait.proof.is_some());
        m.bus.write32(DATA + 8, 1).unwrap();
        assert_eq!((timed_wait(&mut m.bus, &m.cores[0], 1 << 20), m.cores[0].pc), (0, pc));
        let now = m.bus.cycles;
        run(&mut m, now + 600, 600);
        assert!(word(&mut m, 0) != 0);
    }

    #[test]
    fn 다른_코어의_JIT이_RAM에_써도_증명을_버린다() {
        // [DATA + 8]이 0이면 돈다(위 시험과 같은 루프). 다른 코어는 a3을 [a4 + 8]에 세 번 쓰고 제자리에서 돈다.
        let code = [MEMW, s32i(3, 4, 0), l32i(10, 6, 8), branch(BNE, 10, 11, 9, 15), jump(12, 0), l32i(8, 5, 0), s32i(8, 6, 0), jump(21, 21)];
        let (mut m, _) = chip(&code, true, 0);
        const AT: u32 = crate::bus::IRAM_LOW + 0x6000;
        for (i, op) in [s32i(3, 4, 8), s32i(3, 4, 8), s32i(3, 4, 8), jump(9, 9)].into_iter().enumerate() {
            for k in 0..3 { m.bus.write8(AT + 3 * i as u32 + k, (op >> (8 * k)) as u8).unwrap(); }
        }
        run(&mut m, 200_000, 50_000);
        (m.bus.wait.polls, m.bus.wait.last) = (POLLS, m.bus.cycles);
        assert!(timed_wait(&mut m.bus, &m.cores[0], 1 << 20) > LEAST);
        assert!(m.bus.wait.proof.is_some());
        // 네이티브 JIT은 인터럽트 선이 깨끗할 때 버스를 부르지 않고 쓴다.
        m.bus.irq_dirty = false;
        let other = &mut m.cores[1];
        (other.pc, other.ps, other.waiting) = (AT, 0, false);
        other.blocks.jit_enabled = true;
        other.blocks.set_jit_hot(0);
        other.set_ar(3, 1);
        other.set_ar(4, DATA);
        xtensa_lx7::block::run_block(other, &mut m.bus, 4);
        assert_eq!(word(&mut m, 2), 1);
        assert_eq!(timed_wait(&mut m.bus, &m.cores[0], 1 << 20), 0);
    }

    #[test]
    fn 이상한_LACT_설정에도_멈추지_않는다() {
        for config in [0, u32::MAX, 1 << 31, 3 << 30, 3 << 30 | 1 << 13, 3 << 30 | 0xffff << 13, 7 << 29 | 1 << 10] {
            for count in [0, u64::from(u32::MAX) - 700, u64::MAX - 700] {
                let mut ends = Vec::new();
                for host in [false, true] {
                    let (mut m, _) = chip(&wait_loop(&[]), host, 3000);
                    m.bus.write32(CONFIG, config).unwrap();
                    m.bus.periph.timg[0].lact.count = count;
                    m.cores[0].set_ar(2, count as u32);
                    run(&mut m, 500_000, 100_000);
                    ends.push(word(&mut m, 0));
                }
                assert!(ends[0].abs_diff(ends[1]) <= 90, "{config:#x} {count:#x}: {ends:x?}");
            }
        }
    }

    /// 구간으로 실행한 결과가 실제 명령의 결과를 담는지, 아무 명령과 아무 값으로 확인한다.
    #[test]
    fn 구간_실행이_실제_명령의_결과를_담는다() {
        let mut seed = 0x1234_5678_9abc_def1u64;
        let mut rand = move || { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed >> 16) as u32 };
        let (mut m, _) = chip(&[], true, 0);
        for i in 0..64 { m.bus.write32(DATA + 4 * i, rand()).unwrap(); }
        let mut ops = std::collections::HashMap::new();
        for _ in 0..1_500_000 {
            let op0 = [0, 0, 0, 1, 2, 2, 5, 6, 6, 7, 7, 8, 10, 11, 12, 13][rand() as usize & 15];
            // 드문 명령(CALLX, RET, JX와 PS, PRID의 RSR, WSR)은 따로 고른다.
            let word = match rand() & 31 {
                0 => rand() & 0xfff0,
                1 => [0x03_e600, 0x03_eb00, 0x13_e600][rand() as usize % 3] | (rand() & 15) << 4,
                _ => rand() & !15 | op0,
            };
            m.bus.load_bytes(CODE, &word.to_le_bytes()).unwrap();
            let i = decode(CODE, word.to_le_bytes());
            let exact = rand() & 1 == 0;
            let cpu = &mut m.cores[0];
            (cpu.pc, cpu.windowbase, cpu.windowstart) = (CODE, rand() & 15, rand() & 0xffff);
            cpu.windowstart |= 1 << cpu.windowbase;
            cpu.ps = ps::WOE | (rand() & 3) << 16 | rand() & 0xf | if rand() & 7 == 0 { ps::EXCM } else { 0 };
            (cpu.sar, cpu.lbeg, cpu.lend, cpu.lcount) = (rand() & 63, CODE + 64, if rand() & 3 == 0 { CODE + u32::from(i.len) } else { CODE + 99 }, rand() & 3);
            let mut path = Path::new(cpu, 0);
            for n in 0..64 {
                let v = match rand() & 7 { 0 => rand() & 15, 1 => DATA + (rand() & 0x7c), 2 => CODE + 16, 3 => (rand() & 15).wrapping_neg(), 4 => 0x8000_0000 ^ rand() & 7, _ => rand() };
                cpu.ar[n] = v;
                let reach = 1u32 << (rand() & 31);
                let (lo, hi) = (v.saturating_sub(rand() % reach), v.saturating_add(rand() % reach));
                path.regs[n] = if exact || rand() & 1 == 0 { Val::exact(v) } else { Val { lo, hi, id: 0 } };
                if n > 0 && !exact && rand() & 7 == 0 { (cpu.ar[n], path.regs[n]) = (cpu.ar[n - 1], Val { id: 9 + 2 * n as u32, ..path.regs[n - 1] }); path.regs[n - 1].id = 9 + 2 * n as u32; }
            }
            let Some(next) = path.step(&mut m.bus) else { continue };
            if matches!(next, Next::Update) { continue; }
            let forked = matches!(next, Next::Fork(..));
            let trap = cpu.step(&mut m.bus).trap();
            assert_eq!(trap, None, "{i:?}");
            *ops.entry(format!("{:?}{}", i.op, if forked { " 갈래" } else { "" })).or_insert(0) += 1;
            let holds = |p: &Path| {
                (p.pc, p.ps, p.wb, p.ws) == (cpu.pc, cpu.ps, cpu.windowbase, cpu.windowstart)
                    && p.regs.iter().zip(cpu.ar.iter().chain([&cpu.sar, &cpu.lbeg, &cpu.lend, &cpu.lcount])).all(|(v, x)| (v.lo..=v.hi).contains(x))
            };
            assert!(holds(&path) || matches!(&next, Next::Fork(p, _) if holds(p)), "{i:?} {path:?}");
            if exact { assert!(!forked && path.regs.iter().all(|v| v.lo == v.hi), "{i:?}"); }
        }
        let expect = ["Add", "AddN", "Addi", "AddiN", "Addmi", "Sub", "Addx4", "And", "Or", "Xor", "Neg", "Sext", "Extui", "Slli", "Srai", "Srli", "Src", "Ssai", "L32i", "L16si", "L8ui", "Movi", "MoviN", "MovN",
            "Rsil", "Rsr", "Wsr", "J", "Jx", "Call8", "Callx8", "Callx0", "Entry", "Retw", "RetwN", "Ret", "Loop", "Loopnez", "Loopgtz", "Beq", "Bne", "Bltu", "Bgeu", "Blt", "Bge", "Beqz", "Bnez", "Beqi", "Bltui", "Bbci", "Bbs", "Ball", "Bnall", "Bany", "Bnone",
            "Beq 갈래", "Bne 갈래", "Bltu 갈래", "Bgeu 갈래", "Blt 갈래", "Bgez 갈래", "Beqz 갈래", "Bgeui 갈래"];
        for op in expect { assert!(ops.contains_key(op), "{op}를 시험하지 못했다: {ops:?}"); }
    }
}
