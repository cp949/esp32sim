//! 핀을 JS 부품에 넘기는 보드. 게스트의 핀 상태는 `HostSink`로 나가고, 부품의 입력은 `HostPort`로 들어온다.
use crate::periph::CPU_HZ;
use esp_periph::i2c::I2cDevice;
use esp_soc::board::{BoardEdge, BoardModel, PadState, SpiPins};
use esp_soc::uart::{UartInput, UartRoute};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

/// classic ESP32의 GPIO 번호는 0~39다.
const PINS: usize = 40;
/// 1 ms. 듀티와 주파수는 핀 변화 없이 바뀌므로 주변장치가 모는 핀을 이 간격으로 살핀다.
/// LEDC의 클럭을 끄는 것도 핀 변화가 아니다. 파형은 다음에 살필 때까지 이어진다.
const POLL: u64 = CPU_HZ / 1000;
/// 100 kHz의 주기. 이보다 짧은 파형은 주기를 가장 작은 정수배로 늘려 알린다. 게스트가 20 MHz를 정해도 알림이 넘치지 않는다.
const MIN_PERIOD: f64 = CPU_HZ as f64 / 100_000.0;

/// I2C 버스에서 일어난 일. 값은 JS 쪽 `host_i2c`의 `op`와 같다.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum I2cOp { Start = 0, Write = 1, Read = 2, Stop = 3 }

/// 에뮬레이터가 부품에 알리는 일. 받는 쪽은 호출 안에서 `HostPort`를 다시 불러도 된다.
pub trait HostSink {
    /// 핀 상태가 바뀌었다. 처음에는 모든 핀이 `Input`이라고 본다.
    fn pin(&self, cycle: u64, pin: u8, state: PadState);
    /// RMT가 핀으로 보낸 비트 묶음.
    fn pixels(&self, cycle: u64, pin: u8, bits: &[bool]);
    /// `HostPort::set_due`의 시각이 됐다. `cycle`은 지금 사이클이다.
    fn due(&self, cycle: u64);
    /// `route`는 이번 시작 때 컨트롤러가 이어진 (SDA, SCL) GPIO다. 모르면 `None`이다. `byte`는 시작이면 읽기 여부(1이 읽기), 쓰기면 보낸 바이트다.
    /// 돌려주는 값은 ACK(0이 아님) 또는 읽은 바이트다. 시작에 0을 돌려주면 다음 시작까지 부르지 않는다.
    /// 정지는 오지 않을 수 있다. 주소나 데이터가 NACK이거나, 중간에 핀을 옮기거나, 게스트가 리셋되거나, 정지 없이 다시 시작하면 그렇다.
    /// 그래서 시작을 받으면 그 버스의 부품 상태를 새로 시작한다. 정지는 마지막 시작의 주소로만 온다.
    /// 읽기와 정지의 `byte`는 0이다. 정지가 돌려주는 값은 쓰지 않는다.
    /// 버스가 빌려진 동안 부른다. 에뮬레이터를 다시 부르지 않는다. `HostPort`는 된다. 지금 사이클은 `HostPort::now`다.
    fn i2c(&self, op: I2cOp, address: u8, byte: u8, route: Option<(u8, u8)>) -> u8;
    /// SPI2나 SPI3의 전송 하나. `tx`는 보낸 바이트(명령, 주소, 데이터)고, `rx`는 0xff로 채운 받을 자리다. 속도, 모드, 비트 순서는 모른다.
    /// `pins.cs`는 지금 LOW를 내는 모든 핀이다. CS를 내린 `pin`이 먼저 온다. `i2c`와 같이 버스가 빌려진 동안 부른다.
    fn spi(&self, pins: SpiPins, tx: &[u8], rx: &mut [u8]);
    /// UART1이나 UART2가 보낸 바이트. `pins`는 그 TX가 이어진 핀의 비트고, `baud`는 설정하지 않았으면 `None`이다. UART0은 시리얼로 간다.
    /// FIFO에 쓴 때 온다. 바이트가 선을 지나는 시간만큼 실물보다 이르다. 뒤집은 신호는 `pins`에 없다.
    fn uart(&self, cycle: u64, pins: u64, baud: Option<u32>, byte: u8);
    /// DAC(GPIO 25, 26)의 전압(mV)이 바뀌었다. 꺼졌거나 코사인 발생기가 몰면 `None`이고, 처음에는 `None`이라고 본다.
    fn dac(&self, cycle: u64, pin: u8, millivolts: Option<u32>);
}

/// `HostPort::uart_send`로 받은 바이트 하나. `cycle`에 다 도착한다.
struct UartByte { cycle: u64, pin: u8, baud: u32, byte: u8 }

/// 부품이 에뮬레이터에 넣는 입력. 보드와 부품이 `Rc`로 나눠 갖는다.
#[derive(Default)]
pub struct HostPort {
    /// 보드가 마지막으로 불린 사이클.
    now: Cell<u64>,
    /// 시각 순서. 같은 시각이면 부른 순서다.
    edges: RefCell<Vec<BoardEdge>>,
    /// 시각 순서. 핀마다 앞의 바이트가 끝난 뒤에 다음 바이트가 온다.
    uart: RefCell<VecDeque<UartByte>>,
    due: Cell<Option<u64>>,
    read: Cell<u64>,
    open_drain: Cell<u64>,
}
impl HostPort {
    /// 지금 사이클. 버스의 시간이 갈 때마다 보드가 불리므로 `HostSink`의 어느 호출 안에서도 버스와 같다.
    pub fn now(&self) -> u64 { self.now.get() }
    /// `cycle`에 핀의 입력을 바꾼다. 이미 지난 시각이면 다음 전달 때 시각 순서대로 넣는다. 없는 핀은 무시한다.
    pub fn edge(&self, cycle: u64, pin: u8, level: bool) {
        if usize::from(pin) >= PINS { return; }
        let mut edges = self.edges.borrow_mut();
        let at = edges.partition_point(|e| e.cycle <= cycle);
        edges.insert(at, BoardEdge { cycle, pin, level });
    }
    /// 부품이 `pin`으로 `baud`의 속도로 보낸다. 지금이나, 그 핀에 앞서 맡긴 것이 끝난 때부터 바이트마다 10비트가 걸린다. 그 핀에 RX를 이은
    /// UART가 받는다. 속도가 3% 넘게 다르면 프레임 오류만 난다. 없는 핀과 0 baud는 무시한다.
    pub fn uart_send(&self, pin: u8, baud: u32, bytes: &[u8]) {
        if usize::from(pin) >= PINS || baud == 0 { return; }
        let mut queue = self.uart.borrow_mut();
        let start = queue.iter().rfind(|b| b.pin == pin).map_or(self.now.get(), |b| b.cycle);
        queue.extend(bytes.iter().zip(1..).map(|(&byte, n)| UartByte { cycle: start + (n * 10 * CPU_HZ).div_ceil(baud.into()), pin, baud, byte }));
        queue.make_contiguous().sort_by_key(|b| b.cycle);
    }
    /// `HostSink::due`를 부를 시각. 하나만 두며, 부르고 나면 지워진다.
    pub fn set_due(&self, cycle: Option<u64>) { self.due.set(cycle); }
    /// 마지막으로 부른 뒤 읽힌 입력 핀의 비트(GPIO n이 비트 n). 레지스터를 통째로 읽으므로 그 레지스터의 입력 핀이 모두 켜진다.
    pub fn take_read(&self) -> u64 { self.read.take() }
    /// 게스트가 핀을 열린 드레인으로 설정했는지. 없는 핀은 `false`다. 설정만 바뀌면 `HostSink`가 불리지 않는다.
    /// `HostSink::pin` 안에서는 그 변화를 낸 쓰기까지의 설정이다. ESP-IDF의 `gpio_set_direction`은 출력을 켜고 끈 뒤에 이 설정을 바꾼다.
    pub fn open_drain(&self, pin: u8) -> bool { usize::from(pin) < PINS && self.open_drain.get() >> pin & 1 != 0 }
}

/// LEDC나 MCPWM이 모는 핀의 파형.
struct Wave {
    /// HIGH와 LOW의 길이. 하나가 0이면 다른 쪽에 머문다. 둘 다 0이면 타이머가 멈춘 것이라 지금 값을 지킨다.
    on: u64,
    off: u64,
    high: bool,
    /// 지금 값이 시작된 시각과 끝나는 시각. 끝이 없으면 `u64::MAX`다.
    since: u64,
    until: u64,
}
impl Wave {
    fn widths((hz, duty): (f64, u32)) -> (u64, u64) {
        let period = CPU_HZ as f64 / hz;
        let period = ((period * (MIN_PERIOD / period).ceil().max(1.0)).round() as u64).max(1);
        let on = ((period as f64 * f64::from(duty) / 65535.0) as u64).min(period);
        (on, period - on)
    }
    fn state(&self) -> PadState { if self.high { PadState::High } else { PadState::Low } }
    /// 폭을 바꾼다. 지금 값도 새 폭을 따르므로 옛 폭과 새 폭 가운데 짧은 것보다 짧아지지 않는다.
    /// 바꾼 때가 낀 한 주기는 길이가 달라질 수 있다. HIGH가 새 폭을 넘긴 뒤 듀티를 줄이면 그만큼 길어진다.
    fn set(&mut self, (on, off): (u64, u64), cycle: u64) {
        if (self.on, self.off) == (on, off) { return; }
        (self.on, self.off) = (on, off);
        self.schedule(cycle);
    }
    /// `until`을 정한다. `cycle`보다 앞으로 가지 않는다.
    fn schedule(&mut self, cycle: u64) {
        let (len, other) = if self.high { (self.on, self.off) } else { (self.off, self.on) };
        self.until = if other == 0 { u64::MAX }
            else if len != 0 { self.since.saturating_add(len).max(cycle) }
            else if self.until == u64::MAX { cycle }
            else { self.until };   // 새 파형에 없는 값이다. 옛 폭은 채운다
    }
}

/// 버스 하나의 모든 주소를 `sink`에 묻는 장치. 회로가 실행 중에 바뀌므로 ACK는 부품이 정한다.
struct HostI2c { sink: Rc<dyn HostSink>, address: u8, route: Option<(u8, u8)> }
impl HostI2c {
    /// 붙이는 자리 번호. 7비트 주소가 아니라서 실제 주소와 겹치지 않는다.
    const SLOT: u8 = 0xff;
    fn call(&self, op: I2cOp, byte: u8) -> u8 { self.sink.i2c(op, self.address, byte, self.route) }
}
impl I2cDevice for HostI2c {
    fn set_route(&mut self, pins: Option<(u8, u8)>) { self.route = pins; }
    fn start_address(&mut self, _slot: u8, address: u8, read: bool) -> bool { self.address = address; self.call(I2cOp::Start, read.into()) != 0 }
    fn write(&mut self, b: u8) -> bool { self.call(I2cOp::Write, b) != 0 }
    fn read(&mut self) -> u8 { self.call(I2cOp::Read, 0) }
    fn stop(&mut self) { self.call(I2cOp::Stop, 0); }
}

pub struct HostBoard {
    port: Rc<HostPort>,
    sink: Rc<dyn HostSink>,
    /// GPIO, 풀, 멈춘 LEDC가 정한 상태. `None`은 주변장치가 모는 핀이다.
    pins: [Option<PadState>; PINS],
    /// 마지막으로 알린 상태. 핀을 모는 쪽이 바뀌어도 상태가 같으면 다시 알리지 않는다.
    told: [PadState; PINS],
    waves: [Option<Wave>; PINS],
    /// GPIO 25, 26의 마지막으로 알린 DAC 전압.
    dac: [Option<u32>; 2],
    /// 주변장치가 모는 핀을 다시 살필 시각. 그런 핀이 없으면 `u64::MAX`다.
    poll: u64,
    /// `poll`과 `waves`의 `until` 가운데 가장 이른 시각.
    next: u64,
}
impl HostBoard {
    pub fn new(port: Rc<HostPort>, sink: Box<dyn HostSink>) -> Self { Self { port, sink: sink.into(), pins: [Some(PadState::Input); PINS], told: [PadState::Input; PINS], waves: [const { None }; PINS], dac: [None; 2], poll: u64::MAX, next: u64::MAX } }
    fn tell(&mut self, cycle: u64, pin: usize, state: PadState) {
        if std::mem::replace(&mut self.told[pin], state) != state { self.sink.pin(cycle, pin as u8, state); }
    }
    fn set_pin(&mut self, cycle: u64, pin: usize, state: Option<PadState>) {
        if self.pins[pin] == state { return; }
        self.pins[pin] = state;
        if let Some(state) = state { self.waves[pin] = None; self.tell(cycle, pin, state); }
    }
    /// `cycle`까지의 상승과 하강을 모든 핀에 걸쳐 시각 순서로 알린다.
    fn run_waves(&mut self, cycle: u64) {
        while let Some((at, pin)) = self.waves.iter().enumerate().filter_map(|(pin, w)| Some((w.as_ref()?.until, pin))).min().filter(|&(at, _)| at <= cycle) {
            let Some(w) = &mut self.waves[pin] else { break };
            w.high = !w.high;
            w.since = at;
            w.schedule(at);
            let state = w.state();
            self.tell(at, pin, state);
        }
    }
    /// 주변장치가 모는 핀의 주파수와 듀티를 읽는다. RMT나 SPI가 모는 핀은 `clock`이 `None`이다.
    fn survey(&mut self, cycle: u64, clock: &dyn Fn(u8) -> Option<(f64, u32)>) {
        self.poll = u64::MAX;
        for pin in 0..PINS {
            if self.pins[pin].is_some() { continue; }
            self.poll = cycle + POLL;
            let widths = clock(pin as u8).filter(|c| c.0 > 0.0).map(Wave::widths);
            if let Some(w) = &mut self.waves[pin] { w.set(widths.unwrap_or((0, 0)), cycle); }
            else if let Some((on, off)) = widths {
                let mut w = Wave { on, off, high: on != 0, since: cycle, until: u64::MAX };
                w.schedule(cycle);
                self.tell(cycle, pin, w.state());
                self.waves[pin] = Some(w);
            }
        }
    }
    fn is_input(state: Option<PadState>) -> bool { matches!(state, Some(PadState::Input | PadState::PullUp | PadState::PullDown)) }
}
impl BoardModel for HostBoard {
    fn name(&self) -> &'static str { "host" }
    fn uses_pad_states(&self) -> bool { true }
    fn pad_states(&mut self, cycle: u64, state: &dyn Fn(u8) -> Option<PadState>) {
        self.port.now.set(cycle);
        for pin in 0..PINS { self.set_pin(cycle, pin, state(pin as u8)); }
        // 주변장치의 연결이나 값이 바뀌었을 수 있다. 같은 사이클의 다음 전달 때 살핀다.
        if self.pins.contains(&None) { self.poll = cycle; self.next = cycle; }
    }
    fn open_drain_pins(&mut self, pins: u64) { self.port.open_drain.set(pins); }
    fn gpio_in_read(&mut self, mask: u64) {
        let inputs = self.pins.iter().enumerate().fold(0, |bits, (pin, &state)| bits | u64::from(Self::is_input(state)) << pin);
        self.port.read.set(self.port.read.get() | inputs & mask);
    }
    fn next_deadline(&self) -> Option<u64> {
        let edge = self.port.edges.borrow().first().map(|e| e.cycle);
        let byte = self.port.uart.borrow().front().map(|b| b.cycle);
        edge.into_iter().chain(byte).chain(self.port.due.get()).chain((self.next != u64::MAX).then_some(self.next)).min().map(|at| at.max(self.port.now.get() + 1))
    }
    /// 같은 신호가 시각이 뭉개진 핀 변화로도 오지만, RMT 핀은 `pins`에서 `None`이라 알리지 않는다.
    fn rmt_frame(&mut self, pin: u8, bits: &[bool]) { self.sink.pixels(self.port.now.get(), pin, bits); }
    fn advance_inputs_with_clock(&mut self, cycle: u64, clock: &dyn Fn(u8) -> Option<(f64, u32)>) {
        self.port.now.set(cycle);
        if cycle >= self.next {
            self.run_waves(cycle);
            if cycle >= self.poll { self.survey(cycle, clock); self.run_waves(cycle); }
            self.next = self.waves.iter().flatten().map(|w| w.until).min().unwrap_or(u64::MAX).min(self.poll);
        }
        // 먼저 지운다. 호출 안에서 다음 시각을 다시 맡길 수 있다.
        if self.port.due.get().is_some_and(|at| at <= cycle) { self.port.due.set(None); self.sink.due(cycle); }
    }
    fn uses_uart_pins(&self) -> bool { true }
    fn uart_tx(&mut self, cycle: u64, route: UartRoute, byte: u8) { if route.port != 0 { self.sink.uart(cycle, route.tx_pins, route.baud, byte); } }
    fn uart_rx(&mut self, cycle: u64) -> Vec<UartInput> {
        let mut queue = self.port.uart.borrow_mut();
        if queue.front().is_none_or(|b| b.cycle > cycle) { return Vec::new(); }
        let due = queue.partition_point(|b| b.cycle <= cycle);
        let mut inputs: Vec<UartInput> = Vec::new();
        for b in queue.drain(..due) {
            match inputs.last_mut() {
                Some(last) if (last.pin, last.baud) == (b.pin, b.baud) => last.data.push(b.byte),
                _ => inputs.push(UartInput::new(b.pin, b.baud, vec![b.byte])),
            }
        }
        inputs
    }
    fn dac_outputs(&mut self, cycle: u64, outputs: &[(u8, u32)]) {
        for pin in [25, 26] {
            let volts = outputs.iter().find(|o| o.0 == pin).map(|o| o.1);
            if std::mem::replace(&mut self.dac[usize::from(pin) - 25], volts) != volts { self.sink.dac(cycle, pin, volts); }
        }
    }
    fn uses_spi_pins(&self) -> bool { true }
    fn spi_transfer_pins(&mut self, _host: u8, pins: SpiPins, tx: &[u8], rx_len: usize) -> Vec<u8> {
        let mut rx = vec![0xff; rx_len];
        self.sink.spi(pins, tx, &mut rx);
        rx
    }
    fn i2c_devices(&mut self) -> Vec<(u8, u8, Box<dyn I2cDevice>)> {
        [0, 1].map(|bus| (bus, HostI2c::SLOT, Box::new(HostI2c { sink: self.sink.clone(), address: 0, route: None }) as Box<dyn I2cDevice>)).into()
    }
    fn take_edges(&mut self) -> Vec<BoardEdge> {
        let mut edges = self.port.edges.borrow_mut();
        let n = edges.partition_point(|e| e.cycle <= self.port.now.get());
        edges.drain(..n).collect()
    }
}

#[cfg(test)]
#[allow(non_snake_case)]   // 테스트 이름에 상태와 레지스터 이름을 그대로 쓴다
mod tests {
    use super::*;
    use crate::bus::SocBus;
    use emu_core::Bus as _;
    use esp_soc::board::PadState::*;

    // IDF v5.5.4 soc/esp32/register/soc/gpio_reg.h:26,34,82,90,130,138.
    const OUT_W1TS: u32 = 0x3ff4_4008;
    const OUT_W1TC: u32 = 0x3ff4_400c;
    const ENABLE_W1TS: u32 = 0x3ff4_4024;
    const ENABLE_W1TC: u32 = 0x3ff4_4028;
    const GPIO_IN: u32 = 0x3ff4_403c;
    const GPIO_IN1: u32 = 0x3ff4_4040;
    // gpio_reg.h의 GPIO_PIN0_REG, 325 GPIO_PIN0_PAD_DRIVER(2).
    const PIN0: u32 = 0x3ff4_4088;
    const PAD_DRIVER: u32 = 1 << 2;
    // IDF v5.5.4 soc/esp32/register/soc/io_mux_reg.h:124,255. 값은 MCU_SEL 2(GPIO), FUN_DRV 2, FUN_IE.
    const MUX_GPIO2: u32 = 0x3ff4_9040;
    const MUX_GPIO18: u32 = 0x3ff4_9070;
    const PLAIN_INPUT: u32 = 0x2a00;
    const FUN_PU: u32 = 1 << 8;
    // IDF v5.5.4 soc/esp32/register/soc/rtc_cntl_reg.h:863,876 RTC_CNTL_CLK_CONF_REG(SOC_CLK_SEL 1은 PLL),
    // dport_reg.h:154,167 DPORT_CPU_PER_CONF_REG(CPUPERIOD_SEL 2는 240 MHz), rtc_io_reg.h:1095 RTC_IO_TOUCH_PAD0_REG.
    const CLK_CONF: u32 = 0x3ff4_8070;
    const CPU_PER_CONF: u32 = 0x3ff0_003c;
    const TOUCH_PAD0: u32 = 0x3ff4_8494;

    // IDF v5.5.4 dport_reg.h:934,958,960 DPORT_PERIP_CLK_EN_REG의 LEDC, RMT. gpio_reg.h:7065 GPIO_FUNC0_OUT_SEL_CFG_REG.
    const PERIP_CLK_EN: u32 = 0x3ff0_00c0;
    const OUT_SEL: u32 = 0x3ff4_4530;
    // soc/esp32/include/soc/gpio_sig_map.h:154,186,399 LEDC_HS_SIG_OUT0_IDX, RMT_SIG_OUT0_IDX, SIG_GPIO_OUT_IDX.
    const LEDC_SIG: u32 = 71;
    const RMT_SIG: u32 = 87;
    const GPIO_SIG: u32 = 256;
    // ledc_reg.h:11,1434(HSCH0, HSTIMER0). 채널은 0x14, 타이머는 8씩 떨어져 있다.
    const LEDC: u32 = 0x3ff5_9000;
    // reg_base.h:42 DR_REG_PWM0_BASE. mcpwm_reg.h:19,31,59,449,490,606 CLK_CFG, TIMER0_CFG0, TIMER0_CFG1, GEN0_STMP_CFG, GEN0_TSTMP_A, GEN0_A.
    // dport_reg.h:952 PWM0_CLK_EN(17), gpio_sig_map.h:80 PWM0_OUT0A_IDX.
    const MCPWM0: u32 = 0x3ff5_e000;
    const MCPWM_SIG: u32 = 32;
    // rmt_reg.h:30,78,2571 CH0CONF0, CH0CONF1, APB_CONF. RAM은 0x800부터다.
    const RMT: u32 = 0x3ff5_6000;
    /// 1 ms.
    const MS: u64 = 240_000;

    /// `HostSink::i2c`의 인자.
    type Transfer = (I2cOp, u8, u8, Option<(u8, u8)>);
    /// `HostSink::spi`의 핀, 보낸 바이트, 받을 바이트 수.
    type Spi = (SpiPins, Vec<u8>, usize);
    /// `HostSink::uart`의 인자.
    type Sent = (u64, u64, Option<u32>, u8);
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Call { Pin(u64, u8, PadState), Pixels(u64, u8, u32), Due(u64), I2c(Transfer) }
    /// 받은 호출을 모두 쌓고, `react`로 호출 안에서 `HostPort`를 다시 부른다.
    /// I2C에는 `answer`가 답한다. 처음에는 늘 0(NACK)이다.
    struct Rec { calls: RefCell<Vec<Call>>, port: Rc<HostPort>, react: fn(&HostPort, Call), answer: Cell<fn(I2cOp, u8) -> u8>, spi: RefCell<Vec<Spi>>, uart: RefCell<Vec<Sent>>, dac: RefCell<Vec<(u8, Option<u32>)>> }
    impl Rec {
        fn push(&self, call: Call) { self.calls.borrow_mut().push(call); (self.react)(&self.port, call); }
        fn pins(&self, pin: u8) -> Vec<PadState> { self.calls.borrow().iter().filter_map(|c| match *c { Call::Pin(_, p, s) if p == pin => Some(s), _ => None }).collect() }
        /// `pin`의 (시각, 상태).
        fn wave(&self, pin: u8) -> Vec<(u64, PadState)> { self.calls.borrow().iter().filter_map(|c| match *c { Call::Pin(at, p, s) if p == pin => Some((at, s)), _ => None }).collect() }
        fn dues(&self) -> Vec<u64> { self.calls.borrow().iter().filter_map(|c| match *c { Call::Due(at) => Some(at), _ => None }).collect() }
        fn transfers(&self) -> Vec<Transfer> { self.calls.borrow().iter().filter_map(|c| match *c { Call::I2c(transfer) => Some(transfer), _ => None }).collect() }
    }
    impl HostSink for Rc<Rec> {
        fn pin(&self, cycle: u64, pin: u8, state: PadState) { self.push(Call::Pin(cycle, pin, state)); }
        fn pixels(&self, cycle: u64, pin: u8, bits: &[bool]) { self.push(Call::Pixels(cycle, pin, bits.iter().fold(1, |word, &bit| word << 1 | u32::from(bit)))); }
        fn due(&self, cycle: u64) { self.push(Call::Due(cycle)); }
        fn i2c(&self, op: I2cOp, address: u8, byte: u8, route: Option<(u8, u8)>) -> u8 { self.push(Call::I2c((op, address, byte, route))); (self.answer.get())(op, address) }
        /// 받을 자리의 첫 바이트만 채운다.
        fn spi(&self, pins: SpiPins, tx: &[u8], rx: &mut [u8]) { self.spi.borrow_mut().push((pins, tx.to_vec(), rx.len())); if let Some(b) = rx.first_mut() { *b = 0x5a; } }
        fn uart(&self, cycle: u64, pins: u64, baud: Option<u32>, byte: u8) { self.uart.borrow_mut().push((cycle, pins, baud, byte)); }
        fn dac(&self, _: u64, pin: u8, millivolts: Option<u32>) { self.dac.borrow_mut().push((pin, millivolts)); }
    }
    /// 240 MHz로 맞춰 CPU 사이클과 버스 사이클이 같은 버스.
    fn bus(board: esp_soc::Board) -> SocBus {
        let mut b = SocBus::new(0, [0; 6]);
        b.write32(CLK_CONF, 1 << 27).unwrap();
        b.write32(CPU_PER_CONF, 2).unwrap();
        b.board = board;
        b.attach_board_devices();
        b
    }
    fn host(react: fn(&HostPort, Call)) -> (SocBus, Rc<Rec>, Rc<HostPort>) {
        let port = Rc::new(HostPort::default());
        let rec = Rc::new(Rec { calls: RefCell::default(), port: port.clone(), react, answer: Cell::new(|_, _| 0), spi: RefCell::default(), uart: RefCell::default(), dac: RefCell::default() });
        (bus(Box::new(HostBoard::new(port.clone(), Box::new(rec.clone())))), rec, port)
    }
    /// `cycles`만큼 간다. 엔진처럼 다음 일이 있는 시각마다 멈춘다.
    fn run(b: &mut SocBus, cycles: u64) {
        let end = b.cycles + cycles;
        while b.cycles < end { b.tick(esp_soc::SocBus::next_deadline(b).unwrap_or(u64::MAX).min(end - b.cycles) as u32); }
    }
    /// HS 타이머 `ch`: 10비트, APB(TICK_SEL), `hz`(나눗수가 18비트라 77 이상). IDF의 `ledc_timer_config`가 쓰는 값이다.
    fn timer(b: &mut SocBus, ch: u32, hz: u32) {
        let clock = b.read32(PERIP_CLK_EN).unwrap();
        b.write32(PERIP_CLK_EN, clock | 1 << 11).unwrap();
        b.write32(LEDC + 0x140 + 8 * ch, ((80_000_000u64 * 256 / 1024 / u64::from(hz)) as u32 * 32) | 1 << 25 | 10).unwrap();
    }
    /// HS 채널 `ch`의 듀티(1024가 100%). SIG_OUT_EN 뒤에 DUTY_START를 쓴다: `ledc_set_duty`, `ledc_update_duty`.
    /// IDF v5.5.4 ledc_reg.h:27 CONF0의 SIG_OUT_EN(2). 61,68,75,82 CONF1의 DUTY_START(31), DUTY_INC(30), DUTY_NUM(20부터), DUTY_CYCLE(10부터).
    fn duty(b: &mut SocBus, ch: u32, duty: u32) {
        let base = LEDC + 0x14 * ch;
        b.write32(base + 8, duty << 4).unwrap();
        b.write32(base + 12, 1 << 30 | 1 << 20 | 1 << 10).unwrap();
        b.write32(base, ch | 1 << 2).unwrap();
        b.write32(base + 12, 1 << 31 | 1 << 30 | 1 << 20 | 1 << 10).unwrap();
    }
    fn route(b: &mut SocBus, pin: u32, signal: u32) { b.write32(OUT_SEL + 4 * pin, signal).unwrap(); }
    /// `pin`에 PWM을 걸고 듀티가 적용될 때까지 간다. 그때까지의 알림은 버린다.
    fn pwm(b: &mut SocBus, rec: &Rec, pin: u32, ch: u32, hz: u32, value: u32) {
        timer(b, ch, hz);
        duty(b, ch, value);
        route(b, pin, LEDC_SIG + ch);
        latch(b, ch);
        rec.calls.borrow_mut().clear();
    }
    /// 하드웨어는 타이머가 한 바퀴 돌 때 듀티를 바꾸고 DUTY_START를 내린다.
    fn latch(b: &mut SocBus, ch: u32) { while b.read32(LEDC + 0x14 * ch + 12).unwrap() >> 31 != 0 { run(b, 240); } }
    /// 알린 변화 사이의 (상태, 길이). 마지막 상태는 뺀다.
    fn widths(wave: &[(u64, PadState)]) -> Vec<(PadState, u64)> { wave.windows(2).map(|w| (w[0].1, w[1].0 - w[0].0)).collect() }
    fn input(b: &mut SocBus, pin: u8) -> u32 { b.read32(GPIO_IN).unwrap() >> pin & 1 }

    #[test]
    fn spi_전송을_핀과_함께_알리고_답하지_않은_바이트는_ff다() {
        // IDF v5.5.4 soc/esp32/register/soc/spi_reg.h: SPI2(0x3ff6_4000)의 CMD, USER(MOSI 27, MISO 28), MOSI_DLEN, MISO_DLEN, W0.
        // gpio_sig_map.h의 HSPICLK 8, HSPIQ 9(MISO), HSPID 10(MOSI).
        const SPI2: u32 = 0x3ff6_4000;
        let (mut b, rec, _) = host(|_, _| {});
        b.write32(ENABLE_W1TS, 1 << 25 | 1 << 26 | 1 << 5).unwrap();
        route(&mut b, 25, 8);
        route(&mut b, 26, 10);
        b.write32(SPI2 + 0x1c, 1 << 27 | 1 << 28).unwrap();
        b.write32(SPI2 + 0x28, 15).unwrap();
        b.write32(SPI2 + 0x2c, 23).unwrap();
        b.write32(SPI2 + 0x80, 0x2211).unwrap();
        b.write32(SPI2, 1 << 18).unwrap();
        assert_eq!(b.read32(SPI2 + 0x80).unwrap() & 0xff_ffff, 0xff_ff5a);
        let [(pins, tx, rx)] = &rec.spi.borrow()[..] else { panic!("한 번이 아니다") };
        assert_eq!((pins.sclk, pins.mosi, pins.miso, tx.as_slice(), *rx), (1 << 25, 1 << 26, None, &[0x11, 0x22][..], 3));
        assert_eq!(pins.cs >> 5 & 1, 1, "GPIO5가 LOW를 낸다");
    }

    #[test]
    fn uart0은_알리지_않고_나머지는_보낸_즉시_알린다() {
        // reg_base.h DR_REG_UART_BASE, UART1_BASE, uart_reg.h UART_CLKDIV_REG(0x14). gpio_sig_map.h의 U1TXD 17.
        const UART0: u32 = 0x3ff4_0000;
        const UART1: u32 = 0x3ff5_0000;
        let (mut b, rec, _) = host(|_, _| {});
        b.write32(ENABLE_W1TS, 1 << 25).unwrap();
        route(&mut b, 25, 17);
        b.write32(UART1 + 0x14, 80_000_000 / 10_000).unwrap();
        b.write32(UART1 + 0x20, 1 << 27).unwrap();   // CONF0의 TICK_REF_ALWAYS_ON: APB
        b.write32(UART0, 0x41).unwrap();
        b.write32(UART1, 0x42).unwrap();
        assert_eq!(*rec.uart.borrow(), [(b.cycles, 1 << 25, Some(10_000), 0x42)]);
    }

    #[test]
    fn uart_입력은_핀마다_속도에_맞춰_나눠_준다() {
        let port = Rc::new(HostPort::default());
        let rec = Rc::new(Rec { calls: RefCell::default(), port: port.clone(), react: |_, _| {}, answer: Cell::new(|_, _| 0), spi: RefCell::default(), uart: RefCell::default(), dac: RefCell::default() });
        let mut board = HostBoard::new(port.clone(), Box::new(rec));
        let mut take = |at: u64| {
            board.advance_inputs_with_clock(at, &|_| None);
            board.uart_rx(at).into_iter().map(|i| (i.pin, i.baud, i.data)).collect::<Vec<_>>()
        };
        // 10000 baud의 한 바이트는 1 ms다.
        port.uart_send(16, 10_000, &[1, 2]);
        port.uart_send(26, 20_000, &[7]);
        port.uart_send(16, 10_000, &[3]);
        port.uart_send(40, 10_000, &[9]);
        port.uart_send(16, 0, &[9]);
        assert_eq!(take(MS / 2 - 1), []);
        assert_eq!(take(MS / 2), [(26, 20_000, vec![7])]);
        assert_eq!(take(MS), [(16, 10_000, vec![1])]);
        // 다 보낸 뒤에 넣은 것은 그때부터 센다. 늦게 받으면 밀린 것이 함께 온다.
        assert_eq!(take(4 * MS), [(16, 10_000, vec![2, 3])]);
        port.uart_send(16, 10_000, &[4]);
        assert_eq!(take(5 * MS - 1), []);
        assert_eq!(take(5 * MS), [(16, 10_000, vec![4])]);
        assert_eq!(board.next_deadline(), None);
        port.uart_send(16, 10_000, &[5]);
        assert_eq!(board.next_deadline(), Some(6 * MS));
    }

    #[test]
    fn dac의_전압이_바뀔_때만_알린다() {
        // IDF v5.5.4 rtc_io_reg.h RTC_IO_PAD_DAC1_REG: DAC 19~26, XPD_DAC 18, DAC_XPD_FORCE 10. sens_reg.h SENS_SAR_DAC_CTRL2_REG: DAC_CW_EN1 24.
        const DAC1: u32 = 0x3ff4_8484;
        const ON: u32 = 1 << 18 | 1 << 10;
        let (mut b, rec, _) = host(|_, _| {});
        for value in [128 << 19 | ON, 128 << 19 | ON | 1 << 17, 255 << 19 | ON] { b.write32(DAC1, value).unwrap(); }
        b.write32(0x3ff4_889c, 1 << 24).unwrap();
        b.write32(0x3ff4_889c, 0).unwrap();
        b.write32(DAC1, 0).unwrap();
        assert_eq!(*rec.dac.borrow(), [(25, Some(1656)), (25, Some(3300)), (25, None), (25, Some(3300)), (25, None)]);
    }

    #[test]
    fn 출력_레지스터를_바꾸면_핀_상태를_한_번씩_알린다() {
        let (mut b, rec, _) = host(|_, _| {});
        b.write32(MUX_GPIO2, PLAIN_INPUT).unwrap();
        b.write32(ENABLE_W1TS, 1 << 2).unwrap();
        b.write32(OUT_W1TS, 1 << 2).unwrap();
        b.write32(OUT_W1TS, 1 << 2).unwrap();         // 같은 값은 알리지 않는다
        b.write32(OUT_W1TC, 1 << 2).unwrap();
        b.write32(ENABLE_W1TC, 1 << 2).unwrap();
        assert_eq!(rec.pins(2), [PullDown, Input, Low, High, Low, Input]);
    }

    #[test]
    fn 풀업을_켠_입력은_PullUp으로_알린다() {
        let (mut b, rec, _) = host(|_, _| {});
        b.write32(MUX_GPIO18, PLAIN_INPUT | FUN_PU).unwrap();
        assert_eq!(rec.pins(18), [PullUp]);
    }

    #[test]
    fn 콜백_안의_open_drain은_그_변화를_낸_쓰기까지의_설정이다() {
        // 콜백 안에서 본 값을 GPIO19의 예약 시각에 남긴다. 아직 오지 않은 시각이라 시험이 꺼낼 때까지 남는다.
        let (mut b, rec, port) = host(|port, call| if let Call::Pin(_, 18, _) = call { port.edge(MS + u64::from(port.open_drain(18)), 19, true); });
        let seen = |port: &HostPort| port.edges.borrow_mut().drain(..).map(|e| e.cycle != MS).collect::<Vec<_>>();
        let pin18 = PIN0 + 4 * 18;
        assert!(!port.open_drain(18));
        // IDF v5.5.4 gpio.c의 gpio_set_direction은 출력을 켠 뒤 PAD_DRIVER를 쓴다.
        b.write32(OUT_W1TS, 1 << 18).unwrap();
        b.write32(ENABLE_W1TS, 1 << 18).unwrap();
        assert_eq!((seen(&port), port.open_drain(18)), (vec![false], false));
        b.write32(pin18, PAD_DRIVER).unwrap();        // 1을 내던 핀이 놓인다
        assert_eq!((seen(&port), port.open_drain(18)), (vec![true], true));
        b.write32(OUT_W1TC, 1 << 18).unwrap();
        b.write32(ENABLE_W1TC, 1 << 18).unwrap();
        assert_eq!((seen(&port), port.open_drain(18)), (vec![true, true], true));
        b.write32(pin18, 0).unwrap();                 // 놓은 핀은 설정만 바뀌면 알림이 없다
        assert_eq!((seen(&port), port.open_drain(18)), (vec![], false));
        assert_eq!(rec.pins(18), [High, Input, Low, Input]);
    }

    #[test]
    fn open_drain은_핀마다_따로이고_리셋하면_꺼진다() {
        let (mut b, _, port) = host(|_, _| {});
        for pin in [0, 25, 39] { b.write32(PIN0 + 4 * pin, PAD_DRIVER).unwrap(); }
        let on = |port: &HostPort| (0..=u8::MAX).filter(|&pin| port.open_drain(pin)).collect::<Vec<_>>();
        assert_eq!(on(&port), [0, 25, 39]);
        esp_soc::SocBus::reboot(&mut b, [0; 6]);
        assert_eq!(on(&port), []);
    }

    #[test]
    fn 콜백_안에서_예약한_입력이_제시각에_들어간다() {
        let (mut b, rec, port) = host(|port, call| if let Call::Pin(cycle, 5, Low) = call { port.edge(cycle + 2400, 19, true); });
        port.edge(0, 19, false);
        b.tick(100);
        let start = b.cycles;
        b.write32(ENABLE_W1TS, 1 << 5).unwrap();
        assert!(rec.calls.borrow().contains(&Call::Pin(start, 5, Low)));
        assert_eq!(esp_soc::SocBus::next_deadline(&b), Some(2400));
        b.tick(2399);
        assert_eq!((b.cycles - start, input(&mut b, 19)), (2399, 0));
        b.tick(1);
        assert_eq!((b.cycles - start, input(&mut b, 19)), (2400, 1));
    }

    #[test]
    fn 같은_시각에_여러_예약이_있어도_모두_들어간다() {
        let (mut b, _, port) = host(|port, call| if let Call::Pin(_, 5, Low) = call { port.edge(1, 23, false); });
        b.gpio_events = Some(Vec::new());
        // 같은 핀은 부른 순서를 지킨다. 늦게 부른 이른 시각은 앞으로 간다.
        for (cycle, pin, level) in [(500, 19, false), (500, 21, false), (500, 19, true), (500, 19, false), (400, 22, false)] { port.edge(cycle, pin, level); }
        port.edge(500, 40, true);   // 없는 핀
        b.tick(450);
        assert_eq!([19, 21, 22].map(|pin| input(&mut b, pin)), [1, 1, 0]);
        b.tick(50);
        assert_eq!([19, 21, 22].map(|pin| input(&mut b, pin)), [0, 0, 0]);
        assert_eq!(b.gpio_events.take().unwrap(), [(400, 22, false), (500, 19, false), (500, 21, false), (500, 19, true), (500, 19, false)]);
        // 이미 지난 시각도 바로 들어간다. 시각은 부른 그대로다.
        b.gpio_events = Some(Vec::new());
        b.write32(ENABLE_W1TS, 1 << 5).unwrap();
        assert_eq!(b.gpio_events.take().unwrap(), [(500, 5, false), (1, 23, false)]);
        assert_eq!(input(&mut b, 23), 0);
    }

    #[test]
    fn 늦게_넣은_예약도_시각_순서를_지킨다() {
        let (mut b, _, port) = host(|port, call| if let Call::Due(_) = call { port.edge(950, 19, false); });
        port.edge(0, 19, false);
        port.edge(1000, 19, true);
        port.set_due(Some(900));
        b.tick(1100);
        assert_eq!(input(&mut b, 19), 1);
    }

    #[test]
    fn 붙인_직후와_리셋_직후에_풀을_알린다() {
        let (mut b, rec, _) = host(|_, _| {});
        assert_eq!([2, 5, 18].map(|pin| rec.pins(pin)), [vec![PullDown], vec![PullUp], vec![]]);
        b.write32(MUX_GPIO2, PLAIN_INPUT).unwrap();
        b.write32(ENABLE_W1TS, 1 << 5).unwrap();
        rec.calls.borrow_mut().clear();
        esp_soc::SocBus::reboot(&mut b, [0; 6]);
        assert_eq!([2, 5, 18].map(|pin| rec.pins(pin)), [vec![PullDown], vec![PullUp], vec![]]);
    }

    #[test]
    fn set_due의_시각에_due를_한_번_부른다() {
        let (mut b, rec, port) = host(|port, call| if call == Call::Due(1000) { port.edge(1000, 19, false); port.set_due(Some(1500)); });
        port.set_due(Some(1000));
        assert_eq!(esp_soc::SocBus::next_deadline(&b), Some(1000));
        b.tick(999);
        assert_eq!(rec.dues(), []);
        b.tick(1);
        assert_eq!((rec.dues(), input(&mut b, 19)), (vec![1000], 0));
        b.tick(499);
        assert_eq!(rec.dues(), [1000]);
        b.tick(1);
        b.tick(1000);
        assert_eq!(rec.dues(), [1000, 1500]);
        port.set_due(Some(3000));
        port.set_due(None);
        b.tick(1000);
        assert_eq!(rec.dues(), [1000, 1500]);
    }

    #[test]
    fn GPIO_IN을_읽으면_입력_핀만_읽음으로_표시한다() {
        let (mut b, _, port) = host(|_, _| {});
        b.write32(MUX_GPIO18, PLAIN_INPUT | FUN_PU).unwrap();
        b.write32(ENABLE_W1TS, 1 << 5).unwrap();
        assert_eq!(port.take_read(), 0, "쓰기는 읽음이 아니다");
        b.read32(GPIO_IN).unwrap();
        let read = port.take_read();
        assert_eq!([2, 5, 18, 19].map(|pin| read >> pin & 1), [1, 0, 1, 1]);
        assert_eq!(port.take_read(), 0, "한 번 가져가면 비운다");
    }

    #[test]
    fn 읽은_레지스터의_있는_핀만_읽음으로_표시한다() {
        let (mut b, _, port) = host(|_, _| {});
        b.write32(ENABLE_W1TS, 1 << 5).unwrap();
        b.read32(GPIO_IN).unwrap();
        assert_eq!(port.take_read(), 0x0eff_ffff & !(1 << 5), "24, 28~31은 없는 핀이고 5는 출력이다");
        b.read32(GPIO_IN1).unwrap();
        assert_eq!(port.take_read(), 0xff << 32);
    }

    #[test]
    fn 칩이_리셋되면_몰던_핀을_Input으로_알린다() {
        let (mut b, rec, _) = host(|_, _| {});
        b.write32(ENABLE_W1TS, 1 << 18).unwrap();
        b.write32(OUT_W1TS, 1 << 18).unwrap();
        rec.calls.borrow_mut().clear();
        b.tick(10);
        esp_soc::SocBus::reboot(&mut b, [0; 6]);
        assert_eq!(*rec.calls.borrow(), [Call::Pin(10, 18, Input)]);
        b.write32(OUT_W1TS, 1 << 18).unwrap();
        assert_eq!(rec.pins(18), [Input], "리셋 뒤에는 몰지 않는다");
    }

    #[test]
    fn host_보드가_아니면_pad_states를_부르지_않는다() {
        /// `NoBoard`에 호출 수만 더한 보드.
        struct Count { uses: bool, calls: Rc<Cell<u32>> }
        impl BoardModel for Count {
            fn name(&self) -> &'static str { "count" }
            fn uses_gpio_edges(&self) -> bool { false }
            fn uses_pad_states(&self) -> bool { self.uses }
            fn pad_states(&mut self, _cycle: u64, _state: &dyn Fn(u8) -> Option<PadState>) { self.calls.set(self.calls.get() + 1); }
            fn gpio_in_read(&mut self, _mask: u64) { self.calls.set(self.calls.get() + 1); }
            fn open_drain_pins(&mut self, _pins: u64) { self.calls.set(self.calls.get() + 1); }
        }
        assert!(!esp_soc::NoBoard.uses_pad_states());
        for (uses, expected) in [(esp_soc::NoBoard.uses_pad_states(), 0), (true, 9)] {
            let calls = Rc::new(Cell::new(0));
            let mut b = bus(Box::new(Count { uses, calls: calls.clone() }));
            b.write32(ENABLE_W1TS, 1 << 2).unwrap();
            b.write32(MUX_GPIO2, PLAIN_INPUT).unwrap();
            b.write32(TOUCH_PAD0, 0).unwrap();
            b.write32(CLK_CONF, 1 << 27).unwrap();   // RTC_CNTL은 핀이 아니다
            b.read32(GPIO_IN).unwrap();
            assert_eq!(calls.get(), expected);
        }
    }

    #[test]
    fn PWM_1kHz_25퍼센트는_60000사이클_HIGH_180000사이클_LOW다() {
        let (mut b, rec, _) = host(|_, _| {});
        pwm(&mut b, &rec, 18, 0, 1000, 256);
        run(&mut b, 10 * MS);
        let widths = widths(&rec.wave(18));
        assert!(widths.len() >= 18, "{widths:?}");
        for pair in widths.windows(2) { assert_ne!(pair[0].0, pair[1].0); }
        for (state, width) in widths {
            let expected = match state { High => 60_000, Low => 180_000, _ => panic!("{state:?}") };
            assert!(width.abs_diff(expected) <= 1, "{state:?} {width}");
        }
        // 다음 변화 시각이 `next_deadline`에 있어, 멈춘 CPU도 제시각에 알린다.
        let count = rec.wave(18).len();
        while rec.wave(18).len() == count { let next = esp_soc::SocBus::next_deadline(&b).unwrap(); b.tick(next as u32); }
        assert_eq!(rec.wave(18)[count].0, b.cycles);
    }

    #[test]
    fn PWM_듀티_0과_100은_한_번만_알리고_고정된다() {
        for (value, state) in [(0, Low), (1024, High)] {
            let (mut b, rec, _) = host(|_, _| {});
            timer(&mut b, 0, 1000);
            duty(&mut b, 0, value);
            latch(&mut b, 0);
            rec.calls.borrow_mut().clear();
            route(&mut b, 18, LEDC_SIG);
            run(&mut b, 10 * MS);
            assert_eq!(rec.pins(18), [state]);
        }
    }

    #[test]
    fn PWM_듀티를_바꾸면_1ms_안에_새_폭이_나온다() {
        for hz in [1000, 5000] {
            let (mut b, rec, _) = host(|_, _| {});
            pwm(&mut b, &rec, 18, 0, hz, 256);
            run(&mut b, 3 * MS + 12_345);
            duty(&mut b, 0, 768);
            latch(&mut b, 0);
            let changed = b.cycles;
            run(&mut b, 4 * MS);
            let wave = rec.wave(18);
            let expected = 180_000 * 1000 / u64::from(hz);
            let first = wave.windows(2).find(|w| w[0].1 == High && (w[1].0 - w[0].0).abs_diff(expected) <= 1).expect("새 폭");
            assert!(first[0].0 <= changed + MS, "{} {changed}", first[0].0);
        }
    }

    /// `ledc_stop(idle)`: IDLE_LV(3)를 쓰고 SIG_OUT_EN(2)을 끈다. MicroPython의 `PWM.deinit()`이 부른다. GPIO 레지스터는 건드리지 않는다.
    #[test]
    fn ledc_stop은_idle_값으로_고정한다() {
        // 파형이 HIGH일 때와 LOW일 때 멈춘다. GPIO5는 리셋 때부터 풀업이다.
        for (pin, idle, at) in [18, 5].into_iter().flat_map(|pin| [0, 1].into_iter().flat_map(move |idle| (0..4).map(move |n| (pin, idle, n * MS / 4)))) {
            let (mut b, rec, _) = host(|_, _| {});
            pwm(&mut b, &rec, pin, 0, 1000, 512);
            run(&mut b, 2 * MS + at);
            b.write32(LEDC, 1 << 2 | idle << 3).unwrap();
            b.write32(LEDC, idle << 3).unwrap();
            let (stopped, state) = (b.cycles, if idle != 0 { High } else { Low });
            run(&mut b, 5 * MS);
            let wave = rec.wave(pin as u8);
            let &(last, told) = wave.last().unwrap();
            assert!(told == state && last <= stopped, "GPIO{pin}, idle {idle}, {at}: {last} {told:?}, 멈춘 때 {stopped}");
            // 다시 켜면 이어서 나오고, GPIO 출력으로 돌리면 출력 값이 된다.
            duty(&mut b, 0, 256);
            run(&mut b, 5 * MS);
            assert!(rec.wave(pin as u8).len() >= wave.len() + 8);
            b.write32(ENABLE_W1TS, 1 << pin).unwrap();
            route(&mut b, pin, GPIO_SIG);
            let stopped = b.cycles;
            run(&mut b, 5 * MS);
            assert!(rec.wave(pin as u8).last().is_some_and(|&(at, state)| at <= stopped && state == Low));
        }
    }

    #[test]
    fn PWM_핀의_연결을_풀면_패드_상태로_돌아간다() {
        // 출력을 끈 GPIO로 돌린다. GPIO18은 풀이 없고 GPIO5는 리셋 때부터 풀업이다.
        for (pin, idle) in [(18, Input), (5, PullUp)] {
            let (mut b, rec, _) = host(|_, _| {});
            pwm(&mut b, &rec, pin, 0, 1000, 256);
            run(&mut b, MS / 2);
            route(&mut b, pin, GPIO_SIG);
            let stopped = b.cycles;
            run(&mut b, 5 * MS);
            assert_eq!(rec.wave(pin as u8).last(), Some(&(stopped, idle)));
        }
    }

    /// 24비트 한 묶음: 1은 64/36, 0은 32/68 APB 틱. 끝 표시는 0이다.
    /// IDF v5.5.4 rmt_reg.h:60,73 CONF0의 MEM_SIZE(24부터), DIV_CNT(0부터). 81,93,138,156 CONF1의 IDLE_OUT_EN(19), REF_ALWAYS_ON(17, APB), MEM_RD_RST(3), TX_START(0).
    fn send_pixel(b: &mut SocBus, grb: u32) {
        let clock = b.read32(PERIP_CLK_EN).unwrap();
        b.write32(PERIP_CLK_EN, clock | 1 << 9).unwrap();
        b.write32(RMT + 0xf0, 1).unwrap();
        b.write32(RMT + 0x20, 1 << 24 | 1).unwrap();
        for i in 0..24 {
            let (high, low) = if grb >> (23 - i) & 1 != 0 { (64, 36) } else { (32, 68) };
            b.write32(RMT + 0x800 + 4 * i, high | 1 << 15 | low << 16).unwrap();
        }
        b.write32(RMT + 0x800 + 4 * 24, 0).unwrap();
        b.write32(RMT + 0x24, 1 << 19 | 1 << 17 | 1 << 3 | 1).unwrap();
    }

    #[test]
    fn RMT_핀은_pixels만_알리고_pin은_알리지_않는다() {
        let (mut b, rec, _) = host(|_, _| {});
        route(&mut b, 18, RMT_SIG);
        rec.calls.borrow_mut().clear();
        run(&mut b, 999);
        send_pixel(&mut b, 0xa5_0ff0);
        run(&mut b, 3 * MS);
        // 24비트 x 100틱 x 3사이클 뒤에 끝난다.
        assert_eq!(*rec.calls.borrow(), [Call::Pixels(999 + 7200, 18, 1 << 24 | 0xa5_0ff0)]);
    }

    #[test]
    fn PWM_핀을_RMT로_바꾸면_파형이_바로_멈춘다() {
        let (mut b, rec, _) = host(|_, _| {});
        pwm(&mut b, &rec, 18, 0, 20_000, 512);
        pwm(&mut b, &rec, 19, 1, 1000, 512);
        run(&mut b, MS);
        route(&mut b, 18, RMT_SIG);
        rec.calls.borrow_mut().clear();
        send_pixel(&mut b, 1);
        run(&mut b, 5 * MS);
        assert_eq!(rec.pins(18), []);
        assert!(rec.pins(19).len() >= 9, "다른 핀의 PWM은 이어진다");
    }

    /// 듀티, 주파수, 매트릭스를 다시 써도 옛 폭과 새 폭 가운데 짧은 것보다 짧은 폭은 없다.
    #[test]
    fn PWM_설정을_바꿔도_짧은_폭이_끼지_않는다() {
        // (주파수, 듀티)의 HIGH와 LOW 길이. 없는 쪽은 제한하지 않는다.
        let shape = |(hz, duty): (u32, u32)| { let period = 240_000_000 / u64::from(hz); let on = period * u64::from(duty) / 1024; [on, period - on].map(|n| if n == 0 { u64::MAX } else { n }) };
        for (from, to) in [((1000, 256), (1000, 768)), ((1000, 768), (1000, 256)), ((1000, 512), (1000, 0)), ((1000, 0), (1000, 512)), ((1000, 512), (1000, 1024)), ((1000, 1024), (1000, 512)), ((100, 154), (100, 51)), ((100, 512), (1000, 512)), ((1000, 512), (100, 512))] {
            for step in 0..12 {
                let (mut b, rec, _) = host(|_, _| {});
                pwm(&mut b, &rec, 18, 0, from.0, from.1);
                run(&mut b, 20 * MS + step * 21_111);
                if from.0 != to.0 { timer(&mut b, 0, to.0); }
                duty(&mut b, 0, to.1);
                route(&mut b, 18, LEDC_SIG);
                run(&mut b, 60 * MS);
                let wave = rec.wave(18);
                let ([a_on, a_off], [b_on, b_off]) = (shape(from), shape(to));
                // 첫 알림은 `pwm`이 버린 앞부분에서 이어지므로 뺀다.
                for (state, width) in widths(&wave).into_iter().skip(1) {
                    let least = if state == High { a_on.min(b_on) } else { a_off.min(b_off) };
                    assert!(width + 80 >= least, "{from:?} -> {to:?} step {step}: {state:?} {width} < {least}");
                }
                assert!(wave.windows(2).all(|w| w[0].1 != w[1].1 && w[0].0 < w[1].0), "{from:?} -> {to:?}: {wave:?}");
                match to.1 { 0 => assert_eq!(wave.last().unwrap().1, Low), 1024 => assert_eq!(wave.last().unwrap().1, High), _ => {} }
            }
        }
    }

    #[test]
    fn 타이머를_멈추면_값을_지키고_다시_돌리면_이어진다() {
        let (mut b, rec, _) = host(|_, _| {});
        pwm(&mut b, &rec, 18, 0, 1000, 512);
        run(&mut b, 2 * MS);
        let conf = b.read32(LEDC + 0x140).unwrap();
        b.write32(LEDC + 0x140, conf | 1 << 23).unwrap();   // HSTIMER0_PAUSE
        run(&mut b, 2 * MS);
        rec.calls.borrow_mut().clear();
        run(&mut b, 5 * MS);
        assert_eq!(rec.pins(18), []);
        b.write32(LEDC + 0x140, conf).unwrap();
        run(&mut b, 5 * MS);
        assert!(rec.pins(18).len() >= 7);
    }

    #[test]
    fn 여러_PWM과_예약_입력이_시각_순서로_나온다() {
        // GPIO18이 오를 때마다 100사이클 뒤 GPIO21을 올리고 200사이클 뒤 내린다.
        let (mut b, rec, _) = host(|port, call| if let Call::Pin(at, 18, High) = call { port.edge(at + 100, 21, true); port.edge(at + 200, 21, false); });
        pwm(&mut b, &rec, 18, 0, 5000, 512);
        pwm(&mut b, &rec, 19, 1, 7000, 300);
        b.gpio_events = Some(Vec::new());
        // 다음 시각을 지나쳐 가도 순서는 그대로다.
        for _ in 0..50 { b.tick(100_000); }
        let calls: Vec<u64> = rec.calls.borrow().iter().filter_map(|c| match *c { Call::Pin(at, _, _) => Some(at), _ => None }).collect();
        assert!(calls.len() > 300);
        assert!(calls.is_sorted());
        let inputs: Vec<_> = b.gpio_events.take().unwrap().into_iter().filter(|e| e.1 == 21).collect();
        assert!(inputs.len() > 100 && inputs.iter().map(|e| e.0).is_sorted());
        for (rise, fall) in inputs.iter().zip(&inputs[1..]).step_by(2) { assert_eq!((rise.2, fall.2, fall.0 - rise.0), (true, false, 100)); }
    }

    #[test]
    fn 주변장치에서_GPIO로_돌아와도_같은_상태는_다시_알리지_않는다() {
        let (mut b, rec, _) = host(|_, _| {});
        b.write32(ENABLE_W1TS, 1 << 18).unwrap();
        timer(&mut b, 0, 1000);
        duty(&mut b, 0, 0);
        latch(&mut b, 0);
        route(&mut b, 18, LEDC_SIG);
        run(&mut b, 2 * MS);
        route(&mut b, 18, GPIO_SIG);
        run(&mut b, 2 * MS);
        assert_eq!(rec.pins(18), [Low]);
        b.write32(OUT_W1TS, 1 << 18).unwrap();
        assert_eq!(rec.pins(18), [Low, High]);
    }

    #[test]
    fn PWM이_100kHz를_넘으면_주기를_정수배로_늘려_알린다() {
        // 나눗수 1, 2비트: 80 MHz / 4 = 20 MHz. 나눗수 2.5, 8비트: 125 kHz는 2배로 늘린다. 100 kHz는 그대로다.
        for (bits, divider, value, high, low) in [(2, 256, 1, 600, 1800), (8, 640, 64, 960, 2880), (8, 800, 64, 600, 1800)] {
            let (mut b, rec, _) = host(|_, _| {});
            timer(&mut b, 0, 1000);
            b.write32(LEDC + 0x140, divider << 5 | 1 << 25 | bits).unwrap();
            duty(&mut b, 0, value);
            latch(&mut b, 0);
            route(&mut b, 18, LEDC_SIG);
            rec.calls.borrow_mut().clear();
            run(&mut b, MS);
            let widths = widths(&rec.wave(18));
            assert!((120..=200).contains(&widths.len()), "{}", widths.len());
            for (state, width) in widths { assert!(width.abs_diff(if state == High { high } else { low }) <= 1, "{state:?} {width}"); }
        }
    }

    #[test]
    fn PWM_중에_리셋되면_Input으로_알리고_파형을_멈춘다() {
        let (mut b, rec, _) = host(|_, _| {});
        pwm(&mut b, &rec, 18, 0, 1000, 512);
        run(&mut b, 2 * MS + 100);
        rec.calls.borrow_mut().clear();
        let at = b.cycles;
        esp_soc::SocBus::reboot(&mut b, [0; 6]);
        assert_eq!(rec.wave(18), [(at, Input)]);
        run(&mut b, 5 * MS);
        assert_eq!(rec.pins(18), [Input]);
    }

    #[test]
    fn RMT_핀을_GPIO로_돌리면_출력_값을_알린다() {
        let (mut b, rec, _) = host(|_, _| {});
        b.write32(ENABLE_W1TS, 1 << 18).unwrap();
        route(&mut b, 18, RMT_SIG);
        send_pixel(&mut b, 0x12_3456);
        run(&mut b, MS);
        assert_eq!(rec.pins(18), [Low], "보내는 동안은 pixels만 알린다");
        b.write32(OUT_W1TS, 1 << 18).unwrap();
        assert_eq!(rec.pins(18), [Low], "RMT가 모는 동안 GPIO_OUT은 핀에 나오지 않는다");
        route(&mut b, 18, GPIO_SIG);
        b.write32(OUT_W1TC, 1 << 18).unwrap();
        run(&mut b, MS);
        assert_eq!(rec.pins(18), [Low, High, Low]);
    }

    /// 160 MHz / 2 / 80 = 1 MHz로 1000을 세고 250까지 HIGH다. 비교 값은 타이머가 0일 때 적용된다.
    #[test]
    fn MCPWM이_모는_핀도_파형을_알린다() {
        let (mut b, rec, _) = host(|_, _| {});
        let clock = b.read32(PERIP_CLK_EN).unwrap();
        b.write32(PERIP_CLK_EN, clock | 1 << 17).unwrap();
        // CLK_CFG, TIMER0_CFG0(주기, 나눗수), GEN0_STMP_CFG, GEN0_TSTMP_A, GEN0_A(0에서 HIGH, A에서 LOW), TIMER0_CFG1(시작, 올려 세기).
        for (off, value) in [(0, 1), (4, 999 << 8 | 79), (0x3c, 1), (0x40, 250), (0x50, 2 | 1 << 4), (8, 2 | 1 << 3)] { b.write32(MCPWM0 + off, value).unwrap(); }
        b.write32(ENABLE_W1TS, 1 << 18).unwrap();
        route(&mut b, 18, MCPWM_SIG);
        run(&mut b, 3 * MS);
        rec.calls.borrow_mut().clear();
        run(&mut b, 5 * MS);
        let widths = widths(&rec.wave(18));
        assert!(widths.len() >= 8, "{widths:?}");
        for (state, width) in widths { assert!(width.abs_diff(if state == High { 60_000 } else { 180_000 }) <= 4, "{state:?} {width}"); }
    }

    // IDF v5.5.4 soc/esp32/register/soc/reg_base.h:31,52 DR_REG_I2C_EXT_BASE, DR_REG_I2C1_EXT_BASE.
    const I2C: [u32; 2] = [0x3ff5_3000, 0x3ff6_7000];
    // i2c_reg.h:284,305 I2C_ACK_ERR_INT_RAW, I2C_TRANS_COMPLETE_INT_RAW.
    const NACK: u32 = 1 << 10;
    const DONE: u32 = 1 << 7;
    // hal/esp32/include/hal/i2c_ll.h:30-46: byte_num(0), ack_en(8), op_code(11). RESTART 0, WRITE 1, READ 2, STOP 3, END 4.
    const RESTART: u32 = 0;
    const STOP: u32 = 3 << 11;
    const END: u32 = 4 << 11;
    fn send(bytes: u32) -> u32 { 1 << 11 | 1 << 8 | bytes }
    fn receive(bytes: u32) -> u32 { 2 << 11 | bytes }
    /// `port`의 SDA와 SCL을 GPIO에 잇는다. `i2c_param_config`와 `i2c_master`가 하는 일이다.
    /// gpio_sig_map.h:73-76,200-203 I2CEXT0(SCL 29, SDA 30), I2CEXT1(95, 96). gpio_reg.h:1689,1693 FUNC0_IN_SEL_CFG_REG, SIG0_IN_SEL.
    /// io_mux_reg.h:255,262,275,282,302,308 GPIO18, 19, 21, 22, 25, 26.
    fn wire(b: &mut SocBus, port: usize, (sda, scl): (u8, u8)) {
        for (pin, signal) in [(scl, [29, 95][port]), (sda, [30, 96][port])] {
            let mux = match pin { 18 => 0x70, 19 => 0x74, 21 => 0x7c, 22 => 0x80, 25 => 0x24, 26 => 0x28, _ => panic!("{pin}") };
            b.write32(0x3ff4_9000 + mux, PLAIN_INPUT | FUN_PU).unwrap();
            b.write32(0x3ff4_4130 + 4 * signal, 1 << 7 | u32::from(pin)).unwrap();
            route(b, pin.into(), signal);
        }
    }
    /// FIFO에 `bytes`를 넣고 명령을 돌린다. 돌려주는 값은 INT_RAW다. i2c_reg.h:22,203,258,266,357,688 CTR, FIFO_CONF, DATA, INT_RAW, INT_CLR, COMD0.
    fn transfer(b: &mut SocBus, port: usize, bytes: &[u8], commands: &[u32]) -> u32 {
        let base = I2C[port];
        b.write32(base + 0x24, u32::MAX).unwrap();
        b.write32(base + 0x18, 3 << 12).unwrap();
        for &byte in bytes { b.write32(base + 0x1c, byte.into()).unwrap(); }
        for (i, &command) in commands.iter().enumerate() { b.write32(base + 0x58 + 4 * i as u32, command).unwrap(); }
        b.write32(base + 4, 1 << 5).unwrap();
        b.read32(base + 0x20).unwrap()
    }

    #[test]
    fn 모든_주소의_시작이_sink로_온다() {
        let (mut b, rec, _) = host(|_, _| {});
        rec.answer.set(|_, address| u8::from(address == 0x27));
        wire(&mut b, 0, (21, 22));
        // MicroPython의 `scan()`은 0x08부터 0x77까지 묻는다.
        for address in 0x08..=0x77 {
            let int = transfer(&mut b, 0, &[address << 1], &[RESTART, send(1), STOP]);
            assert_eq!(int & (NACK | DONE), if address == 0x27 { DONE } else { NACK }, "{address:#x}");
        }
        let starts: Vec<_> = rec.transfers().into_iter().filter(|c| c.0 == I2cOp::Start).map(|c| (c.1, c.2)).collect();
        assert_eq!(starts, (0x08..=0x77).map(|address| (address, 0)).collect::<Vec<_>>());
        rec.calls.borrow_mut().clear();
        transfer(&mut b, 0, &[0x27 << 1 | 1], &[RESTART, send(1), STOP]);
        assert_eq!(rec.transfers()[0], (I2cOp::Start, 0x27, 1, Some((21, 22))), "읽기는 byte가 1이다");
        // 리셋 뒤에도 장치는 하나다.
        esp_soc::SocBus::reboot(&mut b, [0; 6]);
        rec.calls.borrow_mut().clear();
        wire(&mut b, 0, (21, 22));
        transfer(&mut b, 0, &[0x77 << 1], &[RESTART, send(1), STOP]);
        assert_eq!(rec.transfers(), [(I2cOp::Start, 0x77, 0, Some((21, 22)))]);
    }

    #[test]
    fn sink가_0을_돌려주면_NACK이다() {
        let (mut b, rec, _) = host(|_, _| {});
        wire(&mut b, 0, (21, 22));
        let start = (I2cOp::Start, 0x27, 0, Some((21, 22)));
        assert_eq!(transfer(&mut b, 0, &[0x4e, 1, 2], &[RESTART, send(3), STOP]) & (NACK | DONE), NACK);
        // IDF는 NACK 뒤에 정지만 따로 보낸다(esp_driver_i2c/i2c_master.c:561-564).
        transfer(&mut b, 0, &[], &[STOP]);
        assert_eq!(rec.transfers(), [start], "NACK 뒤에는 쓰기도 정지도 오지 않는다");
        // ACK를 살피지 않는 명령이어도 같다.
        rec.calls.borrow_mut().clear();
        transfer(&mut b, 0, &[0x4e, 1], &[RESTART, 1 << 11 | 2, receive(1), STOP]);
        assert_eq!(rec.transfers(), [start]);
        assert_eq!(b.read32(I2C[0] + 0x1c).unwrap(), 0xff, "아무도 몰지 않는 SDA는 1이다");
        // 0이 아니면 ACK다. 데이터 바이트의 NACK도 게스트에 간다.
        rec.answer.set(|op, _| if op == I2cOp::Start { 0x80 } else { 0 });
        rec.calls.borrow_mut().clear();
        assert_eq!(transfer(&mut b, 0, &[0x4e, 1, 2], &[RESTART, send(3), STOP]) & (NACK | DONE), NACK);
        transfer(&mut b, 0, &[], &[STOP]);
        assert_eq!(rec.transfers(), [start, (I2cOp::Write, 0x27, 1, Some((21, 22)))]);
    }

    #[test]
    fn 시작할_때_실제_SDA_SCL_번호를_넘긴다() {
        let (mut b, rec, _) = host(|_, _| {});
        // 핀을 옮기면 다음 시작부터 새 번호다.
        for pins in [(21, 22), (25, 26), (26, 25)] {
            wire(&mut b, 0, pins);
            transfer(&mut b, 0, &[0x4e], &[RESTART, send(1), STOP]);
            assert_eq!(rec.transfers().last(), Some(&(I2cOp::Start, 0x27, 0, Some(pins))));
        }
        // 출력만 GPIO로 돌리면 SDA가 어느 핀인지 모른다.
        route(&mut b, 26, GPIO_SIG);
        transfer(&mut b, 0, &[0x4e], &[RESTART, send(1), STOP]);
        assert_eq!(rec.transfers().last(), Some(&(I2cOp::Start, 0x27, 0, None)));
        assert_eq!(rec.transfers().len(), 4);
    }

    #[test]
    fn 쓰기_읽기_정지가_순서대로_온다() {
        use I2cOp::*;
        let (mut b, rec, _) = host(|_, _| {});
        rec.answer.set(|op, address| if op == Read { address ^ 0xff } else { 1 });
        wire(&mut b, 0, (21, 22));
        // 레지스터 번호를 쓰고 정지 없이 다시 시작해 두 바이트를 읽는다: `readfrom_mem`.
        let int = transfer(&mut b, 0, &[0xd0, 0x75, 0xd1], &[RESTART, send(2), RESTART, send(1), receive(2), STOP]);
        assert_eq!(int & (NACK | DONE), DONE);
        assert_eq!([(); 2].map(|_| b.read32(I2C[0] + 0x1c).unwrap()), [0x97, 0x97]);
        let pins = Some((21, 22));
        assert_eq!(rec.transfers(), [(Start, 0x68, 0, pins), (Write, 0x68, 0x75, pins), (Start, 0x68, 1, pins), (Read, 0x68, 0, pins), (Read, 0x68, 0, pins), (Stop, 0x68, 0, pins)]);
        // IDF는 긴 전송을 END로 나눠 보낸다. 나눠도 정지는 끝에 한 번이다.
        rec.calls.borrow_mut().clear();
        transfer(&mut b, 0, &[0x4e, 1], &[RESTART, send(2), END]);
        transfer(&mut b, 0, &[2], &[send(1), END]);
        transfer(&mut b, 0, &[], &[STOP]);
        assert_eq!(rec.transfers(), [(Start, 0x27, 0, pins), (Write, 0x27, 1, pins), (Write, 0x27, 2, pins), (Stop, 0x27, 0, pins)]);
    }

    #[test]
    fn 두_버스가_서로_다른_핀을_넘긴다() {
        use I2cOp::*;
        let (mut b, rec, _) = host(|_, _| {});
        rec.answer.set(|_, _| 1);
        wire(&mut b, 0, (21, 22));
        wire(&mut b, 1, (18, 19));
        // 버스 0이 끝나기 전에 버스 1이 다른 주소를 부른다. 주소와 핀은 버스마다 따로다.
        transfer(&mut b, 0, &[0x4e], &[RESTART, send(1), END]);
        transfer(&mut b, 1, &[0x78, 5], &[RESTART, send(2), STOP]);
        transfer(&mut b, 0, &[6], &[send(1), STOP]);
        let (first, second) = (Some((21, 22)), Some((18, 19)));
        assert_eq!(rec.transfers(), [(Start, 0x27, 0, first), (Start, 0x3c, 0, second), (Write, 0x3c, 5, second), (Stop, 0x3c, 0, second), (Write, 0x27, 6, first), (Stop, 0x27, 0, first)]);
    }

    /// 핀을 옮기면 컨트롤러가 고른 장치를 잊는다. 뒤따르는 쓰기와 정지는 부품에 오지 않는다.
    #[test]
    fn 전송_중에_핀을_옮기면_정지_없이_끊기고_다음_시작이_새로_온다() {
        use I2cOp::*;
        let (mut b, rec, _) = host(|_, _| {});
        rec.answer.set(|_, _| 1);
        wire(&mut b, 0, (21, 22));
        transfer(&mut b, 0, &[0x4e, 1], &[RESTART, send(2), END]);
        wire(&mut b, 0, (25, 26));
        transfer(&mut b, 0, &[2], &[1 << 11 | 1, STOP]);
        let (old, new) = (Some((21, 22)), Some((25, 26)));
        assert_eq!(rec.transfers(), [(Start, 0x27, 0, old), (Write, 0x27, 1, old)]);
        transfer(&mut b, 0, &[0x4e, 3], &[RESTART, send(2), STOP]);
        assert_eq!(rec.transfers()[2..], [(Start, 0x27, 0, new), (Write, 0x27, 3, new), (Stop, 0x27, 0, new)]);
    }

    #[test]
    fn I2C_호출_안에서_지금_사이클을_안다() {
        let (mut b, rec, _) = host(|port, call| if let Call::I2c((I2cOp::Start, ..)) = call { port.set_due(Some(port.now() + 700)); });
        wire(&mut b, 0, (21, 22));
        for wait in [1234, 5, 100_000] {
            b.tick(wait);
            let start = b.cycles;
            transfer(&mut b, 0, &[0x4e], &[RESTART, send(1), STOP]);
            run(&mut b, 1000);
            assert_eq!(rec.dues().last(), Some(&(start + 700)));
        }
    }

    #[test]
    fn I2C_호출_안에서_예약한_입력과_due가_들어간다() {
        let (mut b, rec, _) = host(|port, call| if let Call::I2c((I2cOp::Start, ..)) = call { port.edge(500, 19, false); port.set_due(Some(700)); });
        wire(&mut b, 0, (21, 22));
        transfer(&mut b, 0, &[0x4e], &[RESTART, send(1), STOP]);
        b.tick(500);
        assert_eq!((input(&mut b, 19), rec.dues()), (0, vec![]));
        b.tick(200);
        assert_eq!(rec.dues(), [700]);
    }
}
