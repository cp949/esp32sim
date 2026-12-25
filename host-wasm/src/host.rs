//! `host` 보드의 wasm 함수. 핀, 네오픽셀, I2C, SPI, UART, DAC, 예약을 JS 부품에 알리고 부품의 입력을 받는다.
//!
//! JS는 `host_*` 안에서 `HostPort`를 받는 함수를 다시 불러도 된다. `Emu`를 받는 함수는 안 된다. `esp32sim_run`이 `&mut Emu`를
//! 쥐고 있다. 처음 상태를 알리는 `host_pin`은 `esp32sim_new` 안에서 오므로 그때 JS에는 아직 포인터가 없다.
use super::Emu;
use esp32::board::host::{HostBoard, HostPort, HostSink, I2cOp};
use esp_soc::board::{PadState, SpiPins};
use esp_soc::SocBus;
use std::rc::Rc;

#[link(wasm_import_module = "env")]
extern "C" {
    fn host_pin(cycle: f64, pin: u32, state: u32);
    fn host_pixels(cycle: f64, pin: u32, bits: *const u8, len: usize);
    fn host_due(cycle: f64);
    fn host_i2c(op: u32, address: u32, byte: u32, sda: i32, scl: i32) -> u32;
    fn host_spi(sclk: i32, mosi: i32, miso: i32, low: f64, tx: *const u8, tx_len: usize, rx: *mut u8, rx_len: usize);
    fn host_uart(cycle: f64, pins: f64, baud: u32, byte: u32);
    fn host_dac(cycle: f64, pin: u32, millivolts: i32);
}

/// 사이클은 f64로 넘긴다. 2^53까지 정확하고 240 MHz로 1년이 넘는다.
struct JsSink;
impl HostSink for JsSink {
    // SAFETY: 값만 넘긴다. JS가 다시 부르는 함수는 `HostPort`의 Cell과 RefCell만 만진다.
    fn pin(&self, cycle: u64, pin: u8, state: PadState) { unsafe { host_pin(cycle as f64, pin.into(), state as u32) } }
    // SAFETY: `bool`은 0이나 1인 1바이트다. JS는 호출이 끝난 뒤 포인터를 쓰지 않는다.
    fn pixels(&self, cycle: u64, pin: u8, bits: &[bool]) { unsafe { host_pixels(cycle as f64, pin.into(), bits.as_ptr().cast(), bits.len()) } }
    // SAFETY: `pin`과 같다.
    fn due(&self, cycle: u64) { unsafe { host_due(cycle as f64) } }
    fn i2c(&self, op: I2cOp, address: u8, byte: u8, route: Option<(u8, u8)>) -> u8 {
        let (sda, scl) = route.map_or((-1, -1), |(sda, scl)| (sda.into(), scl.into()));
        // SAFETY: `pin`과 같다.
        unsafe { host_i2c(op as u32, address.into(), byte.into(), sda, scl) as u8 }
    }
    fn spi(&self, pins: SpiPins, tx: &[u8], rx: &mut [u8]) {
        // 한 신호를 여러 핀에 낼 수 있다. 가장 낮은 번호를 알린다.
        let first = |mask: u64| if mask == 0 { -1 } else { mask.trailing_zeros() as i32 };
        // SAFETY: JS는 호출이 끝난 뒤 포인터를 쓰지 않고, `rx`에는 `rx.len()`바이트까지만 쓴다.
        unsafe { host_spi(first(pins.sclk), first(pins.mosi), pins.miso.map_or(-1, i32::from), pins.cs as f64, tx.as_ptr(), tx.len(), rx.as_mut_ptr(), rx.len()) }
    }
    // SAFETY: `pin`과 같다.
    fn uart(&self, cycle: u64, pins: u64, baud: Option<u32>, byte: u8) { unsafe { host_uart(cycle as f64, pins as f64, baud.unwrap_or(0), byte.into()) } }
    // SAFETY: `pin`과 같다.
    fn dac(&self, cycle: u64, pin: u8, millivolts: Option<u32>) { unsafe { host_dac(cycle as f64, pin.into(), millivolts.map_or(-1, |mv| mv as i32)) } }
}

/// `esp32sim_new`의 `host` 보드. `Emu`도 포트를 나눠 가져 보드보다 먼저 사라지지 않는다.
pub(crate) fn board() -> (Rc<HostPort>, esp_soc::Board) {
    let port = Rc::new(HostPort::default());
    (port.clone(), Box::new(HostBoard::new(port, Box::new(JsSink))))
}

/// 부품이 입력을 넣는 포트. `e`가 null이면 null이다. `esp32sim_delete(e)`까지 유효하고, 칩이 리셋돼도 같은 포트다.
///
/// # Safety
/// `e` must be null or a live emulator, and no mutable access may overlap this call.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_host_port(e: *mut Emu) -> *const HostPort {
    // SAFETY: The caller provides null or shared access to a live emulator.
    unsafe { e.as_ref() }.map_or(std::ptr::null(), |e| Rc::as_ptr(&e.host))
}

/// `cycle`에 핀의 입력을 바꾼다(`HostPort::edge`). 없는 핀과 유한하지 않은 시각은 무시한다. `host_*` 안에서 불러도 된다.
///
/// # Safety
/// `p` must be null or a pointer from `esp32sim_host_port` whose emulator has not been deleted.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_host_edge(p: *const HostPort, cycle: f64, pin: u32, level: u32) {
    // SAFETY: The emulator's `Rc` keeps the port alive; only shared references to it are ever made.
    if let (Some(p), Ok(pin), true) = (unsafe { p.as_ref() }, u8::try_from(pin), cycle.is_finite()) { p.edge(cycle as u64, pin, level != 0); }
}

/// `host_due`를 부를 시각(`HostPort::set_due`). 유한하지 않으면 예약을 지운다. `host_*` 안에서 불러도 된다.
///
/// # Safety
/// As `esp32sim_host_edge`.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_host_set_due(p: *const HostPort, cycle: f64) {
    // SAFETY: As `esp32sim_host_edge`.
    if let Some(p) = unsafe { p.as_ref() } { p.set_due(cycle.is_finite().then_some(cycle as u64)); }
}

/// 부품이 `pin`으로 보내는 UART 바이트(`HostPort::uart_send`). 없는 핀과 0 baud는 무시한다. `host_*` 안에서 불러도 된다.
///
/// # Safety
/// As `esp32sim_host_edge`. `ptr` must point to `len` readable bytes, or `len` must be 0.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_host_uart(p: *const HostPort, pin: u32, baud: u32, ptr: *const u8, len: usize) {
    // SAFETY: As `esp32sim_host_edge`.
    let (Some(p), Ok(pin)) = (unsafe { p.as_ref() }, u8::try_from(pin)) else { return };
    if ptr.is_null() || len == 0 { return; }
    // SAFETY: The caller provides `len` readable bytes at `ptr`.
    p.uart_send(pin, baud, unsafe { std::slice::from_raw_parts(ptr, len) });
}

/// 지금 사이클(`HostPort::now`). `host_*` 안에서는 `esp32sim_cycles`를 부를 수 없으므로 이것을 쓴다. 포트가 null이면 0이다.
///
/// # Safety
/// As `esp32sim_host_edge`.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_host_now(p: *const HostPort) -> f64 {
    // SAFETY: As `esp32sim_host_edge`.
    unsafe { p.as_ref() }.map_or(0.0, |p| p.now() as f64)
}

/// 마지막으로 부른 뒤 읽힌 입력 핀(`HostPort::take_read`). GPIO n이 비트 n이다. `host_*` 안에서 불러도 된다.
///
/// # Safety
/// As `esp32sim_host_edge`.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_host_take_read(p: *const HostPort) -> f64 {
    // SAFETY: As `esp32sim_host_edge`.
    unsafe { p.as_ref() }.map_or(0.0, |p| p.take_read() as f64)
}

/// 핀을 열린 드레인으로 설정했으면 1(`HostPort::open_drain`). 포트가 null이거나 없는 핀이면 0이다. `host_*` 안에서 불러도 된다.
///
/// # Safety
/// As `esp32sim_host_edge`.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_host_open_drain(p: *const HostPort, pin: u32) -> u32 {
    // SAFETY: As `esp32sim_host_edge`.
    let (Some(p), Ok(pin)) = (unsafe { p.as_ref() }, u8::try_from(pin)) else { return 0 };
    p.open_drain(pin).into()
}

/// 아날로그 핀의 전압. ADC가 없는 핀과 유한하지 않은 값은 무시한다. `host_*` 안에서 부르지 않는다.
///
/// # Safety
/// `e` must be null or a live emulator to which the caller has exclusive access.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_host_adc(e: *mut Emu, pin: u32, volts: f64) {
    // SAFETY: The caller provides null or exclusive access to a live emulator.
    let Some(e) = (unsafe { e.as_mut() }) else { return };
    let Some(pin) = u8::try_from(pin).ok().filter(|&pin| esp32::adc::valid_pin(pin)) else { return };
    if volts.is_finite() { e.m.bus.analog_set(pin, esp_periph::AnalogSource::Const(volts as f32)); }
}

/// 핀의 기능(`PinFunction`)의 값. `e`가 null이거나 없는 핀이면 0이다. `host_*` 안에서 부르지 않는다.
///
/// # Safety
/// `e` must be null or a live emulator, and no mutable access may overlap this call.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_host_pin_function(e: *const Emu, pin: u32) -> u32 {
    // SAFETY: The caller provides null or shared access to a live emulator.
    unsafe { e.as_ref() }.map_or(0, |e| e.m.bus.periph.pin_function(pin as usize) as u32)
}

/// null이면 비었다.
fn flash(e: Option<&Emu>) -> &[u8] { e.map_or(&[], |e| &e.m.bus.flash) }

/// 게스트가 쓴 대로인 flash 전체. 길이는 `esp32sim_flash_len`이다. `e`가 null이면 null이다. 다음 `esp32sim_run`이나
/// `esp32sim_load*`가 바꿀 수 있으니 바로 복사한다.
///
/// # Safety
/// `e` must be null or a live emulator, and no mutable access may overlap this call. The bytes must not be modified.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_flash_ptr(e: *const Emu) -> *const u8 {
    // SAFETY: The caller provides null or shared access to a live emulator.
    let flash = flash(unsafe { e.as_ref() });
    if flash.is_empty() { std::ptr::null() } else { flash.as_ptr() }
}

/// `esp32sim_flash_ptr`의 바이트 수. `e`가 null이면 0이다.
///
/// # Safety
/// `e` must be null or a live emulator, and no mutable access may overlap this call.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_flash_len(e: *const Emu) -> usize {
    // SAFETY: The caller provides null or shared access to a live emulator.
    flash(unsafe { e.as_ref() }).len()
}

/// 스테이션의 접속 상태(`esp_soc::wifi::WifiState`): 0 끊김, 1 접속 중, 2 비밀번호 틀림, 3 주소를 받음. `e`가 null이면 0이다.
///
/// # Safety
/// `e` must be null or a live emulator, and no mutable access may overlap this call.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_wifi_state(e: *mut Emu) -> u32 {
    // SAFETY: The caller provides null or shared access to a live emulator.
    unsafe { e.as_ref() }.map_or(0, |e| e.m.bus.periph.wifi.link.wifi_state((e.m.seconds() * 1e6) as u64) as u32)
}
