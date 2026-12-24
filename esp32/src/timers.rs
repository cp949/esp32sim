//! Classic ESP32 timer-group layout (T0/T1 and LACT) and legacy FRC1/FRC2 timers.
//! ESP-IDF v5.5.4 components/soc/esp32/register/soc/timer_group_reg.h:
//! T0 edge/level bits 12/11 (42-53), LACT enable/direction/reload/divider (397-420),
//! alarm enable bit 10 (433-438). Legacy FRC1/FRC2 at 0x3ff4_7000: ESP-IDF v3.3, v4.4.7, v5.5.4
//! and v6.1 components/soc/esp32/include/soc/frc_timer_reg.h (unchanged across versions; IDF v3.3.x
//! esp_timer uses FRC2 in components/esp32/esp_timer_esp32.c, later IDF versions moved to LACT).
//! Timing and reset completion are inferred.
use emu_core::ClockDomain;
use esp_periph::{Device, RegRam, TimerGroup, WriteEffect};
use esp_periph::timg::Timer;

/// 타이머 그룹의 watchdog(MWDT). IDF v5.5.4 soc/esp32/register/soc/timer_group_reg.h:236-362(0x48~0x64, 값과 리셋 값),
/// hal/esp32/include/hal/mwdt_ll.h(동작 번호, 클럭은 APB). v4.4.8의 자리와 비트도 같다.
/// 단계의 시간이 지나면 정한 동작을 하고, 0부터 다시 세며 다음 단계로 간다. 넷째 다음은 첫째다. 먹이를 주면 첫째로 돌아간다.
/// FLASHBOOT_MOD_EN(부팅 중에만 도는 watchdog)과 리셋 신호의 길이는 흉내 내지 않는다.
struct Watchdog {
    config: u32,
    prescale: u32,
    hold: [u32; 4],
    key: u32,
    /// 지금 단계에서 지난 APB 클럭
    elapsed: u64,
    stage: usize,
    /// 동작 2(CPU)나 3(시스템)의 리셋을 `ClassicPeriph::tick`이 가져갈 때까지 둔다
    reset: Option<WatchdogReset>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum WatchdogReset { Cpu, System }

impl Watchdog {
    const ENABLE: u32 = 1 << 31;
    const KEY: u32 = 0x50d8_3aa1;

    fn new() -> Self {
        Self { config: 1 << 18 | 1 << 15 | 1 << 14, prescale: 1 << 16, hold: [26_000_000, 0x07ff_ffff, 0x000f_ffff, 0x000f_ffff], key: Self::KEY, elapsed: 0, stage: 0, reset: None }
    }
    fn action(&self) -> u32 { self.config >> (29 - 2 * self.stage) & 3 }
    /// 지금 단계의 길이(APB 클럭). 나눗수나 시간이 0이어도 앞으로 가게 1로 본다.
    fn length(&self) -> u64 { u64::from((self.prescale >> 16).max(1)) * u64::from(self.hold[self.stage].max(1)) }
    /// 켜져 있고 할 일이 있는 단계가 있다.
    fn armed(&self) -> bool { self.config & Self::ENABLE != 0 && self.config >> 23 & 0xff != 0 }
    fn feed(&mut self) { (self.elapsed, self.stage) = (0, 0); }
    fn read(&self, off: u32) -> u32 {
        match off { 0x48 => self.config, 0x4c => self.prescale, 0x50..=0x5c => self.hold[(off as usize - 0x50) / 4], 0x64 => self.key, _ => 0 }
    }
    fn write(&mut self, off: u32, value: u32) {
        if off == 0x64 { self.key = value; return; }
        if self.key != Self::KEY { return; }
        match off {
            0x48 => {
                if (self.config ^ value) & Self::ENABLE != 0 { self.feed(); }
                self.config = value;
            }
            0x4c => self.prescale = value,
            0x50..=0x5c => self.hold[(off as usize - 0x50) / 4] = value,
            _ => self.feed(),
        }
    }
    /// 인터럽트를 낼 단계를 지났으면 true.
    fn tick(&mut self, ticks: u64) -> bool {
        if !self.armed() || self.reset.is_some() { return false; }
        self.elapsed += ticks;
        let mut interrupt = false;
        while self.elapsed >= self.length() {
            self.elapsed -= self.length();
            let action = self.action();
            self.stage = (self.stage + 1) % 4;
            match action {
                1 => interrupt = true,
                2 => { self.reset = Some(WatchdogReset::Cpu); break; }
                3 => { self.reset = Some(WatchdogReset::System); break; }
                _ => {}
            }
        }
        interrupt
    }
    fn deadline(&self) -> Option<u64> { self.armed().then(|| self.length().saturating_sub(self.elapsed)) }
}

pub struct ClassicTimer {
    pub timer: TimerGroup,
    pub(crate) lact: Timer,
    lact_rtc: u32,
    watchdog: Watchdog,
}

impl ClassicTimer {
    pub fn new(_group: usize) -> Self {
        Self { timer: TimerGroup::new(), lact: Timer::default(), lact_rtc: 0, watchdog: Watchdog::new() }
    }

    pub(crate) fn take_watchdog_reset(&mut self) -> Option<WatchdogReset> { self.watchdog.reset.take() }

    /// RTCCALICFG1.RTC_CALI_VALUE(31:7): RTC_CALI_MAX(30:16) 주기 동안의 40 MHz 클럭 수. CLK_SEL(14:13)은 0 RTC 느린 클럭,
    /// 1 RC_FAST/256, 2 32 kHz 크리스털이다: IDF v5.5.4 soc/esp32/register/soc/timer_group_reg.h:363-405,
    /// esp_hw_support/port/esp32/rtc_time.c, soc/esp32/include/soc/clk_tree_defs.h:40(8.5 MHz). v4.4.8도 같다.
    /// 부트로더가 RC_FAST/256으로 크리스털 주파수를 알아내므로 틀리면 26 MHz로 잘못 안다(rtc_clk_init.c:140-177).
    /// 32 kHz 크리스털은 없는 것으로 본다. 0이면 IDF가 내부 클럭으로 돌아간다.
    fn calibration(&mut self) -> u32 {
        let config = self.timer.read(0x68);
        match config >> 13 & 3 {
            1 => ((u64::from(config >> 16 & 0x7fff) * 256 * self.timer.xtal_hz / 8_500_000) as u32) << 7,
            2 => 0,
            _ => self.timer.read(0x6c),
        }
    }

    // Lines follow INT_RAW and the per-timer EDGE/LEVEL_INT_EN bits; INT_ENA masks only INT_ST.
    // esp-hal 1.1.2 src/timer/timg.rs:520 says INT_ENA is ineffective on ESP32; a T0 level
    // interrupt masking test confirms this on silicon (PR #314). Edge lines and LACT extrapolate
    // the rule. IDF 5.x can mask an armed alarm with INT_ENA alone and leave the line asserted.
    fn irq_bits(&self) -> u64 {
        let pending = self.timer.int_raw;
        let mut bits = 0;
        for (n, timer) in self.timer.t.iter().enumerate() {
            if pending & (1 << n) != 0 {
                let config = timer.config;
                if config & (1 << 11) != 0 {
                    bits |= 1 << n;
                }
                if config & (1 << 12) != 0 {
                    bits |= 1 << (4 + n);
                }
            }
        }
        // WDTCONFIG0: LEVEL_INT_EN 21, EDGE_INT_EN 22. INT_ENA는 여기서도 INT_ST만 가린다.
        if pending & (1 << 2) != 0 {
            if self.watchdog.config & (1 << 21) != 0 {
                bits |= 1 << 2;
            }
            if self.watchdog.config & (1 << 22) != 0 {
                bits |= 1 << 6;
            }
        }
        if pending & (1 << 3) != 0 {
            if self.lact.config & (1 << 11) != 0 {
                bits |= 1 << 3;
            }
            if self.lact.config & (1 << 12) != 0 {
                bits |= 1 << 7;
            }
        }
        bits
    }
}

impl Device for ClassicTimer {
    fn read(&mut self, off: u32) -> u32 {
        match off {
            0x00..=0x47 => self.timer.t[(off / 0x24) as usize].read(off % 0x24),
            0x70 => self.lact.config,
            0x74 => self.lact_rtc,
            0x78..=0x94 => self.lact.read(off - 0x74),
            0x48..=0x64 => self.watchdog.read(off),
            0x6c => self.calibration(),
            0x98 => self.timer.int_ena,
            0x9c => self.timer.int_raw,
            0xa0 => self.timer.int_raw & self.timer.int_ena,
            _ => self.timer.read(off),
        }
    }

    fn write(&mut self, off: u32, value: u32) -> WriteEffect {
        match off {
            0x00..=0x47 => self.timer.t[(off / 0x24) as usize].write(off % 0x24, value, u64::MAX),
            0x48..=0x64 => self.watchdog.write(off, value),
            0x70 => self.lact.config = value,
            0x74 => self.lact_rtc = value,
            0x78..=0x94 => self.lact.write(off - 0x74, value, u64::MAX),
            0x98 => self.timer.int_ena = value,
            0xa4 => self.timer.int_raw &= !value,
            _ => self.timer.write(off, value),
        }
        WriteEffect::NONE
    }

    fn irq_sources(&self) -> u64 {
        self.irq_bits()
    }

    fn clock(&self) -> Option<ClockDomain> {
        Some(ClockDomain::Apb)
    }

    fn tick(&mut self, ticks: u64) {
        let TimerGroup { t, int_raw, .. } = &mut self.timer;
        for (i, timer) in t.iter_mut().enumerate() {
            timer.step(ticks, u64::MAX, || *int_raw |= 1 << i);
        }
        self.lact.step(ticks, u64::MAX, || *int_raw |= 1 << 3);
        if self.watchdog.tick(ticks) { *int_raw |= 1 << 2; }
    }

    fn has_deadline(&self) -> bool {
        true
    }

    fn next_deadline(&self) -> Option<u64> {
        // Timer::deadline saturates; the 64-bit counters can overflow TimerGroup's 54-bit product.
        self.timer.t.iter().chain([&self.lact]).filter_map(Timer::deadline).chain(self.watchdog.deadline()).min()
    }
}

const FRC1_MASK: u32 = 0x007f_ffff;
const FRC_ENABLE: u32 = 1 << 7;
const FRC_AUTOLOAD: u32 = 1 << 6;
const FRC_INT_STATUS: u32 = 1 << 8;

#[derive(Default, Clone, Copy)]
struct FrcCh { load: u32, count: u32, alarm: u32, ctrl: u32, prescale_acc: u64 }
impl FrcCh {
    fn div(&self) -> u64 { match (self.ctrl >> 2) & 3 { 1 => 16, 2 | 3 => 256, _ => 1 } }
    fn step_frc1(&mut self, apb_ticks: u64) -> bool {
        if self.ctrl & FRC_ENABLE == 0 { return false; }
        let div = self.div();
        self.prescale_acc += apb_ticks;
        if self.prescale_acc < div { return false; }
        let steps = self.prescale_acc / div;
        self.prescale_acc %= div;
        let first = u64::from(self.count) + 1;
        if steps < first {
            self.count -= steps as u32;
            return false;
        }
        let rem = steps - first;
        let (start, period) = if self.ctrl & FRC_AUTOLOAD != 0 { (self.load, u64::from(self.load) + 1) } else { (FRC1_MASK, 0x80_0000) };
        self.count = start - (rem % period) as u32;
        true
    }
    fn step_frc2(&mut self, apb_ticks: u64) -> bool {
        if self.ctrl & FRC_ENABLE == 0 { return false; }
        let div = self.div();
        self.prescale_acc += apb_ticks;
        if self.prescale_acc < div { return false; }
        let steps = self.prescale_acc / div;
        self.prescale_acc %= div;
        // Firing on the tick that steps off `count == alarm` leaves COUNT_REG(1) > ALARM_OVERFLOW_VAL
        // as IDF v3.3.1+ timer_overflow_happened() requires (esp_timer_esp32.c:155,164-172; v3.3:150-162).
        let first = u64::from(self.alarm.wrapping_sub(self.count)) + 1;
        if steps < first {
            self.count = self.count.wrapping_add(steps as u32);
            return false;
        }
        if self.ctrl & FRC_AUTOLOAD != 0 {
            let period = u64::from(self.alarm.wrapping_sub(self.load)) + 1;
            self.count = self.load.wrapping_add(((steps - first) % period) as u32);
        } else {
            self.count = self.count.wrapping_add(steps as u32);
        }
        true
    }
    fn deadline(&self, up: bool, pending: bool) -> Option<u64> {
        if pending || self.ctrl & FRC_ENABLE == 0 { return None; }
        let steps = if up { u64::from(self.alarm.wrapping_sub(self.count)) + 1 } else { u64::from(self.count) + 1 };
        Some(steps.saturating_mul(self.div()).saturating_sub(self.prescale_acc))
    }
}

/// Legacy FRC1 (23-bit down-counter, +0x00) and FRC2 (32-bit up-counter with alarm, +0x20) at
/// `DR_REG_FRC_TIMER_BASE` (`0x3ff4_7000`, IDF v3.3–v6.1 `soc/frc_timer_reg.h`).
/// Driven by `Peripherals::tick` from the manually scaled APB clock (`Device::clock` stays `None`).
pub struct ClassicFrc {
    t: [FrcCh; 2],
    int_bits: u8,
    active: bool,
    ram: Option<RegRam>,
}
impl Default for ClassicFrc { fn default() -> Self { Self::new() } }
impl ClassicFrc {
    pub fn new() -> Self { Self { t: [FrcCh::default(); 2], int_bits: 0, active: false, ram: None } }
    #[inline(always)]
    pub fn enabled(&self) -> bool { self.active }
    #[cold]
    pub fn tick_apb(&mut self, apb_ticks: u64) -> bool {
        let before = self.int_bits;
        self.tick(apb_ticks);
        before != self.int_bits
    }
    #[cold]
    pub fn apb_deadline_cycles(&self, apb_div: u64) -> Option<u64> {
        self.next_deadline().map(|t| t.saturating_sub(1).saturating_mul(apb_div))
    }
}
impl Device for ClassicFrc {
    fn read(&mut self, off: u32) -> u32 {
        match off {
            0x00 => self.t[0].load,
            0x04 => self.t[0].count & FRC1_MASK,
            0x08 => (self.t[0].ctrl & 0xff) | if self.int_bits & 1 != 0 { FRC_INT_STATUS } else { 0 },
            0x0c => 0,
            0x20 => self.t[1].load,
            0x24 => self.t[1].count,
            0x28 => (self.t[1].ctrl & 0xff) | if self.int_bits & 2 != 0 { FRC_INT_STATUS } else { 0 },
            0x2c => 0,
            0x30 => self.t[1].alarm,
            _ => self.ram.as_ref().map_or(0, |r| RegRam::read(r, off)),
        }
    }
    fn write(&mut self, off: u32, v: u32) -> WriteEffect {
        match off {
            0x00 => { let v = v & FRC1_MASK; self.t[0].load = v; self.t[0].count = v; self.t[0].prescale_acc = 0; }
            0x04 => {}
            0x08 => { self.t[0].ctrl = v & 0xff; self.active = (self.t[0].ctrl | self.t[1].ctrl) & FRC_ENABLE != 0; }
            0x0c => if v & 1 != 0 { self.int_bits &= !1; },
            0x20 => { self.t[1].load = v; self.t[1].count = v; self.t[1].prescale_acc = 0; }
            0x24 => {}
            0x28 => { self.t[1].ctrl = v & 0xff; self.active = (self.t[0].ctrl | self.t[1].ctrl) & FRC_ENABLE != 0; }
            0x2c => if v & 1 != 0 { self.int_bits &= !2; },
            0x30 => self.t[1].alarm = v,
            _ => RegRam::write(self.ram.get_or_insert_with(RegRam::new), off, v),
        }
        WriteEffect::NONE
    }
    #[inline(always)]
    fn irq_sources(&self) -> u64 { u64::from(self.int_bits) }
    fn tick(&mut self, apb_ticks: u64) {
        if apb_ticks == 0 || !self.active { return; }
        if self.t[0].step_frc1(apb_ticks) { self.int_bits |= 1; }
        if self.t[1].step_frc2(apb_ticks) { self.int_bits |= 2; }
    }
    fn has_deadline(&self) -> bool { true }
    fn next_deadline(&self) -> Option<u64> {
        if !self.active { return None; }
        let d0 = self.t[0].deadline(false, self.int_bits & 1 != 0);
        let d1 = self.t[1].deadline(true, self.int_bits & 2 != 0);
        d0.into_iter().chain(d1).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_classic_timers_keep_full_width_and_share_alarm_semantics() {
        for (config, load, trigger, latch, count, alarm) in [
            (0, 0x18, 0x20, 0xc, 4, 0x10),
            (0x24, 0x3c, 0x44, 0x30, 0x28, 0x34),
            (0x70, 0x8c, 0x94, 0x80, 0x78, 0x84),
        ] {
            let mut t = ClassicTimer::new(0);
            t.write(load, u32::MAX - 1);
            t.write(load + 4, 0x80000000);
            t.write(trigger, 1);
            t.write(alarm, 1);
            t.write(alarm + 4, 0x80000001);
            t.write(config, (1 << 31) | (1 << 30) | (1 << 10) | (2 << 13));
            assert_eq!(t.next_deadline(), Some(6));
            t.tick(6);
            t.write(latch, 1);
            assert_eq!(t.read(count), 1);
            assert_eq!(t.read(count + 4), 0x80000001);
            assert_ne!(t.read(0x9c), 0);
            assert_eq!(t.next_deadline(), None);
        }
    }

    #[test]
    fn rtc_보정은_고른_클럭의_주기로_센다() {
        let count = |select: u32| {
            let mut t = ClassicTimer::new(0);
            t.write(0x68, 1 << 31 | 100 << 16 | select << 13);
            assert_ne!(t.read(0x68) & 1 << 15, 0, "RDY");
            t.read(0x6c) >> 7
        };
        assert_eq!(count(0), 26_666, "RC_SLOW 150 kHz");
        assert_eq!(count(1), 120_470, "RC_FAST 8.5 MHz / 256");
        assert_eq!(count(2), 0, "32 kHz 크리스털이 없다");
    }

    /// IDF의 task watchdog과 같은 설정: 분주 40000(0.5 ms), 인터럽트 뒤 시스템 리셋.
    fn watchdog(first: u32, second: u32) -> ClassicTimer {
        let mut t = ClassicTimer::new(0);
        t.write(0x4c, 40_000 << 16);
        t.write(0x50, first);
        t.write(0x54, second);
        t.write(0x48, 1 << 31 | 1 << 29 | 3 << 27 | 1 << 21);
        t.write(0x64, 0);
        t
    }

    #[test]
    fn watchdog은_단계마다_새로_세어_인터럽트와_리셋을_낸다() {
        let mut t = watchdog(10, 20);
        assert_eq!(t.next_deadline(), Some(400_000));
        t.tick(399_999);
        assert_eq!((t.read(0x9c), t.irq_sources()), (0, 0));
        t.tick(1);
        assert_eq!((t.read(0x9c), t.irq_sources()), (1 << 2, 1 << 2));
        assert_eq!(t.next_deadline(), Some(800_000), "둘째 단계는 0부터 센다");
        t.write(0xa4, 1 << 2);
        assert_eq!(t.irq_sources(), 0);
        t.tick(799_999);
        assert_eq!(t.take_watchdog_reset(), None);
        t.tick(1);
        assert_eq!(t.take_watchdog_reset(), Some(WatchdogReset::System));
        // 한 번에 가도 두 단계를 다 지난다.
        let mut t = watchdog(10, 20);
        t.tick(5_000_000);
        assert_eq!((t.read(0x9c), t.take_watchdog_reset()), (1 << 2, Some(WatchdogReset::System)));
    }

    #[test]
    fn watchdog은_잠금을_풀고_먹이를_줘야_첫_단계로_돌아간다() {
        let mut t = watchdog(10, 20);
        t.tick(399_999);
        t.write(0x60, 1);
        t.write(0x48, 0);
        assert_eq!(t.next_deadline(), Some(1), "잠겨 있으면 먹이도 설정도 듣지 않는다");
        t.write(0x64, 0x50d8_3aa1);
        t.write(0x60, 1);
        assert_eq!(t.next_deadline(), Some(400_000));
        t.tick(400_000);
        t.write(0x60, 1);
        assert_eq!(t.next_deadline(), Some(400_000), "둘째 단계에서도 첫 단계로 돌아간다");
        let config = t.read(0x48);
        t.write(0x48, config & !(1 << 31));
        t.tick(u64::from(u32::MAX));
        assert_eq!((t.next_deadline(), t.take_watchdog_reset()), (None, None));
    }

    #[test]
    fn 할_일이_없는_watchdog과_0인_설정은_멈추지_않는다() {
        let mut t = ClassicTimer::new(0);
        assert_eq!((t.read(0x48), t.read(0x50), t.read(0x64)), (0x4_c000, 26_000_000, 0x50d8_3aa1), "리셋 값");
        t.write(0x48, 1 << 31);
        assert_eq!(t.next_deadline(), None);
        t.tick(u64::MAX);
        t.write(0x4c, 0);
        for off in (0x50..=0x5c).step_by(4) { t.write(off, 0); }
        t.write(0x48, 1 << 31 | 1 << 23 | 1 << 22);
        t.tick(1_000);
        assert_eq!(t.irq_sources(), 1 << 6, "EDGE_INT_EN");
    }

    const RUN: u32 = (1 << 31) | (1 << 30) | (2 << 13);

    /// Arms alarm 1 on each (config, alarm) timer with `int_en` (LEVEL bit 11 / EDGE bit 12),
    /// INT_ENA left 0, and runs until every alarm has fired.
    fn fire(armed: &[(u32, u32)], int_en: u32) -> ClassicTimer {
        let mut t = ClassicTimer::new(0);
        for &(config, alarm) in armed {
            t.write(alarm, 1);
            t.write(config, RUN | (1 << 10) | int_en);
        }
        for _ in 0..4 {
            if let Some(d) = t.next_deadline() { t.tick(d.max(1)); }
        }
        assert_eq!(t.next_deadline(), None, "every armed alarm fired");
        t
    }

    /// esp-hal 1.x arms a classic alarm with LEVEL_INT_EN only and never writes INT_ENA: the
    /// line follows INT_RAW and the timer's own EDGE/LEVEL_INT_EN bits, whatever INT_ENA holds.
    #[test]
    fn alarm_lines_follow_raw_status_and_int_en_bits_not_int_ena() {
        for (config, alarm, raw, level, edge) in [(0x00, 0x10, 1u32, 1u64, 1u64 << 4), (0x24, 0x34, 2, 2, 1 << 5), (0x70, 0x84, 8, 8, 1 << 7)] {
            let mut t = fire(&[(config, alarm)], 1 << 11);
            assert_eq!(t.read(0x9c), raw, "INT_RAW at {config:#x}");
            for ena in [0, raw, 0xf & !raw, 0xf] {
                t.write(0x98, ena);
                t.write(config, RUN | (1 << 11));
                assert_eq!(t.irq_sources(), level, "level line, INT_ENA {ena:#x} at {config:#x}");
                t.write(config, RUN | (1 << 12));
                assert_eq!(t.irq_sources(), edge, "edge line, INT_ENA {ena:#x} at {config:#x}");
                t.write(config, RUN | (1 << 11) | (1 << 12));
                assert_eq!(t.irq_sources(), level | edge, "both lines, INT_ENA {ena:#x} at {config:#x}");
                t.write(config, RUN);
                assert_eq!(t.irq_sources(), 0, "no line without EDGE/LEVEL_INT_EN, INT_ENA {ena:#x} at {config:#x}");
            }
            t.write(config, RUN | (1 << 11) | (1 << 12));
            t.write(0xa4, raw);
            assert_eq!((t.read(0x9c), t.irq_sources()), (0, 0), "INT_CLR with INT_ENA set at {config:#x}");
        }
    }

    /// INT_ST is INT_RAW masked by INT_ENA; INT_ENA reads back as written. Raw T0, T1 and LACT
    /// (0b1011) against every enable mask, then INT_ENA still set with the raw bits cleared.
    #[test]
    fn int_st_is_raw_masked_by_int_ena() {
        let mut t = fire(&[(0x00, 0x10), (0x24, 0x34), (0x70, 0x84)], 1 << 11);
        assert_eq!(t.read(0x9c), 0b1011);
        for ena in 0..16 {
            t.write(0x98, ena);
            assert_eq!((t.read(0x98), t.read(0xa0)), (ena, 0b1011 & ena), "INT_ENA {ena:#x}");
            assert_eq!(t.irq_sources(), 0b1011, "lines unchanged by INT_ENA {ena:#x}");
        }
        t.write(0xa4, 0b0001);
        assert_eq!((t.read(0x9c), t.read(0xa0)), (0b1010, 0b1010), "INT_CLR T0");
        t.write(0xa4, 0b1010);
        assert_eq!((t.read(0x98), t.read(0x9c), t.read(0xa0), t.irq_sources()), (0xf, 0, 0, 0), "INT_ENA set, raw clear");
    }

    #[test]
    fn far_alarms_saturate_instead_of_wrapping() {
        // Divider field 0 means 65536; 2^64 - 1 steps times that overflows u64.
        let mut t = ClassicTimer::new(0);
        for base in [0x00, 0x24, 0x74] {
            let config = if base == 0x74 { 0x70 } else { base };
            t.write(base + 0x10, u32::MAX);
            t.write(base + 0x14, u32::MAX);
            t.write(config, (1 << 31) | (1 << 30) | (1 << 10));
            assert_eq!(t.next_deadline(), Some(u64::MAX), "timer at {base:#x}");
            t.write(config, 0);
        }
    }

    #[test]
    fn frc2_counts_up_loads_immediately_and_fires_past_alarm_onto_dport_source_57() {
        // IDF v3.3.1+ esp_timer_esp32.c:103,144-172 (v3.3:150-162): LOAD=0 zeroes COUNT, ALARM_OVERFLOW_VAL=0xefffffff,
        // and the ISR requires COUNT_REG(1) > ALARM_OVERFLOW_VAL when the overflow alarm fires.
        let mut p = crate::periph::Peripherals::new([0; 6]);
        p.write32(0x3ff4_8070, 1 << 27); // PLL: 80 MHz APB (3 ref cycles/APB tick)
        p.write32(0x3ff0_0104 + 4 * 57, 9); // route ETS_TIMER2_INTR_SOURCE (57) to CPU0 line 9
        assert_eq!(p.frc.next_deadline(), None);
        assert_eq!(p.cycles_until_timer(), u32::MAX);

        let base = 0x3ff4_7000u32;
        p.write32(base + 0x20, 0xefff_fffe);
        assert_eq!(p.read32(base + 0x24), 0xefff_fffe, "LOAD_REG updates COUNT_REG immediately");
        p.write32(base + 0x24, 0); // COUNT_REG is read-only
        assert_eq!(p.read32(base + 0x24), 0xefff_fffe);
        p.write32(base + 0x30, 0xefff_ffff);
        p.write32(base + 0x28, FRC_ENABLE | 1); // prescaler /1, level int
        assert_eq!(p.frc.next_deadline(), Some(2));
        assert_eq!(p.cycles_until_timer(), 3); // (2 - 1) * 3

        assert!(!p.tick(3)); // 1 APB tick: count reaches alarm (0xefffffff), not yet stepped off
        assert_eq!(p.read32(base + 0x24), 0xefff_ffff);
        assert_eq!(p.cpu_lines(0) & (1 << 9), 0);
        assert!(p.tick(3)); // 2nd APB tick: steps off alarm to 0xf0000000 > ALARM_OVERFLOW_VAL
        assert_eq!(p.read32(base + 0x24), 0xf000_0000);
        assert_ne!(p.read32(base + 0x28) & FRC_INT_STATUS, 0);
        assert_ne!(p.cpu_lines(0) & (1 << 9), 0);
        assert_eq!(p.frc.next_deadline(), None, "pending alarm suppresses further deadlines");

        // INT_STATUS (bit 8) is read-only on CTRL writes; INT_CLR (+0x2c bit 0) clears it.
        p.write32(base + 0x28, FRC_ENABLE | FRC_AUTOLOAD | (1 << 2) | 1); // /16, autoload
        assert_ne!(p.read32(base + 0x28) & FRC_INT_STATUS, 0);
        p.write32(base + 0x2c, 1);
        assert_eq!(p.read32(base + 0x28) & FRC_INT_STATUS, 0);
        assert_eq!(p.cpu_lines(0) & (1 << 9), 0);

        // Autoload with /16 prescaler: LOAD=10, ALARM=12 -> 3 prescaled steps = 48 APB ticks per period.
        p.write32(base + 0x20, 10);
        p.write32(base + 0x30, 12);
        assert_eq!(p.frc.next_deadline(), Some(48));
        p.frc.tick(47);
        assert_eq!(p.frc.irq_sources(), 0);
        p.frc.tick(1);
        assert_eq!((p.read32(base + 0x24), p.frc.irq_sources()), (10, 2));
        // Second period and multi-period single tick pin `period = alarm - load + 1` (3, not 2).
        p.write32(base + 0x2c, 1);
        assert_eq!(p.frc.next_deadline(), Some(48));
        p.frc.tick(47);
        assert_eq!(p.frc.irq_sources(), 0);
        p.frc.tick(1);
        assert_eq!((p.read32(base + 0x24), p.frc.irq_sources()), (10, 2));
        p.write32(base + 0x2c, 1);
        p.frc.tick(48 + 32); // 1 full period + 2 prescaled steps -> count = 12 (not 10)
        assert_eq!((p.read32(base + 0x24), p.frc.irq_sources()), (12, 2));

        // Writing LOAD mid-prescaler resets `prescale_acc` so the next step is a full 16 APB ticks away.
        p.write32(base + 0x2c, 1);
        p.write32(base + 0x20, 10);
        p.frc.tick(10);
        assert_eq!((p.read32(base + 0x24), p.frc.next_deadline()), (10, Some(38)));
        p.write32(base + 0x20, 10);
        assert_eq!(p.frc.next_deadline(), Some(48));
        p.frc.tick(15);
        assert_eq!(p.read32(base + 0x24), 10, "LOAD must reset FRC2 prescaler phase");
        p.frc.tick(1);
        assert_eq!(p.read32(base + 0x24), 11);

        // /256 prescaler (both field values 2 and 3) and RegRam fallback on unmodelled offsets.
        for sel in [2u32, 3] {
            p.write32(base + 0x2c, 1);
            p.write32(base + 0x28, FRC_ENABLE | (sel << 2));
            p.write32(base + 0x20, 0);
            p.write32(base + 0x30, 0);
            assert_eq!(p.frc.next_deadline(), Some(256));
        }
        p.write32(base + 0x34, 0xdead_beef);
        assert_eq!(p.read32(base + 0x34), 0xdead_beef);
    }

    #[test]
    fn frc1_masks_23_bits_counts_down_and_matches_split_ticks() {
        let mut p = crate::periph::Peripherals::new([0; 6]);
        p.write32(0x3ff0_0104 + 4 * 56, 8); // route ETS_TIMER1_INTR_SOURCE (56) to CPU0 line 8
        let base = 0x3ff4_7000u32;
        p.write32(base, 0xffff_ff05);
        assert_eq!(p.read32(base), 0x007f_ff05, "23-bit LOAD_VALUE mask");
        assert_eq!(p.read32(base + 0x04), 0x007f_ff05);

        p.write32(base, 2);
        p.write32(base + 0x08, FRC_ENABLE | 1);
        assert_eq!(p.frc.next_deadline(), Some(3));
        p.tick(18); // XTAL default: 6 ref cycles/APB tick -> 3 APB ticks: 2 -> 1 -> 0 -> 0x7fffff
        assert_eq!(p.read32(base + 0x04), FRC1_MASK);
        assert_ne!(p.cpu_lines(0) & (1 << 8), 0);
        p.write32(base + 0x0c, 1);
        assert_eq!(p.cpu_lines(0) & (1 << 8), 0);

        // Two autoload periods under /16 and mid-prescaler LOAD reset on FRC1.
        p.write32(base + 0x08, FRC_ENABLE | FRC_AUTOLOAD | (1 << 2) | 1);
        p.write32(base, 2);
        for _ in 0..2 {
            assert_eq!(p.frc.next_deadline(), Some(48));
            p.frc.tick(47);
            assert_eq!(p.frc.irq_sources(), 0);
            p.frc.tick(1);
            assert_eq!((p.read32(base + 0x04), p.frc.irq_sources()), (2, 1));
            p.write32(base + 0x0c, 1);
        }
        p.frc.tick(10);
        assert_eq!((p.read32(base + 0x04), p.frc.next_deadline()), (2, Some(38)));
        p.write32(base, 2);
        assert_eq!(p.frc.next_deadline(), Some(48));
        p.frc.tick(15);
        assert_eq!(p.read32(base + 0x04), 2, "LOAD must reset FRC1 prescaler phase");
        p.frc.tick(1);
        assert_eq!(p.read32(base + 0x04), 1);

        // Writing CTRL with ENABLE clear on one channel must keep `active` / `frc_on` while the other runs.
        p.write32(base, 1);
        p.write32(base + 0x08, FRC_ENABLE | 1);
        p.write32(base + 0x28, 0); // FRC2 disabled while FRC1 enabled
        assert!(p.frc.enabled() && p.frc.next_deadline() == Some(2));
        assert!(p.tick(12) && p.cpu_lines(0) & (1 << 8) != 0);
        p.write32(base + 0x0c, 1);
        p.write32(0x3ff0_0104 + 4 * 57, 9);
        p.write32(base + 0x20, 5);
        p.write32(base + 0x30, 6);
        p.write32(base + 0x28, FRC_ENABLE | 1);
        p.write32(base + 0x08, 0); // FRC1 disabled while FRC2 enabled
        assert!(p.frc.enabled() && p.frc.next_deadline() == Some(2));
        assert!(p.tick(12) && p.cpu_lines(0) & (1 << 9) != 0);
        p.write32(base + 0x28, 0);
        assert!(!p.frc.enabled() && p.frc.next_deadline().is_none());

        for auto in [false, true] {
            for load in [0u32, 1, 5] {
                let ctrl = FRC_ENABLE | if auto { FRC_AUTOLOAD } else { 0 };
                for total in 1..=25u64 {
                    let mut one = ClassicFrc::new();
                    let mut step = ClassicFrc::new();
                    for f in [&mut one, &mut step] { f.write(0x08, ctrl); f.write(0x00, load); }
                    one.tick(total);
                    for _ in 0..total { step.tick(1); }
                    assert_eq!(one.read(0x04), step.read(0x04), "auto={auto} load={load} total={total}");
                    assert_eq!(one.irq_sources(), step.irq_sources(), "auto={auto} load={load} total={total}");
                }
            }
        }
    }
}
