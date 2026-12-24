//! Classic ESP32 peripheral map. Shared models are adapted only where this chip's register layout
//! predates the S3/C3 layout.
//! Register sources: ESP-IDF v5.5.4 components/soc/esp32/register/soc/{dport,gpio,
//! io_mux,spi,rtc_cntl,uart,efuse}_reg.h and include/soc/hwcrypto_reg.h:43-46.
//! Adapter completion behavior is inferred;
//! no hardware timing validation is claimed.
pub use crate::crypto::{ClassicAes, ClassicRsa, ClassicSha};
use crate::{timers::{ClassicFrc, ClassicTimer, WatchdogReset}, rmt::ClassicRmt, spi::ClassicGpSpi, ledc::ClassicLedc};
use crate::adc::ClassicAdc;
use emu_core::{ClockDomain, ClockTree};
use esp_soc::board::PadState;
use esp_periph::{
    device_set, mmio, Device, DeviceSet, Dispatch, Gpio, Misc, RegRam, RtcCntl, SpiMem,
    Uart, UartLayout, WriteEffect,
};

// Stable bus-time reference. The selected CPU clock is converted to this domain;
// CCOUNT still counts CPU clocks, and APB/RTC devices keep their own clock rates.
pub const CPU_HZ: u64 = 240_000_000;
pub const PERIPH_BASE: u32 = 0x3ff0_0000;
pub const PERIPH_END: u32 = 0x3ff8_0000;
pub(crate) const NUM_SOURCES: usize = 69;

// ESP-IDF v5.5.4 components/soc/esp32/include/soc/interrupts.h:32-86.
const SRC_WIFI_MAC: usize = 0;
const SRC_TG0_T0: usize = 14;
const SRC_TG0_T1: usize = 15;
const SRC_TG0_WDT: usize = 16;
const SRC_TG0_LACT: usize = 17;
const SRC_TG1_T0: usize = 18;
const SRC_TG1_T1: usize = 19;
const SRC_TG1_WDT: usize = 20;
const SRC_TG1_LACT: usize = 21;
const SRC_GPIO: usize = 22;
const SRC_GPIO_NMI: usize = 23;
const SRC_FROM_CPU0: usize = 24;
const SRC_SPI2: usize = 30;
const SRC_SPI3: usize = 31;
const SRC_LEDC: usize = 43;
const SRC_RMT: usize = 47;
/// IDF v5.5.4 components/soc/esp32/include/soc/interrupts.h, ETS_PCNT_INTR_SOURCE.
const SRC_PCNT: usize = 48;
/// ETS_PWM0_INTR_SOURCE, ETS_PWM1_INTR_SOURCE (same header).
const SRC_PWM0: usize = 39;
const SRC_I2C0: usize = 49;
const SRC_I2C1: usize = 50;
const SRC_RSA: usize = 51;
const SRC_SPI2_DMA: usize = 53;
const SRC_SPI3_DMA: usize = 54;
const I2C_SIGNALS: [(usize, usize); 2] = [(29, 30), (95, 96)];
const SRC_UART0: usize = 34;
const SRC_UART1: usize = 35;
const SRC_UART2: usize = 36;
const SRC_RTC_CORE: usize = 46;
// IDF v5.5.4 interrupts.h:73-75,79 (v3.3 soc.h:383-384): FRC1/2 sources 56/57, edge sources 58/62.
const SRC_TIMER1: usize = 56;
const SRC_TIMER2: usize = 57;
const SRC_TG0_T0_EDGE: usize = 58;
const SRC_TG1_T0_EDGE: usize = 62;

// IDF v5.5.4 register/soc/dport_reg.h:118-141: APP CPU reset, clock and stall, bit 0.
// DPORT maps peripheral sources independently onto the PRO and APP CPU lines.
pub struct Dport {
    pub ram: RegRam,
    pub map: [[u32; NUM_SOURCES]; 2],
}
impl Dport {
    fn new() -> Self {
        let mut ram = RegRam::new();
        ram.write(0xcc, 0xfffc_e030); // IDF v5.5.4 dport_reg.h:1031-1037.
        ram.write(0x2c, 1); // APP CPU held in reset
        Self {
            ram,
            map: [[16; NUM_SOURCES]; 2],
        }
    }
    pub fn core1_control(&self) -> (bool, bool, bool) {
        (self.ram.read(0x30) & 1 != 0, self.ram.read(0x2c) & 1 != 0, self.ram.read(0x34) & 1 != 0)
    }
    pub fn cpu_lines(&self, core: usize, status: &[u32; 3]) -> u32 {
        let mut lines = 0;
        for source in 0..NUM_SOURCES {
            if status[source / 32] & (1 << (source % 32)) != 0 {
                let line = self.map[core][source];
                if line < 32 {
                    lines |= 1 << line;
                }
            }
        }
        lines
    }
}
impl Device for Dport {
    fn read(&mut self, off: u32) -> u32 {
        match off {
            0x104..=0x214 => self.map[0][((off - 0x104) / 4) as usize],
            0x218..=0x328 => self.map[1][((off - 0x218) / 4) as usize],
            0x3f0 | 0x418 => 1 << 7, // cache controller idle
            _ => self.ram.read(off),
        }
    }
    fn write(&mut self, off: u32, mut v: u32) -> WriteEffect {
        match off {
            0x104..=0x214 => self.map[0][((off - 0x104) / 4) as usize] = v & 31,
            0x218..=0x328 => self.map[1][((off - 0x218) / 4) as usize] = v & 31,
            0x40 | 0x58 => { // PRO/APP CACHE_CTRL: invalidate completes synchronously
                if v & (1 << 4) != 0 {
                    v = (v & !(1 << 4)) | (1 << 5);
                }
                self.ram.write(off, v);
            }
            _ => self.ram.write(off, v),
        }
        WriteEffect::NONE
    }
    fn irq_sources(&self) -> u64 {
        (0..4).fold(0, |bits, n| {
            bits | ((self.ram.read(0xdc + 4 * n) as u64 & 1) << n)
        })
    }
}

#[cfg(test)]
#[path = "psram_spi_tests.rs"]
mod psram_spi_tests;

pub struct ClassicSpi(pub SpiMem);
impl ClassicSpi {
    fn new(command: bool) -> Self {
        let mut s = SpiMem::new(command);
        s.enable_classic_quad();
        s.addr_msb_aligned = true;
        Self(s)
    }
    // IDF v5.5.4 soc/esp32/register/soc/spi_reg.h -> esp32s3 spi_mem_reg.h offsets:
    // RD_STATUS 0x10->0x2c, CTRL2 0x14->0x10, CLOCK 0x18->0x14, USER..MISO_DLEN 0x1c-0x2c -> 0x18-0x28,
    // W0..W15 0x80-0xbc -> 0x58-0x94. SRAM/cache registers bypass the shared
    // engine below: they must not alias its FSM/FIFO.
    fn off(off: u32) -> u32 {
        match off {
            0x10 => 0x2c,
            0x14 => 0x10,
            0x18 => 0x14,
            0x1c => 0x18,
            0x20 => 0x1c,
            0x24 => 0x20,
            0x28 => 0x24,
            0x2c => 0x28,
            0x80..=0xbc => off - 0x28,
            _ => off,
        }
    }
}
impl Device for ClassicSpi {
    fn read(&mut self, off: u32) -> u32 {
        if (0x54..=0x7c).contains(&off) { return self.0.regs.read(off); }
        self.0.read(Self::off(off))
    }
    fn write(&mut self, off: u32, v: u32) -> WriteEffect {
        if (0x54..=0x7c).contains(&off) {
            self.0.regs.write(off, v);
            return WriteEffect::NONE;
        }
        if self.0.write(Self::off(off), v) && self.0.is_spi1 {
            WriteEffect::SPI_EXEC
        } else {
            WriteEffect::NONE
        }
    }
    fn debug(&mut self, on: bool) {
        self.0.log = on;
    }
}

impl ClassicSpi {
    // IDF v5.1.4 soc/esp32/include/soc/spi_reg.h:903-1016; functional QPI
    // cache contract, not a cache-line/timing model. Delay-clock (DCLK) runs take
    // this gate too: their startup commands are decoded in esp-periph spi_mem.rs,
    // and the speed-dependent SRAM_DUMMY_CYCLELEN (bits 14-21; IDF v5.5.1
    // esp_psram/esp32/esp_psram_impl_quad.c:1107) is not checked.
    pub(crate) fn sram_cache_ready(&self, write: bool) -> bool {
        let s = self.0.regs.read(0x54);
        let command = self.0.regs.read(if write { 0x60 } else { 0x5c });
        let required = (1 << 2) | (1 << 4) | (1 << if write { 28 } else { 5 });
        self.0.regs.read(0x34) & 2 == 0
            && s & required == required && s & (1 << 1) == 0
            && (s >> 22) & 63 == 23
            && command >> 28 == 7
            && command & 0xffff == if write { 0x38 } else { 0xeb }
    }
}

// IDF v5.5.4 register/soc/io_mux_reg.h:41-66: pulls bits 7/8, input bit 9, function bits 12-14.
// Pad offsets and function selectors: io_mux_reg.h:90-359.
const IOMUX: u32 = 0x1000;
const IOMUX_OFFSETS: [u32; 40] = [
    0x44, 0x88, 0x40, 0x84, 0x48, 0x6c, 0x60, 0x64,
    0x68, 0x54, 0x58, 0x5c, 0x34, 0x38, 0x30, 0x3c,
    0x4c, 0x50, 0x70, 0x74, 0x78, 0x7c, 0x80, 0x8c,
    0x90, 0x24, 0x28, 0x2c, u32::MAX, u32::MAX, u32::MAX, u32::MAX,
    0x1c, 0x20, 0x14, 0x18, 0x04, 0x08, 0x0c, 0x10,
];

/// Pads whose IO_MUX function 0 is GPIO as function 2 is: IDF v5.5.4
/// register/soc/io_mux_reg.h:115-358, `FUNC_GPIO0_GPIO0_0` to `FUNC_GPIO39_GPIO39_0`.
/// Reset leaves them at 0. Before IDF v5.5.2 (v5.4.4 on 5.4), `gpio_set_direction` never set the
/// function; v5.5.4 gpio.c:222-229 sets 2. esp-idf-hal before 0.47 calls only that, so its
/// `PinDriver::output` on those IDFs drives them at 0; 0.47.0 gpio.rs:1074 selects 2 first.
const GPIO_AT_FUNCTION_0: u64 = 1 | 1 << 2 | 0b11 << 4 | 0xfff << 16 | 0xff << 32;

/// IO_MUX pad registers after a reset, GPIO n at index n (0 where there is no pad): FUN_DRV 2
/// (ESP32 datasheet v5.3, "Drive Strength" under Table IO_MUX), FUN_IE/WPU/WPD (bits 9/8/7)
/// from the Reset column of ESP32 TRM v5.9 Table 6.10-1, MCU_SEL 0. Silicon reads GPIO 13, 14
/// and 27 with IE alone before the bootloader runs (the table gives IE with WPD, IE with WPU and
/// nothing), and GPIO 20 and 24 as here; the ROM writes none of these
/// (docs/evidence/io-mux-reset). The ROM then changes the flash pads and U0TXD.
const IO_MUX_RESET: [u32; 40] = [
    0xb00, 0xb00, 0xa80, 0xb00, 0xa80, 0xb00, 0xb00, 0xb00, 0xb00, 0xb00, 0xb00, 0xb00, 0xa80, 0xa00, 0xa00, 0xb00,
    0xa00, 0xa00, 0xa00, 0xa00, 0xa00, 0xa00, 0xa00, 0xa00, 0x800, 0x800, 0x800, 0xa00, 0, 0, 0, 0,
    0x800, 0x800, 0x800, 0x800, 0x800, 0x800, 0x800, 0x800,
];
/// IO_MUX_PIN_CTRL after a reset, as silicon reads it (TRM v5.9 Register 6.33 gives 0).
const PIN_CTRL_RESET: u32 = 0x3ff;

#[cfg(test)]
#[path = "gpio_irq_tests.rs"]
mod gpio_irq_tests;

/// Classic GPIO and IO_MUX share pad state, so they are one device mounted at both blocks.
pub struct ClassicGpio {
    pub gpio: Gpio,
    io_mux: RegRam,
    /// Pad registers re-laid for the shared pin router: pad n at 4 + 4n, with classic MCU_SEL 2
    /// (GPIO matrix) stored as function 1 and classic function 1 as 2, as on S3/C3/C6.
    route_mux: RegRam,
    external: u64,
    signal_out: [bool; 256],
    signal_oe: [bool; 256],
    pub(crate) rtc_pads: u64,
    /// `ClassicAdc::rtc_pulls`.
    rtc_pulls: [u64; 3],
    // Derived on pad/configuration changes, never by the IRQ polling path.
    level_pins: u64,
    level_status: u64,
    irq_routes: [u64; 4],
    #[cfg(test)]
    level_refreshes: usize,
}
impl ClassicGpio {
    pub(crate) fn routes(&self) -> esp_soc::pins::PinRoutes<'_> {
        esp_soc::pins::ChipPins::ESP32.routes(&self.gpio, &self.route_mux)
    }
    fn new() -> Self {
        let (mut io_mux, mut route_mux) = (RegRam::new(), RegRam::new());
        io_mux.write(0, PIN_CTRL_RESET);
        for (pin, (&off, &v)) in IOMUX_OFFSETS.iter().zip(&IO_MUX_RESET).enumerate().filter(|(_, (&off, _))| off != u32::MAX) {
            io_mux.write(off, v);
            route_mux.write(4 + 4 * pin as u32, Self::route_value(pin, v));
        }
        let mut gpio = Self {
            gpio: Gpio::new(),
            io_mux,
            route_mux,
            external: 0,
            signal_out: [false; 256],
            signal_oe: [false; 256],
            rtc_pads: 0,
            rtc_pulls: [0; 3],
            level_pins: 0,
            level_status: 0,
            irq_routes: [0; 4],
            #[cfg(test)]
            level_refreshes: 0,
        };
        // LEDC 신호의 출력 허용은 늘 1이다(TRM v5.9 표 6.9-1의 신호 71~86은 `1'd1`). 멈춘 채널도 IDLE_LV로 핀을 몬다.
        gpio.signal_oe[71..87].fill(true);
        for pin in 0..40 { gpio.sync_pull(pin); }
        gpio.gpio.input_changes.clear();   // the levels the pulls settle are not edges
        gpio
    }
    // Classic PINn and matrix select banks precede the shared S3 offsets.
    fn gpio_off(off: u32) -> u32 {
        match off {
            0x88..=0x124 => off - 0x14,
            0x130..=0x52c => off + 0x24,
            0x530..=0x5cc => off + 0x24,
            _ => off,
        }
    }
    pub(crate) fn mux(&self, pin: usize) -> u32 {
        IOMUX_OFFSETS
            .get(pin)
            .filter(|&&off| off != u32::MAX)
            .map_or(0, |&off| self.io_mux.read(off))
    }
    /// The IO_MUX function, with function 0 on a `GPIO_AT_FUNCTION_0` pad read as the GPIO it is.
    fn function(pin: usize, v: u32) -> u32 {
        match (v >> 12) & 7 { 0 if GPIO_AT_FUNCTION_0 & (1 << pin) != 0 => 2, f => f }
    }
    fn route_value(pin: usize, v: u32) -> u32 {
        let function = match Self::function(pin, v) { 1 => 2, 2 => 1, f => f };
        (v & !(7 << 12)) | (function << 12)
    }
    pub(crate) fn matrix_pad(&self, pin: usize) -> bool {
        Self::function(pin, self.mux(pin)) == 2
    }
    pub(crate) fn direct_signal(pin: usize) -> Option<usize> {
        Some(match pin {
            2 => 13,
            4 => 12,
            12 => 9,
            13 => 10,
            14 => 8,
            15 => 11,
            5 => 68,
            18 => 63,
            19 => 64,
            21 => 66,
            22 => 67,
            23 => 65,
            _ => return None,
        })
    }
    fn direct_pin(signal: usize) -> Option<usize> {
        (0..40).find(|&pin| Self::direct_signal(pin) == Some(signal))
    }
    pub(crate) fn input_enabled(&self, pin: usize) -> bool {
        self.rtc_pads & (1 << pin) == 0 && self.mux(pin) & (1 << 9) != 0
    }
    fn driven(&self, pin: usize) -> Option<bool> {
        if pin >= 34 || self.rtc_pads & (1 << pin) != 0 {
            return None;
        }
        if (self.mux(pin) >> 12) & 7 == 1 {
            return Self::direct_signal(pin)
                .filter(|&signal| self.signal_oe[signal])
                .map(|signal| self.signal_out[signal]);
        }
        if !self.matrix_pad(pin) {
            return None;
        }
        let cfg = self.gpio.func_out_sel[pin];
        let sig = (cfg & 0x1ff) as usize;
        let gpio_oe = self.gpio.enable & (1 << pin) != 0;
        let (mut level, mut oe) = if sig == 256 {
            (self.gpio.out & (1 << pin) != 0, gpio_oe)
        } else {
            (
                *self.signal_out.get(sig)?, // 257~511은 없는 신호다
                if cfg & (1 << 10) != 0 {
                    gpio_oe
                } else {
                    self.signal_oe[sig]
                },
            )
        };
        level ^= cfg & (1 << 9) != 0;
        oe ^= cfg & (1 << 11) != 0;
        oe.then_some(level)
    }
    /// 출력이 1이지만 열린 드레인이라 선을 놓았다. 선의 값은 바깥 신호와 풀이 정한다. `driven`은 그대로 1이라 신호 연결과 보드 알림은 푸시풀과 같다.
    /// IDF v5.5.4 soc/esp32/register/soc/gpio_reg.h:325 GPIO_PIN0_PAD_DRIVER(2). GPIO 매트릭스를 거치는 출력에만 적용한다(TRM v5.9 6.3절).
    fn released(&self, pin: usize) -> bool {
        self.open_drain(pin) && self.matrix_pad(pin) && self.driven(pin) == Some(true)
    }
    fn open_drain(&self, pin: usize) -> bool { self.gpio.pin[pin] & (1 << 2) != 0 }
    /// 바깥 회로에서 본 핀의 상태(`BoardModel::pad_states`). 주변장치 신호가 핀을 몰면 `None`이다.
    /// 멈춘 LEDC 채널은 파형이 없으므로 GPIO 출력처럼 값을 준다.
    /// 256은 GPIO_OUT을 고르는 값이다: IDF v5.5.4 soc/esp32/include/soc/gpio_sig_map.h:399 SIG_GPIO_OUT_IDX.
    fn pad_state(&self, pin: usize, ledc: &ClassicLedc) -> Option<PadState> {
        let fixed = || { let signal = self.gpio.func_out_sel[pin] & 0x1ff; self.matrix_pad(pin) && (signal == 256 || ledc.stopped(signal as usize)) };
        match self.driven(pin) {
            Some(_) if !fixed() => None,
            Some(level) if !self.released(pin) => Some(if level { PadState::High } else { PadState::Low }),
            _ => Some(match self.pull_level(pin) { Some(true) => PadState::PullUp, Some(false) => PadState::PullDown, None => PadState::Input }),
        }
    }
    fn pad_level(&self, pin: usize) -> bool {
        if self.released(pin) {
            return if self.external & (1 << pin) != 0 { self.gpio.input & (1 << pin) != 0 } else { self.pull_level(pin) != Some(false) };
        }
        self.driven(pin)
            .unwrap_or(self.gpio.input & (1 << pin) != 0)
    }
    fn driven_levels(&self) -> [Option<bool>; 40] {
        std::array::from_fn(|pin| self.driven(pin))
    }
    fn note_driven(&mut self, old: [Option<bool>; 40]) {
        let mut changed = false;
        for (pin, was) in old.into_iter().enumerate() {
            let now = self.driven(pin);
            if now != was {
                self.gpio.changes.push((pin as u8, now.unwrap_or(false)));
                changed = true;
            }
        }
        if changed {
            self.refresh_level_status();
        }
    }
    fn input_word(&self) -> u64 {
        (0..40).fold(0, |word, pin| {
            word | ((self.input_enabled(pin) && self.pad_level(pin)) as u64) << pin
        })
    }
    fn refresh_level_status(&mut self) {
        #[cfg(test)]
        { self.level_refreshes += 1; }
        let mut status = 0;
        let mut pins = self.level_pins;
        while pins != 0 {
            let pin = pins.trailing_zeros() as usize;
            pins &= pins - 1;
            let typ = (self.gpio.pin[pin] >> 7) & 7;
            if self.input_enabled(pin)
                && ((typ == 4 && !self.pad_level(pin)) || (typ == 5 && self.pad_level(pin)))
            {
                status |= 1 << pin;
            }
        }
        self.level_status = status;
    }
    fn raw_status(&self) -> u64 {
        (self.gpio.status & ((1 << 40) - 1)) | self.level_status
    }
    fn irq_status(&self, core: usize, nmi: bool) -> u64 {
        let route = match (core, nmi) {
            (0, false) => 2,
            (0, true) => 3,
            (1, false) => 0,
            (1, true) => 1,
            _ => return 0,
        };
        self.raw_status() & self.irq_routes[route]
    }
    pub fn irq(&self, core: usize, nmi: bool) -> bool {
        self.irq_status(core, nmi) != 0
    }
    pub fn set_input(&mut self, pin: u8, level: bool) -> bool {
        if pin >= 40 {
            return false;
        }
        self.external |= 1 << pin;
        let status = self.gpio.status;
        let irq = self.gpio.set_input(pin, level);
        let irq = if self.rtc_pads & (1 << pin) != 0 { self.gpio.status = status; false } else { irq };
        self.refresh_level_status();
        irq
    }
    /// The pad goes straight to its pull's level, high without one: setting it high first would
    /// latch an edge a pulled-down line never makes.
    pub fn release_input(&mut self, pin: u8) {
        if pin >= 40 { return; }
        self.external &= !(1 << pin);
        self.gpio.release_input(pin);
        self.refresh_level_status();
    }
    pub fn restore_inputs(&mut self, old: &Self) {
        for pin in 0..40 { if old.external & (1 << pin) != 0 { self.set_input(pin, old.gpio.input & (1 << pin) != 0); } }
    }
    /// The level a pull holds an undriven pad at, a pull-up winning over a pull-down (IO_MUX
    /// FUN_PU bit 8, FUN_PD bit 7). `None` without a pull and on GPIO 34 and up (no pulls).
    /// RTC 패드의 풀은 RTC_IO의 RUE, RDE가 정한다: IDF v5.5.4 soc/esp32/include/soc/soc_caps.h:177-179.
    /// `gpio_config`도 IO_MUX의 풀은 그대로 두고 RTC_IO만 쓴다(esp_driver_gpio/src/gpio.c:87-156).
    /// 게스트가 아직 쓰지 않은 패드는 리셋 값이 실물과 맞는 IO_MUX를 따른다(docs/evidence/io-mux-reset).
    /// 그 패드의 RTC_IO 레지스터를 처음 쓰면 어느 비트를 바꿨든 그때부터 RTC_IO만 따른다. 읽고 고쳐 쓴 값에는 RTC_IO의 리셋 풀이 남는다.
    /// GPIO 0, 2, 4, 12, 15는 두 리셋 값이 같다. GPIO 13, 14는 다르다: IO_MUX는 풀이 없고(v1.0 실물) RTC_IO 헤더는 13이 풀다운, 14가 풀업이다.
    /// 그래서 이 둘은 첫 쓰기에서 풀이 생긴다. 실물의 RTC_IO 값은 재지 않았다.
    fn pull_level(&self, pin: usize) -> Option<bool> {
        if pin >= 34 { return None; }
        let [pads, up, down] = self.rtc_pulls.map(|bits| bits & (1 << pin) != 0);
        let cfg = self.mux(pin);
        let (up, down) = if pads { (up, down) } else { (cfg & (1 << 8) != 0, cfg & (1 << 7) != 0) };
        if up { Some(true) } else if down { Some(false) } else { None }
    }
    /// RTC_IO 쓰기나 리셋 뒤에 RTC로 넘긴 패드와 풀을 다시 읽는다.
    fn sync_rtc(&mut self, adc: &ClassicAdc) {
        self.rtc_pads = adc.rtc_pad_mask();
        self.rtc_pulls = adc.rtc_pulls();
        for pin in 0..34 { self.sync_pull(pin); }
        self.refresh_level_status();
    }
    /// The pad's pull goes to the GPIO model as a pull, as on the S3, C3 and C6, not as an
    /// external drive: an undriven pad sits at its pull's level and floats high without one
    /// (the reset's pull-down on GPIO 2, 4 and 12, then `pinMode(INPUT)`), and the guest's own
    /// output still reaches GPIO_IN edges, edge interrupts and PCNT. A board's drive wins.
    /// RTC로 넘긴 패드는 디지털 입력이 끊겨 에지 인터럽트가 없다.
    fn sync_pull(&mut self, pin: usize) {
        let pull = self.pull_level(pin);
        let status = self.gpio.status;
        self.gpio.set_pulls(pin as u8, pull == Some(true), pull == Some(false));
        if self.rtc_pads & (1 << pin) != 0 { self.gpio.status = status; }
    }
    /// Physical matrix input, retaining inversion. IDF v4.4.7 gpio_reg.h:
    /// GPIO_FUNCm_IN_SEL_CFG source bits 0..5, invert bit 6, matrix-select bit 7.
    /// Unlike the non-inverted input_pin helper, DVP data can use inversion.
    pub(crate) fn matrix_input_route(&self, signal: usize) -> Option<(u8, bool)> {
        let cfg = *self.gpio.func_in_sel.get(signal)?;
        let pin = (cfg & 0x3f) as usize;
        (cfg & (1 << 7) != 0 && pin < 40 && self.matrix_pad(pin) && self.input_enabled(pin))
            .then_some((pin as u8, cfg & (1 << 6) != 0))
    }
    pub fn input_pin(&self, signal: usize) -> Option<u8> {
        esp_soc::pins::ChipPins::ESP32.routes(&self.gpio, &self.route_mux).input_pin(signal)
            .or_else(|| Self::direct_pin(signal).filter(|&pin| (self.mux(pin) >> 12) & 7 == 1 && self.input_enabled(pin)).map(|p| p as u8))
    }
    pub(crate) fn low_outputs(&self) -> u64 {
        (0..34).filter(|&pin| self.driven(pin) == Some(false)).fold(0, |mask, pin| mask | (1 << pin))
    }
    pub fn output_pins(&self, signal: usize) -> u64 {
        (0..34).filter(|&pin| {
            let cfg = self.gpio.func_out_sel[pin];
            (self.matrix_pad(pin) && cfg & 0x3ff == signal as u32 && self.driven(pin).is_some())
                || ((self.mux(pin) >> 12) & 7 == 1 && Self::direct_signal(pin) == Some(signal))
        }).fold(0, |mask, pin| mask | (1 << pin))
    }
    /// Resolve a peripheral input routed through GPIO_FUNCm_IN_SEL_CFG.
    pub fn signal_input(&self, signal: usize) -> Option<bool> {
        if let Some(pin) = Self::direct_pin(signal) {
            if (self.mux(pin) >> 12) & 7 == 1 && self.input_enabled(pin) {
                return Some(self.pad_level(pin));
            }
        }
        let cfg = *self.gpio.func_in_sel.get(signal)?;
        if cfg & (1 << 7) == 0 {
            return None;
        }
        let source = (cfg & 0x3f) as usize;
        let level = match source {
            0x30 => false,
            0x38 => true,
            pin @ 0..=39 if self.matrix_pad(pin) && self.input_enabled(pin) => self.pad_level(pin),
            _ => return None,
        };
        Some(level ^ (cfg & (1 << 6) != 0))
    }
    /// Set one peripheral output and its output-enable signal for GPIO matrix routing.
    pub fn set_output_signal(&mut self, signal: usize, level: bool, enable: bool) {
        if signal >= self.signal_out.len() {
            return;
        }
        let old = self.driven_levels();
        self.signal_out[signal] = level;
        self.signal_oe[signal] = enable;
        self.note_driven(old);
    }
    pub fn output_pin(&self, signal: usize) -> Option<(u8, bool)> {
        let pins = self.output_pins(signal) | self.output_pins(signal | (1 << 9));
        if pins == 0 { return None; }
        let pin = pins.trailing_zeros() as u8;
        Some((pin, self.gpio.func_out_sel[pin as usize] & (1 << 9) != 0))
    }
}
impl Device for ClassicGpio {
    fn read(&mut self, off: u32) -> u32 {
        if off >= IOMUX {
            return self.io_mux.read(off - IOMUX);
        }
        match off {
            0x3c => self.input_word() as u32,
            0x40 => (self.input_word() >> 32) as u32,
            0x44 => self.raw_status() as u32,
            0x50 => (self.raw_status() >> 32) as u32,
            0x60 => self.irq_status(1, false) as u32,
            0x64 => self.irq_status(1, true) as u32,
            0x68 => self.irq_status(0, false) as u32,
            0x6c => self.irq_status(0, true) as u32,
            0x74 => (self.irq_status(1, false) >> 32) as u32,
            0x78 => (self.irq_status(1, true) >> 32) as u32,
            0x7c => (self.irq_status(0, false) >> 32) as u32,
            0x80 => (self.irq_status(0, true) >> 32) as u32,
            _ => self.gpio.read(Self::gpio_off(off)),
        }
    }
    fn write(&mut self, off: u32, v: u32) -> WriteEffect {
        let old = self.driven_levels();
        if off >= IOMUX {
            let off = off - IOMUX;
            self.io_mux.write(off, v);
            if let Some(pin) = IOMUX_OFFSETS.iter().position(|&candidate| candidate == off) {
                self.route_mux.write(4 + 4 * pin as u32, Self::route_value(pin, v));
                self.sync_pull(pin);
                self.refresh_level_status();
            }
        } else {
            let pending = self.gpio.changes.len();
            // Translation stays inside the 4 KiB GPIO window. Make that bound
            // explicit so shared Gpio::write retains fixed-chip register indexing.
            let translated = Self::gpio_off(off) & 0xfff;
            self.gpio.write(translated, v);
            self.gpio.changes.truncate(pending);
            self.gpio.out &= (1 << 40) - 1;
            self.gpio.enable &= (1 << 34) - 1;
            self.gpio.status &= (1 << 40) - 1;
            // Shared GPIO output/enable writes also resolve the fallback input
            // word, even when IO_MUX does not select a driven digital output.
            if matches!(translated, 0x4 | 0x8 | 0xc | 0x10 | 0x14 | 0x18 | 0x20 | 0x24 | 0x28 | 0x2c | 0x30 | 0x34) {
                self.refresh_level_status();
            }
            if (0x74..=0x110).contains(&translated) {
                let pin = ((translated - 0x74) / 4) as usize;
                let bit = 1u64 << pin;
                let cfg = self.gpio.pin[pin];
                self.level_pins = (self.level_pins & !bit)
                    | if matches!((cfg >> 7) & 7, 4 | 5) { bit } else { 0 };
                // IDF v5.5.4 components/soc/esp32/register/soc/gpio_reg.h:303,322:
                // INT_ENA bits 13..17, INT_TYPE bits 7..9; identical in v4.4.7
                // components/soc/esp32/include/soc/gpio_reg.h:311,330.
                // Preserve the existing model's
                // APP/APP_NMI/PRO/PRO_NMI routes (bits 13..16).
                // INT_ENA stays independent of INT_TYPE: software-set pending
                // bits remain visible with type 0, as before.
                for (route, mask) in self.irq_routes.iter_mut().enumerate() {
                    *mask = (*mask & !bit) | if cfg & (1 << (13 + route)) != 0 { bit } else { 0 };
                }
                self.refresh_level_status();
            }
        }
        self.note_driven(old);
        WriteEffect::NONE
    }
}

// The classic UART adds UART_MEM_RX_STATUS (uart_reg.h, UART_MEM_RX_STATUS_REG at 0x60):
// bits 13-23 hold the receive FIFO write pointer, modelled as the queued count mod 128.
/// `.1` is the autobaud edge count: edges the detector has measured since it was enabled. Latched like the
/// silicon's counters: it keeps its value after the ROM's receive interrupt has drained the FIFO, and clears when the
/// detector is disabled. `.2` is set while software has cleared TX_DONE and nothing has been transmitted since.
/// `.3` holds newly enabled INT_ENA bits: INT_ST shows them, the CPU line not until the bus releases them
/// (`bus::ENA_HOLD`).
/// Host bytes that do not fit the 128-byte FIFO wait in the shared `Uart`'s queue (`Uart::host_input_queued`).
/// (A tuple struct, so existing `uart.0` callers keep working.)
pub struct ClassicUart(pub Uart, u32, bool, u32);
impl ClassicUart {
    const MEM_RX_STATUS: u32 = 0x60;
    // The UART's baud-rate auto-detector, which the mask ROM's download boot depends on. `UartConnCheck` calls
    // `uart_baudrate_detect`, which sets UART_AUTOBAUD_EN (+0x18 bit 0), spins until UART_RXD_CNT (+0x30) exceeds 127,
    // then reads UART_LOWPULSE (+0x28) and UART_HIGHPULSE (+0x2c) and returns a divisor of
    // ((high + low) << 3) + 144 in 1/16ths, which it hands to uart_div_modify. On silicon the counters measure the
    // host's sync pattern (esptool sends 0x55 bytes). Bytes injected by the host have no bit timing, so the counters
    // would stay 0 and the ROM would wait forever; instead, while the detector is on and bytes are pending, report
    // about 9 edges per byte, latched until the detector is disabled, and pulse widths for the UART's current baud
    // (115200 before the ROM has set one).
    const AUTOBAUD: u32 = 0x18;
    const LOWPULSE: u32 = 0x28;
    const HIGHPULSE: u32 = 0x2c;
    const RXD_CNT: u32 = 0x30;
    const FIFO: u32 = 0x0;
    const INT_RAW: u32 = 0x04;
    const INT_ST: u32 = 0x08;
    const INT_CLR: u32 = 0x10;
    // TX_DONE (bit 14) can be cleared on silicon and rises again when the transmitter has sent what it was given. The
    // shared Uart model keeps it permanently raised (it transmits instantly), which deadlocks the ROM: its
    // uart_tx_wait_idle clears TX_DONE and then spins `while (INT_RAW & TX_DONE)`, right before the download protocol
    // jumps into a loaded stub. Here a clear holds TX_DONE down until the next byte is written to the FIFO.
    const TX_DONE: u32 = 1 << 14;
    fn tx_done_mask(&self) -> u32 { if self.2 { !Self::TX_DONE } else { !0 } }
    fn autobaud_sampling(&mut self) -> bool {
        self.0.read(Self::AUTOBAUD) & 1 != 0 && self.1 > 0
    }
    /// One bit time in APB cycles, less the 9 cycles the ROM's `+ 144` (9 * 16) adds back, so that
    /// `((width + width) << 3) + 144` is exactly 16 * (APB / baud).
    fn pulse_width(&self) -> u32 {
        let baud = self.0.classic_baud().filter(|b| *b > 0).unwrap_or(115_200) as u64;
        (80_000_000 / baud).saturating_sub(9) as u32
    }
    fn new(layout: UartLayout) -> Self {
        Self(Uart::new(layout), 0, false, 0)
    }
    /// Keep newly enabled interrupt bits off the CPU line until `release`.
    pub(crate) fn hold(&mut self, bits: u32) { self.3 |= bits; }
    pub(crate) fn release(&mut self) { self.3 = 0; }
    /// While the autobaud detector is enabled, received bytes are also what it "measures".
    fn count_edges(&mut self, n: usize) {
        if self.0.read(Self::AUTOBAUD) & 1 != 0 { self.1 = self.1.saturating_add(9 * n as u32).min(1023); }
    }
    /// Host-injected bytes: what fits is available at once, the rest is released at the baud rate by `advance`
    /// (esptool sends several KB per packet; see `Uart::host_input_queued`).
    pub fn host_input(&mut self, data: &[u8]) {
        self.count_edges(data.len());
        self.0.host_input_queued(data);
    }
    /// Bytes from a board's wire, already at line rate: straight into the FIFO, overflowing as on silicon.
    pub fn wire_input(&mut self, data: &[u8]) {
        self.count_edges(data.len());
        self.0.wire_input(data);
    }
    /// Release queued host bytes and count the receive timeout at the configured baud. Returns whether the receive
    /// interrupt level may have changed.
    pub fn advance(&mut self, cycles: u64, cpu_hz: u64) -> bool {
        let baud = self.0.classic_baud();
        self.0.advance(cycles, cpu_hz, baud)
    }
    /// CPU cycles until the next queued byte or the receive timeout is due, for the idle deadline.
    pub fn input_deadline(&self, cpu_hz: u64) -> Option<u64> { self.0.input_deadline(cpu_hz, self.0.classic_baud()) }
}
impl std::ops::Deref for ClassicUart {
    type Target = Uart;
    fn deref(&self) -> &Uart {
        &self.0
    }
}
impl std::ops::DerefMut for ClassicUart {
    fn deref_mut(&mut self) -> &mut Uart {
        &mut self.0
    }
}
impl Device for ClassicUart {
    fn read(&mut self, off: u32) -> u32 {
        match off {
            Self::MEM_RX_STATUS => ((self.0.rx_pending() % 128) as u32) << 13,
            Self::RXD_CNT if self.autobaud_sampling() => self.1,
            Self::LOWPULSE | Self::HIGHPULSE if self.autobaud_sampling() => self.pulse_width(),
            Self::INT_RAW | Self::INT_ST => self.0.read(off) & self.tx_done_mask(),
            _ => self.0.read(off),
        }
    }
    fn write(&mut self, off: u32, v: u32) -> WriteEffect {
        if off == Self::AUTOBAUD && v & 1 == 0 { self.1 = 0; } // detector off: measurements are discarded
        if off == Self::INT_CLR && v & Self::TX_DONE != 0 { self.2 = true; }
        if off == Self::FIFO { self.2 = false; } // a transmitted byte completes at once, raising TX_DONE again
        self.0.write(off, v);
        WriteEffect::NONE
    }
    fn irq_sources(&self) -> u64 {
        (self.0.int_raw & self.tx_done_mask() & self.0.int_ena & !self.3 != 0) as u64
    }
}

// RTC_CNTL uses the classic register layout; the shared device owns watchdog state.
pub struct ClassicRtc(pub RtcCntl);
impl ClassicRtc {
    fn new() -> Self {
        let mut rtc = RtcCntl::with_wdt_base(0x8c);
        // IDF v5.5.4 rtc_cntl_reg.h:505-523: WAKEUP_ENA resets to 12.
        rtc.ram.write(0x34, 12 << 11);
        Self(rtc)
    }
    /// Synchronous RTC FAST CRC. IDF v5.5.4 esp_rom/esp32/include/esp32/rom/rtc.h:172-181
    /// defines word address and LEN+1 words. The hardware CRC parameters are undocumented:
    /// use CRC-32/ISO-HDLC as a deterministic approximation, not a silicon-verified result.
    #[inline(never)] // Keep the CRC loop out of the bus store/MMIO dispatcher.
    pub(crate) fn memory_crc(&mut self, memory: &[u8]) {
        let conf = self.0.ram.read(0x100);
        let start = ((conf >> 9) & 0x7ff) as usize * 4;
        let len = (((conf >> 20) & 0x7ff) as usize + 1) * 4;
        let crc = if start + len <= memory.len() {
            esp_soc::wifi::fcs(&memory[start..start + len])
        } else {
            // Wrap the 11-bit word address; overflow behavior is an unverified model choice.
            let data: Vec<u8> = (0..len)
                .map(|offset| memory[(start + offset) & 0x1fff])
                .collect();
            esp_soc::wifi::fcs(&data)
        };
        self.0.ram.write(0x104, crc);
        self.0.ram.write(0x100, conf | (1 << 31));
    }
    /// RTC slow ticks left on the main timer, while asleep with it as a wake source. ESP-IDF v5.5.4
    /// hal/esp32/include/hal/rtc_cntl_ll.h:19-23 rtc_cntl_ll_set_wakeup_timer writes SLP_TIMER0/1
    /// (0x04/0x08, the high word 16 bits wide) and leaves MAIN_TIMER_ALARM_EN (0x08 bit 16) clear:
    /// soc/esp32/register/soc/rtc_cntl_reg.h:194-214. WAKEUP_ENA's RTC_TIMER_TRIG_EN, bit 3 of
    /// [21:11], is what arms it: rtc_cntl_reg.h:505-523, esp_hw_support/port/esp32/include/soc/
    /// rtc.h:584,587. SLEEP_EN is 0x18 bit 31; wake clears it, so the timer fires once.
    /// WAKEUP_ENA resets with that bit set (0b1100), so a target of 0 means none was written: a
    /// model choice, since what silicon does with an unwritten target is not measured.
    pub(crate) fn sleep_ticks_left(&self) -> Option<u64> {
        if self.0.ram.read(0x34) & (1 << (11 + 3)) == 0 || self.0.ram.read(0x18) & (1 << 31) == 0 { return None; }
        let target = u64::from(self.0.ram.read(0x08) & 0xffff) << 32 | u64::from(self.0.ram.read(0x04));
        (target != 0).then(|| target.saturating_sub(self.0.slow_ticks))
    }
    fn off(off: u32) -> u32 {
        match off {
            0x34 => 0x38,
            0x38 => 0x34, // keep WAKEUP_STATE separate from shared RESET_STATE
            0xb0..=0xbc => off + 0x10,
            _ => off,
        }
    }
}
impl Device for ClassicRtc {
    fn read(&mut self, off: u32) -> u32 {
        match off {
            0x40 => self.0.ram.read(0x44),
            0x44 => self.0.ram.read(0x44) & self.0.ram.read(0x3c),
            _ => self.0.read(Self::off(off)),
        }
    }
    fn write(&mut self, off: u32, v: u32) -> WriteEffect {
        if off == 0x48 {
            self.0.ram.write(0x44, self.0.ram.read(0x44) & !v);
        } else if off == 0x38 {
            // WAKEUP_CAUSE[10:0] is read-only; EXT0 wake sets it in the bus.
            self.0.ram.write(0x34, (v & (0xfff << 11)) | (self.0.ram.read(0x34) & 0x7ff));
        } else if off == 0x100 {
            // IDF v5.5.4 register/soc/rtc_cntl_reg.h:2017-2039: START bit 8,
            // FINISH bit 31, result +0x104. Completion is produced by the bus on START;
            // clearing START clears FINISH. Guest writes cannot forge completion/results.
            self.0.ram.write(off, v & !(1 << 31));
        } else if off == 0x104 {
            // CRC result is read-only.
        } else {
            // The mask states the 4 KiB block range S3/C3/C6 callers already prove, so the shared
            // RtcCntl::write keeps main's code (no extra index masking).
            self.0.write(Self::off(off) & 0xfff, v);
        }
        WriteEffect::NONE
    }
    fn irq_sources(&self) -> u64 {
        (self.0.ram.read(0x44) & self.0.ram.read(0x3c) != 0) as u64
    }
    fn clock(&self) -> Option<ClockDomain> {
        Device::clock(&self.0)
    }
    fn tick(&mut self, ticks: u64) {
        // WDTCONFIG0.WDT_PAUSE_IN_SLP (bit 7; IDF v5.5.5 soc/esp32/register/soc/rtc_cntl_reg.h:1694, v4.4.8
        // soc/esp32/include/soc/rtc_cntl_reg.h:1711) holds the RTC watchdog in deep sleep (EX276).
        // 자는 동안 STATE0.SLEEP_EN(0x18의 비트 31)이 켜져 있다. light sleep에도 같다.
        if self.0.ram.read(0x8c) & (1 << 7) != 0 && self.0.ram.read(0x18) >> 31 != 0 { self.0.slow_ticks += ticks; return; }
        Device::tick(&mut self.0, ticks);
    }
}

// ESP-IDF v5.5.4 register/soc/syscon_reg.h:273-274: SYSCON_DATE_REG resets to 0x16042000. Bit 31 is
// ECO3's third revision bit, which hal/esp32/efuse_hal.c:20 combines with the two eFuse ones below.
const SYSCON_DATE_ECO3: u32 = 0x1604_2000 | 1 << 31;

// Read-only factory eFuses include revision bits and the MAC address.
pub struct ClassicEfuse {
    pub ram: RegRam,
    cmd: u32,
}
impl ClassicEfuse {
    fn new(mac: [u8; 6]) -> Self {
        let mut r = RegRam::new();
        r.write(0x04, u32::from_be_bytes([mac[2], mac[3], mac[4], mac[5]]));
        let mut crc = 0u8;
        for byte in mac {
            crc ^= byte;
            for _ in 0..8 { crc = (crc >> 1) ^ if crc & 1 != 0 { 0x8c } else { 0 }; }
        }
        r.write(0x08, (crc as u32) << 16 | (mac[0] as u32) << 8 | mac[1] as u32);
        r.write(0x0c, 1 << 15); // ECO1+
        // IDF v5.5.4 register/soc/efuse_reg.h:221,251: CHIP_VER_REV2 in EFUSE_BLK0_RDATA5_REG. With
        // CHIP_VER_REV1 above (efuse_reg.h:88,156) and SYSCON_DATE bit 31: v3.0, the ECO3 the ROM is for.
        r.write(0x14, 1 << 20);
        // IDF v5.5.4 register/soc/efuse_reg.h:169,177-183: EFUSE_BLK0_RDATA4_REG EFUSE_RD_ADC_VREF
        // [12:8]. 0x10 is nominal 1100 mV Vref, sign-magnitude negative zero.
        r.write(0x10, 0x10 << 8);
        Self { ram: r, cmd: 0 }
    }
}
impl Device for ClassicEfuse {
    fn read(&mut self, off: u32) -> u32 {
        if off == 0x104 {
            return std::mem::take(&mut self.cmd);
        }
        self.ram.read(off)
    }
    fn write(&mut self, off: u32, v: u32) -> WriteEffect {
        if off == 0x104 {
            self.cmd = v;
        } else {
            self.ram.write(off, v);
        }
        WriteEffect::NONE
    }
}

/// The SDIO slave link controller (SLC, 0x3ff58000), only as far as the mask ROM's download boot needs it.
/// `ets_download_boot` runs `slc_init_attach` before it listens on the UART, and that routine writes
/// SLC_SLC0_TXLINK_STOP (bit 28) to SLC_0TX_LINK_REG (+0x40) and then spins until SLC_SLC0_TXLINK_PARK (bit 31,
/// read-only) reads 1, i.e. until the link has stopped and parked. IDF v5.5.4 soc/esp32/include/soc/slc_reg.h:
/// the four link registers are +0x3c SLC_0RX_LINK, +0x40 SLC_0TX_LINK, +0x44 SLC_1RX_LINK, +0x48 SLC_1TX_LINK, each
/// with RESTART (30), START (29) and STOP (28) as strobes, an address in [19:0] and PARK at bit 31.
/// No link is ever started here (there is no SDIO host), so every link is always parked. All other SLC
/// registers are plain read/write storage: nothing in the download path reads their effects.
pub struct ClassicSlc(pub RegRam);
impl ClassicSlc {
    const LINKS: [u32; 4] = [0x3c, 0x40, 0x44, 0x48];
    const STROBES: u32 = 0b111 << 28;
    const PARK: u32 = 1 << 31;
    fn new() -> Self { Self(RegRam::new()) }
}
impl Device for ClassicSlc {
    fn read(&mut self, off: u32) -> u32 {
        let v = self.0.read(off);
        if Self::LINKS.contains(&off) { (v & !Self::STROBES) | Self::PARK } else { v }
    }
    fn write(&mut self, off: u32, v: u32) -> WriteEffect {
        // The strobes act once and read back as 0; PARK is read-only. Only the address field is kept.
        self.0.write(off, if Self::LINKS.contains(&off) { v & 0x000f_ffff } else { v });
        WriteEffect::NONE
    }
}

pub struct Peripherals {
    pub dport: Dport,
    pub uart: [ClassicUart; 3],
    pub spi0: ClassicSpi,
    pub spi1: ClassicSpi,
    pub spi: [ClassicGpSpi; 2],
    pub gpio: ClassicGpio,
    pub ledc: ClassicLedc,
    pub rmt: ClassicRmt,
    /// PCNT at 0x3FF5_7000, eight units (IDF v5.5.4 soc/esp32/register/soc/reg_base.h DR_REG_PCNT_BASE).
    pub pcnt: esp_periph::Pcnt,
    /// MCPWM0/1 at 0x3FF5_E000 and 0x3FF6_C000 (reg_base.h DR_REG_PWM0_BASE/PWM1_BASE; soc/mcpwm_reg.h has
    /// the S3's offsets), output signals PWM0_OUT0A_IDX 32 and PWM1_OUT0A_IDX 108 (gpio_sig_map.h), clocked
    /// from PLL_F160M (include/soc/clk_tree_defs.h MCPWM_TIMER_CLK_SRC_DEFAULT) and gated by DPORT
    /// PERIP_CLK_EN/PERIP_RST_EN bits 17 and 20 (dport_reg.h DPORT_PWM0_CLK_EN, DPORT_PWM1_CLK_EN).
    pub mcpwm: [esp_periph::Mcpwm; 2],
    pub rtc: ClassicRtc,
    pub efuse: ClassicEfuse,
    pub syscon: RegRam,
    pub slc: ClassicSlc,
    pub sha: ClassicSha,
    pub timg: [ClassicTimer; 2],
    pub i2c: [esp_periph::i2c::I2c<16>; 2],
    pub misc: Misc,
    pub spi_exec: bool,
    /// Either MCPWM group has its clock (DPORT PERIP_CLK_EN), so `tick` looks at them.
    mcpwm_on: bool,
    /// Either legacy FRC timer is enabled (`FRC_ENABLE`), so `tick` and `cycles_until_timer` look at `frc`.
    frc_on: bool,
    clock: ClockTree<1>,
    // Sixth-tick APB phase survives changes of the selected clock source.
    apb_phase: u64,
    pub aes: ClassicAes,
    pub rsa: ClassicRsa,
    pub(crate) crypto_enabled: [bool; 3],
    pub wifi: crate::wifi::WifiMac,
    pub analog: crate::wifi::Analog,
    pub fe: crate::wifi::FrontEnd,
    pub adc: ClassicAdc,
    pub i2s: [crate::i2s::ClassicI2s; 2],
    pub frc: ClassicFrc,
}

device_set! { Peripherals; clock: (clock) CPU_HZ, [(ClockDomain::RtcSlow, 1600)];
    0x00 "DPORT" (dport) => [SRC_FROM_CPU0, SRC_FROM_CPU0 + 1, SRC_FROM_CPU0 + 2, SRC_FROM_CPU0 + 3];
    0x01 "AES" (aes) => [];
    0x02 "RSA" (rsa) => [SRC_RSA];
    0x03 "SHA" (sha) => [];
    0x40 "UART0" (uart[0]) => [SRC_UART0];
    0x42 "SPI1" (spi1) => [];
    0x43 "SPI0" (spi0) => [];
    0x44 "GPIO" (gpio) => [];
    0x4f "I2S0" (i2s[0]) => [32];
    0x6d "I2S1" (i2s[1]) => [33];
    0x46 "FE" (fe) => [];
    0x47 "FRC_TIMER" optional (frc) => [SRC_TIMER1, SRC_TIMER2];
    0x4e "I2C_MST" (analog) => [];
    0x73 "WIFI_MAC" (wifi) => [SRC_WIFI_MAC];
    0x74 "WIFI_MAC" alias (wifi) delta 0x1000 => [];
    0x75 "WIFI_MAC" alias (wifi) delta 0x2000 => [];
    0x48 "RTC_IO" alias (adc.rtc_io) delta -0x400 @ 0x400..=0x4ff => [];
    0x48 "SENS" alias (adc) delta -0x800 @ 0x800..=0x8ff => [];
    0x48 "RTCCNTL" (rtc) => [SRC_RTC_CORE];
    0x49 "IO_MUX" alias (gpio) delta 0x1000 => [];
    0x50 "UART1" (uart[1]) => [SRC_UART1];
    0x53 "I2C0" (i2c[0]) => [SRC_I2C0];
    0x56 "RMT" (rmt) => [SRC_RMT];
    0x57 "PCNT" optional (pcnt) => [SRC_PCNT];
    0x5e "MCPWM0" optional (mcpwm[0]) => [SRC_PWM0];
    0x6c "MCPWM1" optional (mcpwm[1]) => [SRC_PWM0 + 1];
    0x59 "LEDC" (ledc) => [SRC_LEDC];
    0x58 "SLC" (slc) => [];
    0x5a "EFUSE" (efuse) => [];
    0x5f "TIMG0" (timg[0]) => [SRC_TG0_T0, SRC_TG0_T1, SRC_TG0_WDT, SRC_TG0_LACT, SRC_TG0_T0_EDGE, SRC_TG0_T0_EDGE + 1, SRC_TG0_T0_EDGE + 2, SRC_TG0_T0_EDGE + 3];
    0x60 "TIMG1" (timg[1]) => [SRC_TG1_T0, SRC_TG1_T1, SRC_TG1_WDT, SRC_TG1_LACT, SRC_TG1_T0_EDGE, SRC_TG1_T0_EDGE + 1, SRC_TG1_T0_EDGE + 2, SRC_TG1_T0_EDGE + 3];
    0x64 "SPI2" (spi[0]) => [SRC_SPI2, SRC_SPI2_DMA];
    0x65 "SPI3" (spi[1]) => [SRC_SPI3, SRC_SPI3_DMA];
    0x66 "SYSCON" (syscon) => [];
    0x67 "I2C1" (i2c[1]) => [SRC_I2C1];
    0x6e "UART2" (uart[2]) => [SRC_UART2];
}

impl DeviceSet for Peripherals {
    const BASE: u32 = PERIPH_BASE;
    fn block_name(block: u32) -> &'static str {
        Self::block_name(block)
    }
    fn misc(&self) -> &Misc {
        &self.misc
    }
    fn misc_mut(&mut self) -> &mut Misc {
        &mut self.misc
    }
}

impl Peripherals {
    pub fn new(mac: [u8; 6]) -> Self {
        let uart = UartLayout {
            thrhd_mask: 0x7f,
            rxfifo_rst: 1 << 17,
            rxfifo_cnt_mask: 0xff,
            autobaud_en: 0, // the classic chip has its own detector (ClassicUart)
            autobaud_regs: 0,
            autobaud_clock_hz: 0,
            reg_update_in_id: false, // the classic chip has no UART_REG_UPDATE
            rx_tout: Some(esp_periph::uart::ToutRegs::ESP32),
        };
        let mut gpio = ClassicGpio::new();
        gpio.gpio.strap = 0x13; // normal SPI-fast-flash boot, with ROM messages enabled
        let mut p = Self {
            dport: Dport::new(),
            uart: [
                ClassicUart::new(uart),
                ClassicUart::new(uart),
                ClassicUart::new(uart),
            ],
            spi0: ClassicSpi::new(false),
            spi1: ClassicSpi::new(true),
            spi: [ClassicGpSpi::new(), ClassicGpSpi::new()],
            gpio,
            ledc: ClassicLedc::new(),
            rmt: ClassicRmt::new(),
            pcnt: esp_periph::Pcnt::new(esp_periph::PcntLayout::Classic),
            mcpwm: [esp_periph::Mcpwm::new(32, 9), esp_periph::Mcpwm::new(108, 9)],
            rtc: ClassicRtc::new(),
            efuse: ClassicEfuse::new(mac),
            syscon: { let mut r = RegRam::new(); r.write(0x7c, SYSCON_DATE_ECO3); r },
            slc: ClassicSlc::new(),
            sha: ClassicSha::new(),
            timg: [ClassicTimer::new(0), ClassicTimer::new(1)],
            i2c: [esp_periph::i2c::I2c::new_classic(), esp_periph::i2c::I2c::new_classic()],
            misc: Misc::new(),
            spi_exec: false, mcpwm_on: false, frc_on: false,
            clock: Self::new_clock(),
            apb_phase: 0,
            aes: ClassicAes::new(),
            rsa: ClassicRsa::new(),
            crypto_enabled: [false; 3],
            wifi: crate::wifi::WifiMac::default(),
            analog: crate::wifi::Analog::default(),
            fe: crate::wifi::FrontEnd::default(),
            adc: ClassicAdc::new(),
            i2s: [crate::i2s::ClassicI2s::for_port(0), crate::i2s::ClassicI2s::for_port(1)],
            frc: ClassicFrc::new(),
        };
        for uart in &mut p.uart { uart.write(0x20, 1 << 27); }
        p.sync_crypto();
        p
    }
    pub fn uart_route(&self, port: usize) -> esp_soc::uart::UartRoute {
        esp_soc::uart::UartPins::ESP32.route(port, &self.gpio.gpio, &self.gpio.route_mux, self.uart[port].classic_baud())
    }
    pub fn uart_pin_input(&mut self, input: &esp_soc::uart::UartInput) {
        let routes = std::array::from_fn::<_, 3, _>(|port| self.uart_route(port));
        // Same routing as esp_soc::uart::uart_pin_input, through ClassicUart::wire_input so pin-driven bytes are also
        // counted by the autobaud detector (they are at line rate already: no pacing, and overflow as on silicon).
        if input.data.is_empty() { return; }
        for (uart, route) in self.uart.iter_mut().zip(&routes) {
            if route.rx_pin != Some(input.pin) { continue; }
            if route.matches_baud(input.baud) { uart.wire_input(&input.data); }
            else { uart.0.int_raw |= esp_periph::uart::INT_FRM_ERR; }
        }
    }
    pub fn block_name(block: u32) -> &'static str {
        match block {
            0x01 => "AES",
            0x02 => "RSA",
            0x03 => "SHA",
            0x00..=0x13 => "DPORT",
            0x40 => "UART0",
            0x42 => "SPI1",
            0x43 => "SPI0",
            0x44 => "GPIO",
            0x46 => "FE",
            0x47 => "FRC_TIMER",
            0x4e => "I2C_MST",
            0x73..=0x75 => "WIFI_MAC",
            0x48 => "RTCCNTL",
            0x49 => "IO_MUX",
            0x4f => "I2S0",
            0x6d => "I2S1",
            0x50 => "UART1",
            0x5a => "EFUSE",
            0x5f => "TIMG0",
            0x60 => "TIMG1",
            0x6e => "UART2",
            _ => "?",
        }
    }
    /// SENS and RTC_IO sit in the RTC domain: like RTC_CNTL's register RAM they keep their
    /// values, including touch-timer and DAC power state, across a guest reboot.
    pub(crate) fn restore_rtc_analog(&mut self, adc: ClassicAdc) {
        self.adc = adc;
        self.gpio.sync_rtc(&self.adc);
    }
    pub fn read32(&mut self, addr: u32) -> u32 {
        if (0x3ff0_00ec..=0x3ff0_0100).contains(&addr) {
            let (core, word) = if addr < 0x3ff0_00f8 {
                (0, ((addr - 0x3ff0_00ec) / 4) as usize)
            } else {
                (1, ((addr - 0x3ff0_00f8) / 4) as usize)
            };
            return self.source_status(core)[word];
        }
        mmio::read32(self, addr)
    }
    pub fn write32(&mut self, addr: u32, mut v: u32) {
        let crypto = match addr {
            0x3ff0_1000 => Some(0),
            0x3ff0_3080..=0x3ff0_30b8 => Some(1),
            0x3ff0_2808 | 0x3ff0_2810 => Some(2),
            _ => None,
        };
        if crypto.is_some_and(|engine| !self.crypto_enabled[engine]) { return; }
        match addr {
            0x3ff4_8400..=0x3ff4_84ff => {
                let old = self.gpio.driven_levels();
                mmio::write32(self, addr, v);
                self.adc.note_rtc_io_write(addr - 0x3ff4_8400);
                self.gpio.sync_rtc(&self.adc);
                self.gpio.note_driven(old);
                return;
            }
            // IDF v5.5.4 register/soc/rtc_cntl_reg.h:246,277-279: RTC_CNTL_STATE0_REG bit 23 is
            // RTC_CNTL_TOUCH_SLP_TIMER_EN.
            0x3ff4_8018 => self.adc.touch_timer = v & (1 << 23) != 0,
            _ => {}
        }
        let i2c = match (addr - PERIPH_BASE) >> 12 {
            0x53 => Some(0),
            0x67 => Some(1),
            _ => None,
        };
        if let Some(bus) = i2c.filter(|_| addr & 0xfff == 0x04 && v & (1 << 5) != 0) {
            let (scl, sda) = I2C_SIGNALS[bus];
            // Reuse the shared physical route decoder before the synchronous classic
            // command list. IDF v5.5.4 esp32/include/soc/gpio_sig_map.h:73-76,200-203
            // gives I2CEXT0/1 SCL/SDA input/output signals; no new addressing path.
            let routes = esp_soc::pins::ChipPins::ESP32.routes(&self.gpio.gpio, &self.gpio.route_mux);
            let pins = routes.i2c_pin(sda).zip(routes.i2c_pin(scl));
            self.i2c[bus].set_pins(pins);
            if self.gpio.signal_input(scl) != Some(true) || self.gpio.signal_input(sda) != Some(true) {
                self.i2c[bus].int_raw |= esp_periph::i2c::INT_TIMEOUT;
                v &= !(1 << 5);
            }
        }
        // IDF v5.5.4 dport_reg.h:1064,1069: DPORT_CORE_RST_EN_REG bit 2 is DPORT_WIFIMAC_RST.
        if addr == 0x3ff0_00d0 && v & (1 << 2) != 0 { self.wifi.reset(); }
        if addr == 0x3ff0_00c4 && v & (1 << 11) != 0 {
            self.ledc = ClassicLedc::new();
        }
        if addr == 0x3ff0_00c4 && v & (1 << 9) != 0 {
            self.rmt = ClassicRmt::new();
        }
        if mmio::write32(self, addr, v).contains(WriteEffect::SPI_EXEC) {
            self.spi_exec = true;
        }
        if matches!(addr, 0x3ff0_001c | 0x3ff0_0020 | 0x3ff0_0490) { self.sync_crypto(); }
        if let Some(bus) = i2c {
            let (scl, sda) = I2C_SIGNALS[bus];
            self.gpio.set_output_signal(scl, true, false);
            self.gpio.set_output_signal(sda, true, false);
        }
        if matches!(addr, 0x3ff0_00c0 | 0x3ff0_00c4) {
            // IDF v5.5.4 register/soc/dport_reg.h:947,965 (I2S clocks),
            // 982,1000 (resets). Cache on writes, not in the per-tick DMA loop.
            for (port, bit) in [4, 21].into_iter().enumerate() {
                // Camera DMA must not survive a peripheral reset. Keep the
                // established PCM reset behavior unchanged in this slice.
                if self.dport.ram.read(0xc4) & (1 << bit) != 0 && self.i2s[port].camera_rx().is_some() {
                    self.i2s[port] = crate::i2s::ClassicI2s::for_port(port);
                }
                self.i2s[port].clock_enabled = self.dport.ram.read(0xc0) & (1 << bit) != 0
                    && self.dport.ram.read(0xc4) & (1 << bit) == 0;
            }
            self.ledc.clock_enabled = self.dport.ram.read(0xc0) & (1 << 11) != 0
                && self.dport.ram.read(0xc4) & (1 << 11) == 0;
            self.rmt.clock_enabled = self.dport.ram.read(0xc0) & (1 << 9) != 0
                && self.dport.ram.read(0xc4) & (1 << 9) == 0;
            for (group, bit) in [17, 20].into_iter().enumerate() {
                if addr == 0x3ff0_00c4 && v & (1 << bit) != 0 { self.mcpwm[group] = esp_periph::Mcpwm::new([32, 108][group], 9); }
                self.mcpwm[group].clock_enabled = self.dport.ram.read(0xc0) & (1 << bit) != 0
                    && self.dport.ram.read(0xc4) & (1 << bit) == 0;
                // A clocked group drives its six outputs (the matrix's OEN_SEL 0 leaves the enable
                // to the peripheral); their PWM waveform is reported by `pwm_output`, not synthesized.
                let enabled = self.mcpwm[group].clock_enabled;
                for signal in [32, 108][group]..[32, 108][group] + 6 { self.gpio.set_output_signal(signal, false, enabled); }
            }
            self.mcpwm_on = self.mcpwm.iter().any(|m| m.clock_enabled);
        }
        if matches!(addr >> 12, 0x3ff00 | 0x3ff59) { self.sync_ledc_outputs(); }
        if matches!(addr, 0x3ff0_00cc | 0x3ff0_00d0) {
            // IDF v5.5.4 dport_reg.h:1040-1043,1064,1069.
            self.wifi.clock_enabled = self.dport.ram.read(0xcc) & 0x406 == 0x406
                && self.dport.ram.read(0xd0) & (1 << 2) == 0;
        }
        if matches!(addr >> 12, 0x3ff00 | 0x3ff56) { self.sync_rmt_outputs(); }
        if addr >> 12 == 0x3ff47 { self.frc_on = self.frc.enabled(); }
    }
    /// GPIO input edges reach the pulse counter; its interrupt is cached like any optional device's.
    #[cold]
    #[inline(never)]
    fn pcnt_edges(&mut self) -> bool {
        let before = self.pcnt.irq();
        self.pcnt.matrix_edges(&mut self.gpio.gpio);
        let changed = before != self.pcnt.irq();
        if changed { self.refresh_optional(0x57); }
        changed
    }
    pub fn tick(&mut self, cycles: u64) -> bool {
        let gpio_before = self.gpio.raw_status();
        let mut irq_changed = Dispatch::tick(self, cycles);
        let phase = self.apb_phase + cycles * (6 / self.apb_divider());
        self.apb_phase = phase % 6;
        let ticks = phase / 6;
        // These adapters use the manually scaled APB clock, not Dispatch's clock.
        // Compare only the devices being advanced; never scan all sources here.
        for (group, timer) in self.timg.iter_mut().enumerate() {
            let before = timer.irq_sources();
            timer.tick(ticks);
            irq_changed |= before != timer.irq_sources();
            // IDF v5.5.4 esp_rom/esp32/include/esp32/rom/rtc.h:81-85. CPU 리셋의 원인은 두 그룹이 같다.
            if let Some(reset) = timer.take_watchdog_reset() {
                let cause = match reset { WatchdogReset::Cpu => 11, WatchdogReset::System => 7 + group as u32 };
                if !self.rtc.0.sw_reset { (self.rtc.0.sw_reset, self.rtc.0.reset_cause) = (true, cause); }
            }
        }
        if self.frc_on && self.frc.tick_apb(ticks) { self.refresh_optional(0x47); irq_changed = true; }
        // Pace queued host bytes and count receive timeouts. Only when some UART has either (off the hot path).
        // `cycles` are in the bus-time domain (`CPU_HZ`): the bus passes `cycles * cpu_scale_half() / 2`, whatever the CPU
        // clock. (Counting them at the CPU clock ran the UART's line time 6x fast at 40 MHz and 1.5x at 160 MHz.)
        if self.uart.iter().any(|u| u.needs_time()) {
            for uart in self.uart.iter_mut() { irq_changed |= uart.advance(cycles, CPU_HZ); }
        }
        // MCPWM counts APB ticks like LEDC and RMT; its cached source follows the tick.
        if self.mcpwm_on {
            for (group, block) in [0x5e, 0x6c].into_iter().enumerate() {
                if self.mcpwm[group].clock() != Some(ClockDomain::Apb) { continue; }
                let before = self.mcpwm[group].irq_sources();
                self.mcpwm[group].tick(ticks);
                if before != self.mcpwm[group].irq_sources() { self.refresh_optional(block); irq_changed = true; }
            }
        }
        let ledc_before = self.ledc.irq_sources();
        let rmt_before = self.rmt.irq_sources();
        if self.ledc.clock() == Some(ClockDomain::Apb) { self.ledc.tick(ticks); }
        if self.rmt.clock() == Some(ClockDomain::Apb) { self.rmt.tick(ticks); }
        irq_changed |= ledc_before != self.ledc.irq_sources();
        irq_changed |= rmt_before != self.rmt.irq_sources();
        self.sync_ledc_outputs();
        self.sync_rmt_outputs();
        if !self.gpio.gpio.input_changes.is_empty() { irq_changed |= self.pcnt_edges(); }
        // Routed PWM/RMT outputs can also change GPIO edge/level interrupts.
        irq_changed | (gpio_before != self.gpio.raw_status())
    }
    /// Reference ticks per APB tick. IDF v5.5.4
    /// components/esp_hw_support/port/esp32/rtc_clk.c:373-389 sets APB=CPU
    /// on 40 MHz XTAL; components/esp_hw_support/include/esp_private/systimer.h:26
    /// uses LACT prescaler 20 there (40 on 80 MHz PLL APB).
    /// rtc_clk.c:391-404 also sets APB=CPU for RC_FAST. RC_FAST/APLL
    /// frequency remains approximated as XTAL (40 MHz); only PLL uses 80 MHz APB.
    pub(crate) fn apb_divider(&self) -> u64 {
        if (self.rtc.0.ram.read(0x70) >> 27) & 3 != 1 { 6 } else { 3 }
    }
    /// Half reference ticks per CPU clock. IDF v5.5.4 clk_tree_ll.h:543-626,
    /// dport_reg.h:154-174 and rtc_cntl_reg.h:863-881: XTAL=40 MHz;
    /// PLL CPUPERIOD_SEL 0/1/2 selects 80/160/240 MHz. Unsupported clock
    /// sources/reserved PLL selections use XTAL; APLL/RC/dividers are not modeled.
    pub(crate) fn cpu_scale_half(&self) -> u64 {
        if (self.rtc.0.ram.read(0x70) >> 27) & 3 == 1 {
            match self.dport.ram.read(0x3c) & 3 { 0 => 6, 1 => 3, 2 => 2, _ => 12 }
        } else { 12 }
    }
    pub fn source_status(&self, core: usize) -> [u32; 3] {
        let all = Dispatch::source_status(self);
        self.with_gpio_sources(core, &all)
    }
    fn with_gpio_sources(&self, core: usize, all: &[u32; 4]) -> [u32; 3] {
        let mut status = [all[0], all[1], all[2]];
        if self.gpio.irq(core, false) {
            status[SRC_GPIO / 32] |= 1 << (SRC_GPIO % 32);
        }
        if self.gpio.irq(core, true) {
            status[SRC_GPIO_NMI / 32] |= 1 << (SRC_GPIO_NMI % 32);
        }
        status
    }
    pub fn cpu_lines(&self, core: usize) -> u32 {
        self.dport.cpu_lines(core, &self.source_status(core))
    }
    pub(crate) fn all_cpu_lines(&self, out: &mut [u32]) {
        // Only GPIO has per-core source enables. Sample the other live devices
        // once per presentation, rather than once per CPU.
        let all = Dispatch::source_status(self);
        for (core, lines) in out.iter_mut().enumerate() {
            *lines = self.dport.cpu_lines(core, &self.with_gpio_sources(core, &all));
        }
    }
    /// Cycles (of `tick`) until queued host UART input or a receive timeout is due, so an idle core is not
    /// fast-forwarded past it.
    pub fn uart_input_deadline(&self) -> Option<u64> {
        if !self.uart.iter().any(|u| u.needs_time()) { return None; }
        let hz = CPU_HZ;
        self.uart.iter().filter_map(|u| u.input_deadline(hz)).min()
    }
    /// Whether a device advances with time without a deadline in `cycles_until_timer` (EX274): I2S
    /// DMA, MCPWM, the Wi-Fi MAC with something on the air side (an image that starts Wi-Fi with no
    /// network or station attached has nothing to receive), or the RTC watchdog (RTC_CNTL_WDTCONFIG0_REG
    /// 0x8c, WDT_EN bit 31: IDF v5.5.5 soc/esp32/register/soc/rtc_cntl_reg.h:1615-1618, the same in
    /// v4.4.8 soc/esp32/include/soc/rtc_cntl_reg.h:1632-1635). An app disables it at start unless
    /// CONFIG_BOOTLOADER_WDT_DISABLE_IN_USER_CODE (IDF v5.5.5 esp_system/startup_funcs.c:180-189,
    /// v4.4.8 esp_system/startup.c:456-461), which Arduino-ESP32 2.0.17 and 3.3.4 leave unset. The
    /// classic I2C finishes a transaction at TRANS_START, so it has nothing pending.
    pub(crate) fn untimed_activity(&self) -> bool {
        self.mcpwm_on || (self.wifi.clock_enabled && !self.wifi.link.detached())
            || self.i2s.iter().any(|i2s| i2s.streaming())
            || self.rtc.0.ram.read(0x8c) & (1 << 31) != 0
    }
    pub fn cycles_until_timer(&self) -> u32 {
        let mut best = self.rtc.next_deadline().map_or(u64::MAX, |t| t.saturating_sub(1) * 1600);
        for timer in &self.timg {
            if let Some(t) = timer.next_deadline() {
                best = best.min(t.saturating_sub(1).saturating_mul(self.apb_divider()));
            }
        }
        for device in [&self.ledc as &dyn Device, &self.rmt as &dyn Device] {
            if let Some(t) = device.next_deadline() {
                best = best.min(t.saturating_sub(1).saturating_mul(self.apb_divider()));
            }
        }
        if self.frc_on {
            if let Some(c) = self.frc.apb_deadline_cycles(self.apb_divider()) { best = best.min(c); }
        }
        best.min(u64::from(u32::MAX)) as u32
    }
    #[inline]
    fn sync_ledc_outputs(&mut self) {
        let mut dirty = self.ledc.take_signal_updates();
        while dirty != 0 {
            let channel = dirty.trailing_zeros() as usize;
            dirty &= dirty - 1;
            self.gpio.set_output_signal(71 + channel, self.ledc.signal_level(channel), true);
        }
    }
    #[inline]
    fn sync_rmt_outputs(&mut self) {
        for (channel, level) in std::mem::take(&mut self.rmt.outputs) {
            self.gpio.set_output_signal(crate::rmt::SIGNAL0 + channel, level, true);
        }
    }
    /// `ClassicGpio::pad_state`.
    pub(crate) fn pad_state(&self, pin: usize) -> Option<PadState> { self.gpio.pad_state(pin, &self.ledc) }
    /// PAD_DRIVER가 켜진 핀(`BoardModel::open_drain_pins`). 출력이 꺼졌거나 주변장치가 몰아도 레지스터 값 그대로다.
    pub(crate) fn open_drain_pins(&self) -> u64 { (0..40).fold(0, |bits, pin| bits | u64::from(self.gpio.open_drain(pin)) << pin) }
    pub fn pwm_output(&self, pin: u32) -> Option<(f64, u32)> {
        let pin = pin as usize;
        if pin >= 40 || !self.gpio.matrix_pad(pin) || self.gpio.driven(pin).is_none() {
            return None;
        }
        let matrix = self.gpio.gpio.func_out_sel[pin];
        let Some(mut pwm) = self.ledc.pwm((matrix & 0x1ff) as usize) else {
            return self.mcpwm.iter().find_map(|m| m.output(&self.gpio.gpio, pin as u8));
        };
        if matrix & (1 << 9) != 0 {
            pwm.1 = 65535 - pwm.1;
        }
        Some(pwm)
    }
}

#[cfg(test)]
#[allow(non_snake_case)]   // 테스트 이름에 레지스터와 핀 이름을 그대로 쓴다
mod tests {
    use super::*;

    #[test]
    fn classic_reports_eco3_silicon_revision_v3_0() {
        // ESP-IDF v5.5.4 hal/esp32/efuse_hal.c:16-46: rev1, rev2 and SYSCON_DATE bit 31; 0b111 is v3.
        let mut p = Peripherals::new([0; 6]);
        let eco = (p.read32(0x3ff6_607c) >> 31) << 2 | (p.read32(0x3ff5_a014) >> 20 & 1) << 1 | p.read32(0x3ff5_a00c) >> 15 & 1;
        assert_eq!(eco, 0b111);
        assert_eq!(p.read32(0x3ff5_a014) >> 24 & 3, 0, "wafer minor version: v3.0, not v3.1");
        assert_eq!(p.read32(0x3ff6_607c), 0x9604_2000);
        p.write32(0x3ff6_6000, 0x1234);
        assert_eq!(p.read32(0x3ff6_6000), 0x1234, "the rest of SYSCON stays register RAM");
    }

    /// GPIO 2 and 4 reset pulled down (TRM v5.9 Table 6.10-1); `pinMode(INPUT)` (MCU_SEL 2,
    /// FUN_IE, no pull) leaves them floating, which reads high as on the S3, C3 and C6.
    #[test]
    fn clearing_the_reset_pull_down_lets_the_pad_float_high() {
        let mut p = Peripherals::new([0; 6]);
        assert_eq!(p.read32(0x3ff4_403c) & 0b10100, 0, "GPIO_IN: GPIO 2 and 4 pulled down");
        for off in [0x40, 0x48] { p.write32(0x3ff4_9000 + off, 0x2a00); }   // IO_MUX GPIO2, GPIO4
        assert_eq!(p.read32(0x3ff4_403c) & 0b10100, 0b10100, "GPIO_IN: floating high");
        p.write32(0x3ff4_9048, 0x2a80);                                        // GPIO4 pulled down again
        assert_eq!(p.read32(0x3ff4_403c) & 0b10100, 0b00100);
    }

    /// An IO_MUX write keeps the pad's own output looped back to its input: a rising edge of the
    /// guest's output latches a rising-edge interrupt (`GPIO_MODE_INPUT_OUTPUT`), on a pad with
    /// no pull at reset (18), one pulled up (5) and one the ROM leaves alone (13).
    #[test]
    fn a_pads_own_output_edge_interrupts_after_an_io_mux_write() {
        for (pin, mux) in [(18u32, 0x70u32), (5, 0x6c), (13, 0x38)] {
            let mut p = Peripherals::new([0; 6]);
            p.write32(0x3ff4_9000 + mux, 0x2a00);                              // MCU_SEL 2, FUN_IE, no pull
            p.write32(0x3ff4_4088 + 4 * pin, (1 << 7) | (1 << 13));            // PINn: rising edge, INT_ENA
            p.write32(0x3ff4_4024, 1 << pin);                                  // ENABLE_W1TS
            p.write32(0x3ff4_400c, 1 << pin);                                  // OUT_W1TC
            p.write32(0x3ff4_404c, u32::MAX);                                  // STATUS_W1TC
            p.write32(0x3ff4_4008, 1 << pin);                                  // OUT_W1TS: rising edge
            assert_eq!(p.read32(0x3ff4_4044) >> pin & 1, 1, "GPIO{pin}: STATUS");
        }
    }

    #[test]
    fn slc_links_are_always_parked_so_the_rom_download_boot_proceeds() {
        // The ROM's slc_init_attach writes TXLINK_STOP (bit 28) to SLC_0TX_LINK_REG and spins until PARK (bit 31) reads 1.
        // IDF v5.5.4 soc/esp32/include/soc/slc_reg.h: +0x3c 0RX_LINK, +0x40 0TX_LINK, +0x44 1RX_LINK, +0x48 1TX_LINK.
        let mut p = Peripherals::new([0; 6]);
        for reg in [0x3ff5_803c_u32, 0x3ff5_8040, 0x3ff5_8044, 0x3ff5_8048] {
            assert_ne!(p.read32(reg) & (1 << 31), 0, "{reg:#x} parked before anything is written");
            p.write32(reg, 1 << 28 | 0x1234);
            let v = p.read32(reg);
            assert_ne!(v & (1 << 31), 0, "{reg:#x} still parked after STOP");
            assert_eq!(v & (0b111 << 28), 0, "{reg:#x}: STOP/START/RESTART are strobes and read back 0");
            assert_eq!(v & 0xf_ffff, 0x1234, "{reg:#x}: the descriptor address is stored");
        }
        p.write32(0x3ff5_8000, 0xdead_beef);
        assert_eq!(p.read32(0x3ff5_8000), 0xdead_beef, "the rest of the SLC stays register RAM");
    }

    #[test]
    fn uart_autobaud_reports_a_sync_pattern_the_roms_formula_turns_into_115200() {
        // ROM uart_baudrate_detect: waits for UART_RXD_CNT (+0x30) > 127, then divisor*16 = ((high + low) << 3) + 144.
        let mut p = Peripherals::new([0; 6]);
        let uart0 = 0x3ff4_0000_u32;
        assert_eq!(p.read32(uart0 + 0x30), 0, "no edges counted before anything arrives");
        p.write32(uart0 + 0x18, 0x401); // UART_AUTOBAUD_EN | glitch filter, as the ROM writes it
        assert_eq!(p.read32(uart0 + 0x30), 0, "enabled but nothing received yet");
        p.uart[0].host_input(&[0x55; 20]); // esptool's sync pattern
        assert!(p.read32(uart0 + 0x30) > 127, "enough edges for the ROM to stop waiting");
        let (low, high) = (p.read32(uart0 + 0x28), p.read32(uart0 + 0x2c));
        assert_eq!(((low + high) << 3) + 144, 16 * (80_000_000 / 115_200), "the ROM recovers the 115200 divisor");
        p.write32(uart0 + 0x18, 0); // the ROM disables the detector when it is done
        assert_eq!(p.read32(uart0 + 0x30), 0);
    }

    #[test]
    fn uart_rx_full_interrupt_falls_when_the_fifo_is_read_below_the_threshold() {
        // The mask ROM's UART interrupt handler services the pair's other UART by reading its FIFO only; the
        // interrupt must deassert by itself or the ROM's dispatcher re-enters the handler forever.
        let mut p = Peripherals::new([0; 6]);
        let uart0 = 0x3ff4_0000_u32;
        p.write32(uart0 + 0x24, 1); // RXFIFO_FULL_THRHD = 1
        p.write32(uart0 + 0x0c, 1); // enable RXFIFO_FULL
        p.uart[0].host_input(&[1, 2, 3]);
        assert_ne!(p.read32(uart0 + 0x08) & 1, 0, "asserted while bytes are waiting");
        assert_eq!(p.read32(uart0), 1);
        assert_ne!(p.read32(uart0 + 0x08) & 1, 0, "still asserted: two bytes remain");
        assert_eq!(p.read32(uart0), 2);
        assert_eq!(p.read32(uart0), 3);
        assert_eq!(p.read32(uart0 + 0x08) & 1, 0, "FIFO drained below the threshold: the interrupt falls on its own");
        p.uart[0].host_input(&[9]);
        assert_ne!(p.read32(uart0 + 0x08) & 1, 0, "and re-raises on the next arrival");
    }

    #[test]
    fn uart_host_overflow_is_released_at_the_baud_rate_and_nothing_is_lost() {
        // 300 bytes at 115200 baud: the first 128 fit the FIFO at once, the rest trickle in (10 bits per byte).
        let mut p = Peripherals::new([0; 6]);
        let uart0 = 0x3ff4_0000_u32;
        let data: Vec<u8> = (0..300).map(|i| i as u8).collect();
        p.uart[0].host_input(&data);
        assert_eq!(p.uart[0].rx_pending(), 128, "what fits is there at once");
        let mut got = Vec::new();
        let per_byte = CPU_HZ * 10 / 115_200; // tick()'s cycles are in the bus-time domain, CPU_HZ
        p.tick(per_byte * 10); // ten byte times pass with the FIFO still full: nothing more can enter
        assert_eq!(p.uart[0].rx_pending(), 128);
        for _ in 0..128 { got.push(p.read32(uart0) as u8); }
        assert_eq!(p.uart[0].rx_pending(), 0, "the host's bytes are not burst in behind the reads");
        p.tick(per_byte * 3);
        assert_eq!(p.uart[0].rx_pending(), 3, "three byte times release three bytes");
        for _ in 0..40 {
            p.tick(per_byte * 10);
            while p.uart[0].rx_pending() > 0 { got.push(p.read32(uart0) as u8); }
        }
        assert_eq!(got, data, "every byte arrives, in order");
    }

    #[test]
    fn uart_tx_done_can_be_cleared_and_rises_with_the_next_byte() {
        // ROM uart_tx_wait_idle: INT_CLR |= TX_DONE (0x4000), flush, then spin while INT_RAW & TX_DONE.
        let mut p = Peripherals::new([0; 6]);
        let uart0 = 0x3ff4_0000_u32;
        assert_ne!(p.read32(uart0 + 0x04) & 0x4000, 0, "idle transmitter: TX_DONE raised");
        p.write32(uart0 + 0x10, 0x4000);
        assert_eq!(p.read32(uart0 + 0x04) & 0x4000, 0, "cleared, and nothing sent since: the ROM's wait ends");
        p.write32(uart0, b'A' as u32);
        assert_ne!(p.read32(uart0 + 0x04) & 0x4000, 0, "the next byte raises it again");
        p.write32(uart0 + 0x0c, 0x4000);
        assert_ne!(p.uart[0].irq_sources(), 0, "and it interrupts when enabled");
        p.write32(uart0 + 0x10, 0x4000);
        assert_eq!(p.uart[0].irq_sources(), 0, "a clear also takes the interrupt down");
    }

    #[test]
    fn rx_drain_with_tx_done_enabled_still_lowers_the_line_and_subword_tx_writes_keep_rx_bytes() {
        use xtensa_lx7::bus::Bus as _;
        let mut b = crate::bus::SocBus::new(0, [0; 6]);
        let uart0 = 0x3ff4_0000u32;
        b.write32(uart0 + 0x24, 1).unwrap();
        b.write32(uart0 + 0x0c, 1 | 0x4000).unwrap(); // RXFIFO_FULL and TX_DONE enabled
        for _ in 0..crate::bus::ENA_HOLD { esp_soc::SocBus::refresh_irq(&mut b); } // past the INT_ENA hold
        b.write32(uart0 + 0x10, 0x4000).unwrap();     // TX_DONE cleared: only RX can hold the line
        esp_soc::SocBus::uart_input(&mut b, 0, b"ab");
        b.write8(uart0, b'Z').unwrap();               // a byte store to the TX FIFO must not pop 'a'
        b.write32(uart0 + 0x10, 0x4000).unwrap();     // and clear the TX_DONE that store raised
        assert_eq!(b.read8(uart0), Ok(b'a'));
        b.irq_dirty = false;
        assert_eq!(b.read8(uart0), Ok(b'b'));
        assert_eq!(b.periph.uart[0].irq_sources(), 0);
        assert!(b.irq_dirty, "the falling line reaches the CPU even with TX_DONE enabled");
    }

    #[test]
    fn classic_factory_mac_includes_rom_crc8() {
        let mut p = Peripherals::new([0x24, 0x6f, 0x28, 0, 0x11, 0x22]);
        assert_eq!(p.read32(0x3ff5_a004), 0x2800_1122);
        assert_eq!(p.read32(0x3ff5_a008), 0x00cf_246f);
    }

    #[test]
    fn rtc_mux_disconnects_digital_gpio_and_exposes_nominal_adc_vref() {
        let mut p = Peripherals::new([0; 6]);
        p.write32(0x3ff4_9024, (2 << 12) | (1 << 9));
        p.write32(0x3ff4_4594, 256);
        p.write32(0x3ff4_4024, 1 << 25);
        p.write32(0x3ff4_4008, 1 << 25);
        assert_eq!(p.read32(0x3ff4_403c) & (1 << 25), 1 << 25);

        p.write32(0x3ff4_8484, (128 << 19) | (1 << 18) | (1 << 17) | (1 << 10));
        assert_eq!(p.gpio.driven(25), None);
        assert_eq!(p.read32(0x3ff4_403c) & (1 << 25), 0);
        assert_eq!(p.adc.dac_outputs(), [(25, 1656)]);
        p.write32(0x3ff4_40ec, (2 << 7) | (1 << 15));
        p.gpio.set_input(25, true);
        assert!(!p.gpio.set_input(25, false));
        assert_eq!(p.read32(0x3ff4_4044) & (1 << 25), 0);
        p.write32(0x3ff4_8484, 0);
        assert_eq!(p.gpio.driven(25), Some(true));
        assert!(p.adc.dac_outputs().is_empty());
        assert_eq!((p.read32(0x3ff5_a010) >> 8) & 31, 0x10);
    }

    #[test]
    fn sens_and_rtc_io_accesses_reach_mmio_probes() {
        let mut p = Peripherals::new([0; 6]);
        p.misc.mmio_log = Some(Vec::new());
        p.write32(0x3ff4_8834, 3 << 12);
        let sens = p.read32(0x3ff4_8834);
        p.write32(0x3ff4_8484, 1 << 10);
        let rtc_io = p.read32(0x3ff4_8484);
        assert_eq!((sens, rtc_io), (3 << 12, 1 << 10));
        assert_eq!(p.misc.mmio_log.take().unwrap(), [
            (0, 0x3ff4_8834, 3 << 12, true), (0, 0x3ff4_8834, 3 << 12, false),
            (0, 0x3ff4_8484, 1 << 10, true), (0, 0x3ff4_8484, 1 << 10, false),
        ]);
        // The block-0x48 entries go to the analog model, not RTC_CNTL's register RAM.
        assert_eq!(p.rtc.0.ram.read(0x834), 0);
        assert!(p.adc.dac_outputs().is_empty());
    }

    fn configure_i2c0_pins(p: &mut Peripherals) {
        for (pin, mux, signal) in [(21u32, 0x7c, 30u32), (22, 0x80, 29)] {
            p.write32(0x3ff4_9000 + mux, (2 << 12) | (1 << 9) | (1 << 8));
            p.write32(0x3ff4_4130 + 4 * signal, (1 << 7) | pin);
            p.write32(0x3ff4_4530 + 4 * pin, signal);
        }
    }

    fn command(op: u32, bytes: u32) -> u32 { (op << 11) | (1 << 8) | bytes }

    #[test]
    fn classic_i2c_commands_devices_matrix_timeout_and_interrupts() {
        use esp_periph::i2c::{Reg8Device, INT_END_DETECT, INT_NACK, INT_TIMEOUT, INT_TRANS_COMPLETE};

        const BASE: u32 = 0x3ff5_3000;
        let mut p = Peripherals::new([0; 6]);
        p.i2c[0].attach(0x6b, Box::new(Reg8Device::new("qmi8658", &[(0, 5)])));
        configure_i2c0_pins(&mut p);
        p.write32(0x3ff0_0104 + 4 * SRC_I2C0 as u32, 7);
        p.write32(BASE + 0x28, INT_END_DETECT | INT_NACK | INT_TIMEOUT | INT_TRANS_COMPLETE);

        p.write32(BASE + 0x1c, 0x6b << 1);
        p.write32(BASE + 0x1c, 0);
        p.write32(BASE + 0x58, command(0, 0));
        p.write32(BASE + 0x5c, command(1, 2));
        p.write32(BASE + 0x60, command(4, 0));
        p.write32(BASE + 0x04, 1 << 5);
        assert_ne!(p.read32(BASE + 0x20) & INT_END_DETECT, 0);

        p.write32(BASE + 0x24, u32::MAX);
        p.write32(BASE + 0x1c, (0x6b << 1) | 1);
        p.write32(BASE + 0x58, command(0, 0));
        p.write32(BASE + 0x5c, command(1, 1));
        p.write32(BASE + 0x60, command(2, 1));
        p.write32(BASE + 0x64, command(3, 0));
        p.write32(BASE + 0x04, 1 << 5);
        assert_eq!(p.read32(BASE + 0x1c), 5);
        assert_ne!(p.read32(BASE + 0x20) & INT_TRANS_COMPLETE, 0);
        assert_ne!(p.cpu_lines(0) & (1 << 7), 0);
        assert_eq!(p.gpio.signal_input(29), Some(true));
        assert_eq!(p.gpio.signal_input(30), Some(true));

        p.write32(BASE + 0x24, u32::MAX);
        p.write32(BASE + 0x1c, 0x7e << 1);
        p.write32(BASE + 0x58, command(0, 0));
        p.write32(BASE + 0x5c, command(1, 1));
        p.write32(BASE + 0x60, command(3, 0));
        p.write32(BASE + 0x04, 1 << 5);
        assert_ne!(p.read32(BASE + 0x20) & INT_NACK, 0);
        assert_ne!(p.read32(BASE + 0x08) & 1, 0);

        p.write32(BASE + 0x24, u32::MAX);
        p.gpio.set_input(22, false);
        p.write32(BASE + 0x04, 1 << 5);
        assert_ne!(p.read32(BASE + 0x20) & INT_TIMEOUT, 0);
        assert_ne!(p.read32(BASE + 0x08) & (1 << 2), 0);
        p.write32(BASE + 0x94, command(4, 0));
        assert_eq!(p.read32(BASE + 0x94), command(4, 0));
    }

    #[test]
    fn classic_i2c1_uses_its_own_dport_source() {
        use esp_periph::i2c::INT_NACK;

        const BASE: u32 = 0x3ff6_7000;
        let mut p = Peripherals::new([0; 6]);
        p.write32(0x3ff4_4130 + 4 * 95, (1 << 7) | 0x38);
        p.write32(0x3ff4_4130 + 4 * 96, (1 << 7) | 0x38);
        p.write32(0x3ff0_0104 + 4 * SRC_I2C1 as u32, 9);
        p.write32(BASE + 0x28, INT_NACK);
        p.write32(BASE + 0x1c, 0x7e << 1);
        p.write32(BASE + 0x58, command(0, 0));
        p.write32(BASE + 0x5c, command(1, 1));
        p.write32(BASE + 0x60, command(3, 0));
        p.write32(BASE + 0x04, 1 << 5);
        assert_ne!(p.source_status(0)[SRC_I2C1 / 32] & (1 << (SRC_I2C1 % 32)), 0);
        assert_ne!(p.cpu_lines(0) & (1 << 9), 0);
    }

    #[test]
    fn rc_fast_keeps_apb_and_cpu_one_to_one() {
        let mut p = Peripherals::new([0; 6]);
        p.write32(0x3ff4_8070, 2 << 27);
        assert_eq!(p.cpu_scale_half(), 12);
        assert_eq!(p.apb_divider(), 6);
        p.write32(0x3ff5_f000, (1 << 31) | (1 << 30) | (1 << 11) | (1 << 10) | (2 << 13));
        p.tick(60); // ten modeled CPU/APB clocks
        p.write32(0x3ff5_f00c, 1);
        assert_eq!(p.read32(0x3ff5_f004), 5);
    }

    #[test]
    fn apb_phase_and_deadlines_follow_xtal_pll_switches() {
        let mut p = Peripherals::new([0; 6]);
        p.write32(0x3ff5_f000, (1 << 31) | (1 << 30) | (1 << 11) | (1 << 10) | (2 << 13));
        p.write32(0x3ff5_f010, 10);
        p.write32(0x3ff5_f098, 1);
        assert_eq!(p.cycles_until_timer(), 114, "XTAL: (20 APB ticks - 1) * 6");
        p.write32(0x3ff4_8070, 1 << 27);
        assert_eq!(p.cycles_until_timer(), 57, "PLL: (20 APB ticks - 1) * 3");
        p.tick(1);
        p.write32(0x3ff4_8070, 0);
        p.tick(3);
        assert_eq!(p.apb_phase, 5);
        p.tick(1);
        assert_eq!(p.apb_phase, 0);
        p.tick(6);
        p.write32(0x3ff5_f00c, 1);
        assert_eq!(p.read32(0x3ff5_f004), 1, "two APB ticks across a source switch");
    }

    #[test]
    fn classic_spi_and_gpio_offsets_reach_shared_models() {
        let mut p = Peripherals::new([0; 6]);
        p.write32(0x3ff4_2080, 0x1122_3344);
        assert_eq!(p.read32(0x3ff4_2080), 0x1122_3344);
        p.write32(0x3ff4_9040, (2 << 12) | (1 << 9));
        p.write32(0x3ff4_4024, 1 << 2);
        p.write32(0x3ff4_4008, 1 << 2);
        assert_eq!(p.read32(0x3ff4_403c) & (1 << 2), 1 << 2);
    }

    #[test]
    fn classic_gpio_matrix_routes_simple_io_constants_and_inversion() {
        let mut p = Peripherals::new([0; 6]);
        let pin = 4usize;
        p.write32(0x3ff4_9048, (2 << 12) | (1 << 9) | (1 << 7));
        assert_eq!(p.read32(0x3ff4_403c) & (1 << pin), 0, "pull-down drives an undriven input low");
        p.write32(0x3ff4_9048, (2 << 12) | (1 << 9) | (1 << 8));
        assert_eq!(p.read32(0x3ff4_403c) & (1 << pin), 1 << pin);
        p.gpio.set_input(pin as u8, false);
        assert_eq!(p.read32(0x3ff4_403c) & (1 << pin), 0);

        p.write32(0x3ff4_4530 + 4 * pin as u32, 256);
        p.write32(0x3ff4_4024, 1 << pin);
        p.write32(0x3ff4_4008, 1 << pin);
        assert_eq!(p.gpio.driven(pin), Some(true));
        p.write32(0x3ff4_4530 + 4 * pin as u32, 256 | (1 << 9));
        assert_eq!(p.gpio.driven(pin), Some(false));
        p.write32(0x3ff4_4530 + 4 * pin as u32, 256 | (1 << 11));
        assert_eq!(p.gpio.driven(pin), None);

        let signal = 17usize;
        p.write32(0x3ff4_4130 + 4 * signal as u32, (1 << 7) | 0x30);
        assert_eq!(p.gpio.signal_input(signal), Some(false));
        p.write32(0x3ff4_4130 + 4 * signal as u32, (1 << 7) | 0x38);
        assert_eq!(p.gpio.signal_input(signal), Some(true));
        p.write32(
            0x3ff4_4130 + 4 * signal as u32,
            (1 << 7) | (1 << 6) | pin as u32,
        );
        assert_eq!(p.gpio.signal_input(signal), Some(true));
        p.write32(0x3ff4_9048, (1 << 12) | (1 << 9)); // FUNC_GPIO4_HSPIHD; function 0 is GPIO here
        assert_eq!(
            p.gpio.signal_input(signal),
            None,
            "direct IO_MUX mode bypasses the matrix"
        );

        p.write32(0x3ff4_9014, (2 << 12) | (1 << 9));
        p.write32(0x3ff4_45b8, 256);
        p.write32(0x3ff4_4030, 1 << 2);
        assert_eq!(p.gpio.gpio.enable & (1 << 34), 0, "GPIO34 is input-only");
    }

    /// GPIO16을 열린 드레인 출력으로 둔다. IDF v5.5.4 soc/esp32/register/soc/gpio_reg.h:325 GPIO_PIN0_PAD_DRIVER(2).
    fn open_drain(pull: u32, out: bool) -> Peripherals {
        let mut p = Peripherals::new([0; 6]);
        p.write32(0x3ff4_904c, 2 << 12 | 1 << 9 | pull); // IO_MUX GPIO16: GPIO, FUN_IE
        p.write32(0x3ff4_4088 + 4 * 16, 1 << 2);
        p.write32(if out { 0x3ff4_4008 } else { 0x3ff4_400c }, 1 << 16); // OUT_W1TS, OUT_W1TC
        p.write32(0x3ff4_4024, 1 << 16); // ENABLE_W1TS
        p
    }
    fn input(p: &mut Peripherals, pin: u32) -> u32 { p.read32(0x3ff4_403c) >> pin & 1 }

    #[test]
    fn 열린_드레인이_놓은_선은_바깥_값을_읽는다() {
        let mut p = open_drain(0, true);
        p.gpio.set_input(16, false);
        assert_eq!(input(&mut p, 16), 0);
        p.gpio.set_input(16, true);
        assert_eq!(input(&mut p, 16), 1);
        p.write32(0x3ff4_4088 + 4 * 16, 0); // 푸시풀로 돌리면 자기 출력을 읽는다
        p.gpio.set_input(16, false);
        assert_eq!((input(&mut p, 16), p.pad_state(16)), (1, Some(PadState::High)));
    }

    #[test]
    fn 열린_드레인이_0을_내면_바깥_값과_상관없이_0이다() {
        let mut p = open_drain(1 << 8, false);
        assert_eq!((input(&mut p, 16), p.pad_state(16)), (0, Some(PadState::Low)));
        for level in [true, false] {
            p.gpio.set_input(16, level);
            assert_eq!((input(&mut p, 16), p.pad_state(16)), (0, Some(PadState::Low)));
        }
    }

    #[test]
    fn 바깥_신호가_없는_열린_드레인은_풀업을_따른다() {
        for (pull, level, state) in [(1 << 8, 1, PadState::PullUp), (0, 1, PadState::Input), (1 << 7, 0, PadState::PullDown)] {
            let mut p = open_drain(pull, true);
            assert_eq!((input(&mut p, 16), p.pad_state(16)), (level, Some(state)));
            p.gpio.set_input(16, level == 0);
            assert_eq!(input(&mut p, 16), 1 - level);
            p.gpio.release_input(16);
            assert_eq!(input(&mut p, 16), level);
        }
    }

    /// 놓은 선의 레벨 인터럽트도 바깥 값을 본다. 놓는 것은 보드에 1로 알린다: 비트뱅 I2C를 듣는 보드가 그렇게 읽는다.
    #[test]
    fn 열린_드레인의_레벨_인터럽트와_출력_알림() {
        let mut p = open_drain(1 << 8, true);
        p.write32(0x3ff4_4088 + 4 * 16, 1 << 2 | 4 << 7 | 1 << 15); // INT_TYPE 4(LOW), INT_ENA PRO
        assert!(!p.gpio.irq(0, false));
        p.gpio.set_input(16, false);
        assert!(p.gpio.irq(0, false));
        p.gpio.gpio.changes.clear();
        p.write32(0x3ff4_400c, 1 << 16);
        p.write32(0x3ff4_4008, 1 << 16);
        assert_eq!(p.gpio.gpio.changes, [(16, false), (16, true)]);
    }

    /// (GPIO, RTC_IO 레지스터, RUE, RDE). `adc::RTC_PULLS`와 따로 적어 서로 맞춰 본다. 헤더 줄은 그쪽에 있다.
    const RTC_PULL_PADS: [(u32, u32, u32, u32); 12] = [
        (25, 0x84, 27, 28), (26, 0x88, 27, 28), (33, 0x8c, 27, 28), (32, 0x8c, 22, 23), (4, 0x94, 27, 28), (0, 0x98, 27, 28),
        (2, 0x9c, 27, 28), (15, 0xa0, 27, 28), (13, 0xa4, 27, 28), (12, 0xa8, 27, 28), (14, 0xac, 27, 28), (27, 0xb0, 27, 28),
    ];

    #[test]
    fn RTC_패드의_풀업과_풀다운이_읽힌다() {
        for (pin, off, rue, rde) in RTC_PULL_PADS {
            let mut p = Peripherals::new([0; 6]);
            let mux = 0x3ff4_9000 + IOMUX_OFFSETS[pin as usize];
            let old = p.read32(mux);
            p.write32(mux, old & !(7 << 12) | 2 << 12 | 1 << 9); // IDF `gpio_config`처럼 IO_MUX의 풀은 두고 RTC_IO만 쓴다
            let read = |p: &mut Peripherals| p.read32(if pin < 32 { 0x3ff4_403c } else { 0x3ff4_4040 }) >> (pin % 32) & 1;
            for (value, level, state) in [(1 << rue, 1, PadState::PullUp), (1 << rde, 0, PadState::PullDown), (0, 1, PadState::Input), (1 << rue | 1 << rde, 1, PadState::PullUp)] {
                p.write32(0x3ff4_8400 + off, value);
                assert_eq!((read(&mut p), p.pad_state(pin as usize)), (level, Some(state)), "GPIO{pin} {value:#x}");
            }
            p.write32(0x3ff4_8400 + off, 1 << rde);
            p.gpio.set_input(pin as u8, true);
            assert_eq!(read(&mut p), 1, "GPIO{pin}: 바깥 신호가 풀을 이긴다");
            p.gpio.release_input(pin as u8);
            assert_eq!(read(&mut p), 0);
        }
    }

    /// IDF `rtc_gpio_deinit`처럼 리셋 상태에서 MUX_SEL만 읽고 고쳐 써서 지운다. MicroPython의 `Pin(n, Pin.IN)`이 이 길이다.
    /// 레지스터의 리셋 값도 본다: DRV 2, 터치 패드의 DAC 4와 헤더의 RUE, RDE.
    #[test]
    fn RTC_패드는_리셋_풀을_지키며_GPIO로_돌아온다() {
        use PadState::*;
        for (pin, off, mux_sel, reset, level, state) in [
            (4, 0x94, 19, 0x5200_0000, 0, PullDown), (0, 0x98, 19, 0x4a00_0000, 1, PullUp), (2, 0x9c, 19, 0x5200_0000, 0, PullDown), (15, 0xa0, 19, 0x4a00_0000, 1, PullUp),
            (13, 0xa4, 19, 0x5200_0000, 0, PullDown), (12, 0xa8, 19, 0x5200_0000, 0, PullDown), (14, 0xac, 19, 0x4a00_0000, 1, PullUp), (27, 0xb0, 19, 0x4200_0000, 1, Input),
            (25, 0x84, 17, 0x8000_0000, 1, Input), (26, 0x88, 17, 0x8000_0000, 1, Input), (33, 0x8c, 18, 0x8400_0000, 1, Input), (32, 0x8c, 17, 0x8400_0000, 1, Input),
        ] {
            let mut p = Peripherals::new([0; 6]);
            let old = p.read32(0x3ff4_8400 + off);
            p.write32(0x3ff4_8400 + off, old & !(1 << mux_sel));
            let mux = 0x3ff4_9000 + IOMUX_OFFSETS[pin];
            let pad = p.read32(mux);
            p.write32(mux, pad & !(7 << 12) | 2 << 12 | 1 << 9); // MCU_SEL 2(GPIO), FUN_IE
            let input = p.read32(if pin < 32 { 0x3ff4_403c } else { 0x3ff4_4040 }) >> (pin % 32) & 1;
            assert_eq!((old, input, p.pad_state(pin)), (reset, level, Some(state)), "GPIO{pin}: {old:#x}");
        }
    }

    /// MUX_SEL로 RTC에 넘긴 패드도 RTC_IO의 풀을 따르지만 디지털 입력과 에지 인터럽트에는 나오지 않는다. RTC_IO는 리셋 뒤에도 남는다.
    #[test]
    fn RTC로_넘긴_패드의_풀은_에지를_만들지_않고_리셋_뒤에도_남는다() {
        let mut p = Peripherals::new([0; 6]);
        p.write32(0x3ff4_9048, 2 << 12 | 1 << 9);
        p.write32(0x3ff4_8494, 1 << 27);
        p.write32(0x3ff4_4088 + 4 * 4, 3 << 7 | 1 << 15); // INT_TYPE 3(양쪽 에지)
        p.write32(0x3ff4_8494, 1 << 19 | 1 << 28);
        assert_eq!((input(&mut p, 4), p.pad_state(4), p.gpio.raw_status()), (0, Some(PadState::PullDown), 0));
        p.write32(0x3ff4_8494, 1 << 28);
        p.write32(0x3ff4_8494, 1 << 27);
        assert_eq!((input(&mut p, 4), p.gpio.raw_status()), (1, 1 << 4), "디지털 패드에서는 풀의 변화도 에지다");
        let mut next = Peripherals::new([0; 6]);
        next.restore_rtc_analog(p.adc);
        assert_eq!((input(&mut next, 4), next.pad_state(4)), (1, Some(PadState::PullUp)));
    }

    #[test]
    fn GPIO34_이상은_풀업이_없다() {
        let mut p = Peripherals::new([0; 6]);
        for off in [0x7c, 0x80] { p.write32(0x3ff4_8400 + off, 1 << 27 | 1 << 28); }
        for off in [0x7c, 0x80] { p.write32(0x3ff4_8400 + off, 0); }
        for (pin, off) in IOMUX_OFFSETS.into_iter().enumerate().skip(34) {
            p.write32(0x3ff4_9000 + off, 2 << 12 | 1 << 9 | 1 << 8 | 1 << 7);
            assert_eq!(p.pad_state(pin), Some(PadState::Input));
        }
        assert_eq!(p.read32(0x3ff4_4040) >> 2 & 0x3f, 0x3f);
    }

    /// GPIO_FUNC0_OUT_SEL은 9비트라 게스트가 없는 신호 257~511도 쓸 수 있다(IDF v5.5.4 gpio_reg.h:7087-7089).
    #[test]
    fn 없는_출력_신호를_골라도_멈추지_않고_핀을_놓는다() {
        for sel in [257, 300, 511, 300 | 1 << 9, 300 | 1 << 10, 300 | 1 << 11] {
            let mut p = Peripherals::new([0; 6]);
            p.write32(0x3ff4_4024, 1 << 18); // GPIO_ENABLE_W1TS
            p.write32(0x3ff4_4008, 1 << 18); // GPIO_OUT_W1TS
            p.write32(0x3ff4_4530 + 4 * 18, sel);
            assert_eq!((p.gpio.driven(18), p.pad_state(18), p.pwm_output(18)), (None, Some(PadState::Input), None), "{sel}");
            assert_eq!(p.read32(0x3ff4_4530 + 4 * 18), sel);
            p.read32(0x3ff4_403c);
        }
    }

    #[test]
    fn 주변장치가_모는_핀은_pad_state가_없다() {
        let mut p = Peripherals::new([0; 6]);
        assert_eq!([2, 5, 18, 34, 40].map(|pin| p.pad_state(pin)), [PadState::PullDown, PadState::PullUp, PadState::Input, PadState::Input, PadState::Input].map(Some));
        p.write32(0x3ff4_4024, 1 << 18); // GPIO_ENABLE_W1TS
        assert_eq!(p.pad_state(18), Some(PadState::Low));
        p.write32(0x3ff4_4530 + 4 * 18, 87); // RMT_SIG_OUT0_IDX, 아직 출력을 켜지 않았다
        assert_eq!(p.pad_state(18), Some(PadState::Input));
        p.gpio.set_output_signal(87, true, true);
        assert_eq!(p.pad_state(18), None);
        p.write32(0x3ff4_4530 + 4 * 18, 256);
        assert_eq!(p.pad_state(18), Some(PadState::Low));
        p.gpio.set_output_signal(63, true, true);
        p.write32(0x3ff4_9070, 0x1a00); // MCU_SEL 1: VSPICLK이 IO_MUX로 바로 나간다
        assert_eq!(p.pad_state(18), None);
    }

    #[test]
    fn classic_spi_signals_use_direct_iomux_or_gpio_matrix_routes() {
        let mut p = Peripherals::new([0; 6]);

        p.write32(0x3ff4_908c, (1 << 12) | (1 << 9));
        p.gpio.set_output_signal(65, true, true);
        assert_eq!(p.read32(0x3ff4_403c) & (1 << 23), 1 << 23);

        p.write32(0x3ff4_9074, (1 << 12) | (1 << 9));
        p.gpio.set_input(19, true);
        assert_eq!(p.gpio.signal_input(64), Some(true));
        p.write32(0x3ff4_9074, (2 << 12) | (1 << 9));

        p.write32(0x3ff4_9048, (2 << 12) | (1 << 9));
        p.write32(0x3ff4_4130 + 4 * 64, (1 << 7) | 4);
        p.gpio.set_input(4, false);
        assert_eq!(p.gpio.signal_input(64), Some(false));
        p.gpio.set_input(4, true);
        assert_eq!(p.gpio.signal_input(64), Some(true));
    }

    #[test]
    fn classic_gpio_falling_and_level_interrupt_status_clear_correctly() {
        let mut p = Peripherals::new([0; 6]);
        let bit = 1 << 4;
        p.write32(0x3ff4_9048, (2 << 12) | (1 << 9) | (1 << 8));
        p.write32(0x3ff4_4098, (2 << 7) | (1 << 15));
        assert!(p.gpio.set_input(4, false));
        assert_eq!(p.read32(0x3ff4_4044) & bit, bit);
        assert_eq!(p.read32(0x3ff4_4068) & bit, bit);
        p.write32(0x3ff4_404c, bit);
        assert_eq!(p.read32(0x3ff4_4068) & bit, 0);

        p.write32(0x3ff4_4098, (4 << 7) | (1 << 15));
        assert_eq!(p.read32(0x3ff4_4068) & bit, bit);
        p.write32(0x3ff4_404c, bit);
        assert_eq!(
            p.read32(0x3ff4_4068) & bit,
            bit,
            "active level is not cleared"
        );
        p.gpio.set_input(4, true);
        assert_eq!(p.read32(0x3ff4_4068) & bit, 0);
    }

    #[test]
    fn classic_ledc_routes_pwm_and_interrupt_through_gpio_and_dport() {
        let mut p = Peripherals::new([0; 6]);
        p.write32(0x3ff4_8070, 1 << 27); // PLL: APB 80 MHz
        p.write32(0x3ff0_00c0, 1 << 11);
        p.write32(0x3ff0_0104 + 4 * SRC_LEDC as u32, 12);
        p.write32(0x3ff5_9140, 8 | (16000 << 5) | (1 << 25));
        p.write32(0x3ff5_9008, 64 << 4);
        p.write32(0x3ff5_900c, (1 << 31) | (1 << 30) | (1 << 20) | (1 << 10));
        p.write32(0x3ff5_9000, 4);
        p.write32(0x3ff5_9188, (1 << 8) | 1);
        p.write32(0x3ff4_9048, (2 << 12) | (1 << 9));
        p.write32(0x3ff4_4540, 71);

        p.tick(48_000);
        let (hz, duty) = p.pwm_output(4).unwrap();
        assert!((hz - 5000.0).abs() < 0.001);
        assert_eq!(duty, 16384);
        assert_ne!(p.cpu_lines(0) & (1 << 12), 0);

        p.write32(0x3ff4_4540, 71 | (1 << 9));
        assert_eq!(p.pwm_output(4).unwrap().1, 49151);
    }

    /// `ledc_stop`(IDF v5.5.4 esp_driver_ledc/src/ledc.c:996-1007): IDLE_LV를 쓰고 SIG_OUT_EN을 끄면 채널이 그 값을 계속 낸다.
    /// 듀티가 있을 때와 0일 때, HS와 LS(PARA_UP), 매트릭스 반전을 함께 본다.
    #[test]
    fn 멈춘_LEDC_채널은_idle_값을_계속_낸다() {
        for (idle, duty, low_speed, invert) in (0..16).map(|n| (n & 1, n >> 1 & 1, n >> 2 & 1, n >> 3 & 1)) {
            let mut p = Peripherals::new([0; 6]);
            p.write32(0x3ff4_8070, 1 << 27); // PLL: APB 80 MHz
            p.write32(0x3ff0_00c0, 1 << 11);
            p.write32(0x3ff5_9190, 1); // LS 타이머도 APB
            let (timer, channel) = (0x3ff5_9140 + 0x20 * low_speed, 0x3ff5_9000 + 0xa0 * low_speed);
            p.write32(timer, 8 | 16000 << 5 | 1 << 25 | low_speed << 26);
            p.write32(channel + 8, (64 * duty) << 4);
            p.write32(channel + 12, 1 << 31 | 1 << 30 | 1 << 20 | 1 << 10);
            p.write32(channel, 4 | low_speed << 4);
            p.write32(0x3ff4_9048, 2 << 12 | 1 << 9);
            p.write32(0x3ff4_4540, (71 + 8 * low_speed) | (invert << 9));
            p.tick(48_000);
            assert!(p.pwm_output(4).is_some());
            p.write32(channel, 4 | idle << 3);
            p.write32(channel, idle << 3 | low_speed << 4);
            let level = idle ^ invert != 0;
            assert_eq!((p.gpio.driven(4), p.read32(0x3ff4_403c) >> 4 & 1, p.pwm_output(4)), (Some(level), u32::from(level), None), "idle {idle}, duty {duty}, LS {low_speed}, 반전 {invert}");
            assert_eq!(p.pad_state(4), Some(if level { PadState::High } else { PadState::Low }));
            p.write32(channel, 4 | low_speed << 4);
            assert_eq!(p.pad_state(4), None, "다시 켜면 파형이다");
        }
    }

    /// MCPWM0 with the servo example's settings (PLL_F160M / 2 / 80 = 1 MHz, a 20000-count period,
    /// 1500 counts high): the compare loads at the first timer wrap, TEZ raises PWM0's source.
    #[test]
    fn classic_mcpwm_routes_pwm_and_interrupt_through_gpio_and_dport() {
        let mut p = Peripherals::new([0; 6]);
        p.write32(0x3ff4_8070, 1 << 27); // PLL: APB 80 MHz
        p.write32(0x3ff0_0104 + 4 * SRC_PWM0 as u32, 12);
        p.write32(0x3ff5_e000, 1);
        p.write32(0x3ff5_e004, (19999 << 8) | 79);
        p.write32(0x3ff5_e03c, 1);
        p.write32(0x3ff5_e040, 1500);
        p.write32(0x3ff5_e050, 2 | (1 << 4));
        p.write32(0x3ff5_e008, 2 | (1 << 3));
        p.write32(0x3ff5_e110, 1 << 3);
        p.write32(0x3ff4_9048, (2 << 12) | (1 << 9));
        p.write32(0x3ff4_4540, 32);
        p.write32(0x3ff4_4024, 1 << 4); // GPIO_ENABLE_W1TS, as IDF's generator setup does
        assert!(p.pwm_output(4).is_none(), "PWM0's clock is gated");
        p.write32(0x3ff0_00c0, 1 << 17);
        assert_eq!(p.pwm_output(4), Some((50.0, 0)));
        p.tick(4_800_000);
        assert_eq!(p.pwm_output(4), Some((50.0, 4915)));
        assert_ne!(p.cpu_lines(0) & (1 << 12), 0);
        p.write32(0x3ff0_00c4, 1 << 17);
        assert!(p.pwm_output(4).is_none(), "held in reset");
    }

    #[test]
    fn app_cpu_follows_dport_control_bits() {
        let mut dport = Dport::new();
        assert_eq!(dport.core1_control(), (false, true, false));
        dport.write(0x30, 1);
        dport.write(0x2c, 0);
        assert_eq!(dport.core1_control(), (true, false, false));
    }

    #[test]
    fn dport_routes_cross_core_interrupts() {
        let mut dport = Dport::new();
        dport.write(0x104 + 24 * 4, 7);
        dport.write(0x218 + 24 * 4, 9);
        dport.write(0xdc, 1);
        let mut status = [0; 3];
        status[0] = 1 << SRC_FROM_CPU0;
        assert_eq!(dport.cpu_lines(0, &status), 1 << 7);
        assert_eq!(dport.cpu_lines(1, &status), 1 << 9);
        dport.write(0xdc, 0);
        status[0] = 0;
        assert_eq!(dport.cpu_lines(0, &status), 0);
    }

    #[test]
    fn dport_routes_gpio_uart_timers_and_watchdogs() {
        let mut p = Peripherals::new([0; 6]);
        p.write32(0x3ff4_8070, 1 << 27);

        p.write32(0x3ff0_0104 + 4 * SRC_GPIO as u32, 7);
        p.write32(0x3ff4_9048, (2 << 12) | (1 << 9) | (1 << 8));
        p.write32(0x3ff4_4098, (2 << 7) | (1 << 15));
        p.gpio.set_input(4, false);
        assert_ne!(p.cpu_lines(0) & (1 << 7), 0);
        assert_ne!(p.read32(0x3ff0_00ec) & (1 << SRC_GPIO), 0);

        p.write32(0x3ff0_0104 + 4 * SRC_UART0 as u32, 8);
        p.write32(0x3ff4_000c, 1 << 0);   // RXFIFO_FULL: a received byte raises it at once (RXFIFO_TOUT waits for the idle line)
        p.uart[0].host_input(b"x");
        assert_ne!(p.cpu_lines(0) & (1 << 8), 0);

        p.write32(0x3ff0_0104 + 4 * SRC_TG0_T0 as u32, 9);
        p.write32(
            0x3ff5_f000,
            (1 << 31) | (1 << 30) | (1 << 11) | (1 << 10) | (2 << 13),
        );
        p.write32(0x3ff5_f010, 10);
        p.write32(0x3ff5_f098, 1);
        p.tick(60);
        assert_ne!(p.cpu_lines(0) & (1 << 9), 0);

        p.write32(0x3ff0_0104 + 4 * SRC_RTC_CORE as u32, 11);
        p.rtc.0.ram.write(0x3c, 1 << 3);
        p.rtc.0.ram.write(0x44, 1 << 3);
        assert_ne!(p.source_status(0)[1] & (1 << (46 - 32)), 0);
        assert_eq!(p.source_status(0)[1] & (1 << (47 - 32)), 0);
        assert_ne!(p.cpu_lines(0) & (1 << 11), 0);
    }

    #[test]
    fn classic_lact_counts_and_raises_its_interrupt() {
        let mut p = Peripherals::new([0; 6]);
        p.write32(0x3ff4_8070, 1 << 27);
        let base = 0x3ff5_f000;
        p.write32(base + 0x84, 8);
        p.write32(base + 0x98, 1 << 3);
        p.write32(
            base + 0x70,
            (1 << 31) | (1 << 30) | (40 << 13) | (1 << 11) | (1 << 10),
        );

        p.tick(1_200); // 400 APB ticks, ten LACT ticks at the IDF's divider 40.
        p.write32(base + 0x80, 1);
        assert_eq!(p.read32(base + 0x78), 10);
        assert_eq!(p.read32(base + 0x9c) & (1 << 3), 1 << 3);
        assert_ne!(Device::irq_sources(&p.timg[0]) & (1 << 3), 0);
        p.write32(base + 0xa4, 1 << 3);
        assert_eq!(p.read32(base + 0x9c) & (1 << 3), 0);
    }

    #[test]
    fn classic_rtc_watchdog_requests_reset() {
        let mut p = Peripherals::new([0; 6]);


        p.write32(0x3ff4_80a4, 0x50d8_3aa1);
        p.write32(0x3ff4_8090, 2);
        p.write32(0x3ff4_808c, (1 << 31) | (3 << 28));
        p.tick(3_200);
        assert!(p.rtc.0.sw_reset);
        assert_eq!(p.rtc.0.reset_cause, esp_periph::RST_RTCWDT_SYS);
    }

    #[test]
    fn 타이머_그룹_watchdog의_리셋_원인은_그룹과_동작을_따른다() {
        // IDF v5.5.4 esp_rom/esp32/include/esp32/rom/rtc.h:81-85
        for (base, action, cause) in [(0x3ff5_f000, 3, 7), (0x3ff6_0000, 3, 8), (0x3ff5_f000, 2, 11), (0x3ff6_0000, 2, 11)] {
            let mut p = Peripherals::new([0; 6]);
            p.write32(0x3ff4_8070, 1 << 27); // PLL, APB 80 MHz
            p.write32(base + 0x50, 1_000);
            p.write32(base + 0x48, 1 << 31 | action << 29);
            p.tick(2_997); // APB 999클럭
            assert!(!p.rtc.0.sw_reset, "{base:#x} {action}");
            p.tick(3);
            assert_eq!((p.rtc.0.sw_reset, p.rtc.0.reset_cause), (true, cause), "{base:#x} {action}");
        }
    }

    #[test]
    fn classic_uart_reports_receive_fifo_pointers() {
        let mut p = Peripherals::new([0; 6]);
        p.uart[0].host_input(b"ok");
        assert_eq!((p.read32(0x3ff4_0060) >> 13) & 0x7ff, 2);
        assert_eq!(p.read32(0x3ff4_0000), b'o' as u32);
        assert_eq!((p.read32(0x3ff4_0060) >> 13) & 0x7ff, 1);
        assert_eq!(p.read32(0x3ff4_0060) & !(0x7ff << 13), 0);
        // A full 128-byte FIFO wraps the write pointer back to zero.
        p.uart[1].host_input(&[0x55; 128]);
        assert_eq!(p.read32(0x3ff5_0060), 0);
        assert_eq!(p.read32(0x3ff5_001c) & 0xff, 128);
    }

    #[test]
    fn classic_sha256_layout_hashes_one_block() {
        let mut sha = ClassicSha::new();
        let mut block = [0u8; 64];
        block[..3].copy_from_slice(b"abc");
        block[3] = 0x80;
        block[63] = 24;
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            sha.write((i * 4) as u32, u32::from_be_bytes(*word));
        }
        sha.write(0x90, 1);
        sha.write(0x98, 1);
        let got: Vec<u8> = (0..8).flat_map(|i| sha.read(i * 4).to_be_bytes()).collect();
        assert_eq!(got, [0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea,
                         0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22, 0x23,
                         0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c,
                         0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00, 0x15, 0xad]);
    }
    #[test]
    fn timer_edges_use_idf_sources_58_and_62_on_both_cores() {
        for (group, source, base) in [(0, 58, 0x3ff5_f000), (1, 62, 0x3ff6_0000)] {
            let mut p = Peripherals::new([0; 6]);
            p.write32(0x3ff4_8070, 1 << 27);
            for (core, map) in [(0, 0x3ff0_0104), (1, 0x3ff0_0218)] {
                p.write32(map + source * 4, 10);
                p.write32(map + (source - 1) * 4, 11);
                assert_eq!(p.cpu_lines(core), 0);
            }
            p.write32(base, (1 << 31) | (1 << 30) | (2 << 13) | (1 << 12) | (1 << 10));
            p.write32(base + 0x10, 2);
            p.write32(base + 0x98, 1);
            p.tick(12);
            assert_ne!(Device::irq_sources(&p.timg[group]) & (1 << 4), 0);
            for core in 0..2 { assert_eq!(p.cpu_lines(core), 1 << 10); }
            p.write32(base + 0xa4, 1);
            for core in 0..2 { assert_eq!(p.cpu_lines(core), 0); }
        }
    }

}
