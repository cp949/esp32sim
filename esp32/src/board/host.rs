//! 핀을 JS 부품에 넘기는 보드. 게스트의 핀 상태는 `HostSink`로 나가고, 부품의 입력은 `HostPort`로 들어온다.
use esp_soc::board::{BoardEdge, BoardModel, PadState};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// classic ESP32의 GPIO 번호는 0~39다.
const PINS: usize = 40;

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
    /// `route`는 코드가 고른 (SDA, SCL) GPIO다. 돌려주는 값은 ACK(0이 아님) 또는 읽은 바이트다.
    fn i2c(&self, op: I2cOp, address: u8, byte: u8, route: Option<(u8, u8)>) -> u8;
}

/// 부품이 에뮬레이터에 넣는 입력. 보드와 부품이 `Rc`로 나눠 갖는다.
#[derive(Default)]
pub struct HostPort {
    /// 보드가 마지막으로 불린 사이클.
    now: Cell<u64>,
    /// 시각 순서. 같은 시각이면 부른 순서다.
    edges: RefCell<Vec<BoardEdge>>,
    due: Cell<Option<u64>>,
    read: Cell<u64>,
}
impl HostPort {
    /// `cycle`에 핀의 입력을 바꾼다. 이미 지난 시각이면 다음 전달 때 시각 순서대로 넣는다. 없는 핀은 무시한다.
    pub fn edge(&self, cycle: u64, pin: u8, level: bool) {
        if usize::from(pin) >= PINS { return; }
        let mut edges = self.edges.borrow_mut();
        let at = edges.partition_point(|e| e.cycle <= cycle);
        edges.insert(at, BoardEdge { cycle, pin, level });
    }
    /// `HostSink::due`를 부를 시각. 하나만 두며, 부르고 나면 지워진다.
    pub fn set_due(&self, cycle: Option<u64>) { self.due.set(cycle); }
    /// 마지막으로 부른 뒤 읽힌 입력 핀의 비트(GPIO n이 비트 n). 레지스터를 통째로 읽으므로 그 레지스터의 입력 핀이 모두 켜진다.
    pub fn take_read(&self) -> u64 { self.read.take() }
}

pub struct HostBoard {
    port: Rc<HostPort>,
    sink: Box<dyn HostSink>,
    /// 마지막으로 알린 상태. `None`은 주변장치가 모는 핀이다.
    pins: [Option<PadState>; PINS],
}
impl HostBoard {
    pub fn new(port: Rc<HostPort>, sink: Box<dyn HostSink>) -> Self { Self { port, sink, pins: [Some(PadState::Input); PINS] } }
    fn set_pin(&mut self, cycle: u64, pin: usize, state: Option<PadState>) {
        if self.pins[pin] == state { return; }
        self.pins[pin] = state;
        if let Some(state) = state { self.sink.pin(cycle, pin as u8, state); }
    }
    fn is_input(state: Option<PadState>) -> bool { matches!(state, Some(PadState::Input | PadState::PullUp | PadState::PullDown)) }
}
impl BoardModel for HostBoard {
    fn name(&self) -> &'static str { "host" }
    fn uses_pad_states(&self) -> bool { true }
    fn pad_states(&mut self, cycle: u64, state: &dyn Fn(u8) -> Option<PadState>) {
        self.port.now.set(cycle);
        for pin in 0..PINS { self.set_pin(cycle, pin, state(pin as u8)); }
    }
    fn gpio_in_read(&mut self, mask: u64) {
        let inputs = self.pins.iter().enumerate().fold(0, |bits, (pin, &state)| bits | u64::from(Self::is_input(state)) << pin);
        self.port.read.set(self.port.read.get() | inputs & mask);
    }
    fn next_deadline(&self) -> Option<u64> {
        let edge = self.port.edges.borrow().first().map(|e| e.cycle);
        edge.into_iter().chain(self.port.due.get()).min().map(|at| at.max(self.port.now.get() + 1))
    }
    fn advance_to(&mut self, cycle: u64) {
        self.port.now.set(cycle);
        // 먼저 지운다. 호출 안에서 다음 시각을 다시 맡길 수 있다.
        if self.port.due.get().is_some_and(|at| at <= cycle) { self.port.due.set(None); self.sink.due(cycle); }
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

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Call { Pin(u64, u8, PadState), Pixels, Due(u64), I2c }
    /// 받은 호출을 모두 쌓고, `react`로 호출 안에서 `HostPort`를 다시 부른다.
    struct Rec { calls: RefCell<Vec<Call>>, port: Rc<HostPort>, react: fn(&HostPort, Call) }
    impl Rec {
        fn push(&self, call: Call) { self.calls.borrow_mut().push(call); (self.react)(&self.port, call); }
        fn pins(&self, pin: u8) -> Vec<PadState> { self.calls.borrow().iter().filter_map(|c| match *c { Call::Pin(_, p, s) if p == pin => Some(s), _ => None }).collect() }
        fn dues(&self) -> Vec<u64> { self.calls.borrow().iter().filter_map(|c| match *c { Call::Due(at) => Some(at), _ => None }).collect() }
    }
    impl HostSink for Rc<Rec> {
        fn pin(&self, cycle: u64, pin: u8, state: PadState) { self.push(Call::Pin(cycle, pin, state)); }
        fn pixels(&self, _cycle: u64, _pin: u8, _bits: &[bool]) { self.push(Call::Pixels); }
        fn due(&self, cycle: u64) { self.push(Call::Due(cycle)); }
        fn i2c(&self, _op: I2cOp, _address: u8, _byte: u8, _route: Option<(u8, u8)>) -> u8 { self.push(Call::I2c); 0 }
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
        let rec = Rc::new(Rec { calls: RefCell::default(), port: port.clone(), react });
        (bus(Box::new(HostBoard::new(port.clone(), Box::new(rec.clone())))), rec, port)
    }
    fn input(b: &mut SocBus, pin: u8) -> u32 { b.read32(GPIO_IN).unwrap() >> pin & 1 }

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
        }
        assert!(!esp_soc::NoBoard.uses_pad_states());
        for (uses, expected) in [(esp_soc::NoBoard.uses_pad_states(), 0), (true, 5)] {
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
}
