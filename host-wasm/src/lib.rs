//! npm 패키지 `@cp949/esp32sim`의 wasm. classic ESP32와 `host` 보드만 있다.
//!
//! 함수의 이름, 인자, 답은 `wasm/`(원본의 웹 페이지가 쓰는 모든 칩의 wasm)의 같은 이름과 맞춘다. 패키지가 쓰는 것만 둔다.
//! 순서는 `esp32sim_new` → `esp32sim_load`, `_load_at` → `esp32sim_wifi`, `_nat_relay` → `esp32sim_boot` → `esp32sim_run`과
//! `esp32sim_out_*`의 되풀이다.
#![cfg(target_arch = "wasm32")]
use esp_soc::observers::IrqLatency;
use esp_soc::web::WebServer;
use esp_soc::{Soc, SocBus, Stop};
use std::rc::Rc;

mod host;
// 원본의 파일을 그대로 쓴다. `super`의 `bytes`, `log`와 `Emu`의 `m.attach_nat`, `nat`, `nat_out`, `nat_left`에 기댄다.
#[path = "../../wasm/src/nat.rs"]
mod nat;

const MAC: [u8; 6] = [0x24, 0x6f, 0x28, 0, 0x11, 0x22];

#[link(wasm_import_module = "env")]
extern "C" { fn host_log(ptr: *const u8, len: usize); }

fn log(s: &str) {
    // SAFETY: `s`는 호출이 끝날 때까지 읽을 수 있고 JS는 포인터를 간직하지 않는다.
    unsafe { host_log(s.as_ptr(), s.len()) }
}

/// 성공은 0, 실패는 이유를 남기고 1.
fn status(what: &str, result: Result<(), String>) -> u32 {
    match result { Ok(()) => 0, Err(reason) => { log(&format!("[emu] {what}: {reason}")); 1 } }
}

struct Chip(esp32::Machine);
impl std::ops::Deref for Chip { type Target = esp32::Machine; fn deref(&self) -> &esp32::Machine { &self.0 } }
impl std::ops::DerefMut for Chip { fn deref_mut(&mut self) -> &mut esp32::Machine { &mut self.0 } }
impl Chip {
    /// `nat.rs`가 부른다.
    fn attach_nat(&mut self, nat: Option<esp_soc::nat::Nat>, local_ntp: bool) -> Result<(), String> { self.0.bus.attach_nat(nat, local_ntp) }
}

pub struct Emu {
    m: Chip,
    /// 마지막 `esp32sim_out_take`가 꺼낸 메시지
    out: Vec<(u8, Vec<u8>)>,
    nat: Option<esp_soc::nat::QueueHandle>,
    nat_out: Vec<u8>,
    nat_left: Vec<u8>,
    booted: bool,
    /// 부품의 입력 포트. JS가 `esp32sim_delete`까지 포인터를 쥔다
    host: Rc<esp32::board::host::HostPort>,
}

/// JS가 넘긴 바이트.
///
/// # Safety
/// `len`이 0이 아니면 `ptr`부터 `len`바이트를 읽을 수 있고, 답을 쓰는 동안 바뀌지 않아야 한다.
unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> &'a [u8] {
    // SAFETY: 부르는 쪽이 위의 조건을 지킨다.
    if len == 0 { &[] } else { unsafe { std::slice::from_raw_parts(ptr, len) } }
}

/// JS가 `esp32sim_load`, `esp32sim_in_text` 등에 넘길 바이트를 담는 자리.
#[no_mangle]
pub extern "C" fn esp32sim_alloc(len: usize) -> *mut u8 { Box::into_raw(vec![0u8; len.max(1)].into_boxed_slice()).cast() }

/// `esp32sim_alloc`의 자리를 돌려준다.
///
/// # Safety
/// `ptr`은 `esp32sim_alloc(len)`이 준 것이고 다시 쓰지 않아야 한다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_free(ptr: *mut u8, len: usize) {
    // SAFETY: 부르는 쪽이 같은 길이로 하나뿐인 소유권을 돌려준다.
    drop(unsafe { Vec::from_raw_parts(ptr, len.max(1), len.max(1)) });
}

/// 새 칩. `board`는 `host`만 받는다. flash는 1~32 MiB, PSRAM은 0이나 4 MiB다. 만들지 못하면 이유를 남기고 null이다.
///
/// # Safety
/// `bytes`의 조건을 따른다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_new(board: *const u8, len: usize, flash_mb: u32, psram_mb: u32) -> *mut Emu {
    std::panic::set_hook(Box::new(|info| log(&format!("[emu] panic: {info}"))));
    // SAFETY: 부르는 쪽이 읽을 수 있는 이름을 준다.
    let board = String::from_utf8_lossy(unsafe { bytes(board, len) });
    if board != "host" { log(&format!("[emu] unknown board '{board}'")); return std::ptr::null_mut(); }
    if flash_mb > 32 || !matches!(psram_mb, 0 | 4) { log("[emu] flash is 1 to 32 MiB, PSRAM 0 or 4 MiB"); return std::ptr::null_mut(); }
    let flash_bytes = (flash_mb.max(1) as usize) << 20;
    let (host, board) = host::board();
    let mut m = esp32::machine(MAC, flash_bytes);
    m.bus.board = board;
    m.bus.attach_board_devices();
    m.bus.set_flash_size(flash_bytes);
    if status("PSRAM", m.bus.set_psram_size((psram_mb as usize) << 20)) != 0 { return std::ptr::null_mut(); }
    m.console.mask = 2;
    m.console.capture = true;
    m.web = Some(WebServer::queued());
    m.web_restart = true;
    m.rt.enabled = false;                                    // wasm에는 std::time이 없다
    Box::into_raw(Box::new(Emu { m: Chip(m), out: Vec::new(), nat: None, nat_out: Vec::new(), nat_left: Vec::new(), booted: false, host }))
}

/// 칩을 없앤다. null은 무시한다.
///
/// # Safety
/// `e`는 null이거나 `esp32sim_new`가 준 것이고 다시 쓰지 않아야 한다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_delete(e: *mut Emu) {
    // SAFETY: 부르는 쪽이 하나뿐인 소유권을 돌려준다.
    if !e.is_null() { drop(unsafe { Box::from_raw(e) }); }
}

/// `esp_soc::LoadKind`의 파일 하나를 넣는다. 마스크 ROM의 ELF는 0이다.
///
/// # Safety
/// `e`는 다른 곳에서 쓰지 않는 살아 있는 칩이어야 한다. `ptr`과 `len`은 `bytes`의 조건을 따른다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_load(e: *mut Emu, kind: u32, ptr: *const u8, len: usize) -> u32 {
    // SAFETY: 부르는 쪽이 위의 조건을 지킨다.
    let (e, data) = unsafe { (&mut *e, bytes(ptr, len)) };
    status(&format!("load kind {kind}"), esp_soc::LoadKind::try_from(kind).and_then(|kind| e.m.load_input(kind, data)))
}

/// flash의 `offset`에 쓴다.
///
/// # Safety
/// `esp32sim_load`와 같다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_load_at(e: *mut Emu, offset: u32, ptr: *const u8, len: usize) -> u32 {
    // SAFETY: `esp32sim_load`와 같다.
    let (e, data) = unsafe { (&mut *e, bytes(ptr, len)) };
    status(&format!("flash {offset:#x}"), e.m.write_flash(offset as usize, data))
}

/// JIT을 켜거나 끈다. 꺼도 결과는 같다.
///
/// # Safety
/// `e`는 다른 곳에서 쓰지 않는 살아 있는 칩이어야 한다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_set_jit(e: *mut Emu, enabled: u32) {
    // SAFETY: 부르는 쪽이 위의 조건을 지킨다.
    for core in &mut unsafe { &mut *e }.m.cores { xtensa_lx7::Core::set_jit(core, enabled != 0); }
}

/// 시험용. 분석기 `irq-latency`를 붙인다. 분석기가 있으면 기다림을 건너뛰지 않으므로 `npm/test/wait.test.ts`가 비교에 쓴다.
/// 다른 이름은 1이다. 뒤의 두 인자는 `wasm/`의 함수와 모양을 맞춘 것이고 쓰지 않는다.
///
/// # Safety
/// `esp32sim_load`와 같다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_observer(e: *mut Emu, name: *const u8, len: usize, _arg: *const u8, _arg_len: usize) -> u32 {
    // SAFETY: `esp32sim_load`와 같다.
    let (e, name) = unsafe { (&mut *e, bytes(name, len)) };
    if name != b"irq-latency" { return 1; }
    e.m.add_observer(Box::new(IrqLatency::new(esp32::Esp32::CORES)));
    0
}

/// 가상 공유기. 한 줄이 하나이고 `ssid=이름,psk=비밀번호,chan=번호`다. 앞서 켠 NAT 중계는 끝난다.
///
/// # Safety
/// `esp32sim_load`와 같다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_wifi(e: *mut Emu, spec: *const u8, len: usize) -> u32 {
    // SAFETY: `esp32sim_load`와 같다.
    let (e, spec) = unsafe { (&mut *e, bytes(spec, len)) };
    status("wifi", lines(spec).and_then(|mut specs| {
        if specs.is_empty() { specs.push(String::new()); }
        let mut points = esp_soc::wifi::ApConfig::parse_all(&specs)?.into_iter();
        let first = points.next().ok_or("no access point")?;
        nat::end_relay(e);
        e.m.bus.attach_wifi(first, None)?;
        points.try_for_each(|point| e.m.bus.add_wifi_ap(point))
    }))
}

/// 검색에만 나오는 공유기. 한 줄이 하나이고 앞서 준 목록을 바꾼다. `esp32sim_wifi` 뒤에 부른다.
///
/// # Safety
/// `esp32sim_load`와 같다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_wifi_nearby(e: *mut Emu, specs: *const u8, len: usize) -> u32 {
    // SAFETY: `esp32sim_load`와 같다.
    let (e, specs) = unsafe { (&mut *e, bytes(specs, len)) };
    status("wifi nearby", lines(specs).and_then(|specs| {
        for (point, why) in e.m.bus.wifi_nearby(esp_soc::wifi::BeaconAp::parse_all(&specs)?)? {
            log(&format!("[emu] wifi nearby: '{}' left out: it has {why}", point.ssid));
        }
        Ok(())
    }))
}

fn lines(text: &[u8]) -> Result<Vec<String>, String> {
    let text = std::str::from_utf8(text).map_err(|_| "not UTF-8")?;
    Ok(text.lines().map(str::trim).filter(|line| !line.is_empty()).map(String::from).collect())
}

/// 마스크 ROM부터 켠다. `app_direct`가 0이 아니면 ROM 없이 0x10000의 앱을 바로 켠다.
///
/// # Safety
/// `esp32sim_set_jit`와 같다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_boot(e: *mut Emu, app_direct: u32) -> u32 {
    // SAFETY: `esp32sim_set_jit`와 같다.
    let e = unsafe { &mut *e };
    e.m.web_restart = app_direct == 0;
    let failed = if app_direct == 0 { e.m.boot_rom(); 0 } else { status("boot", e.m.boot_app(0x10000).map(|_| ())) };
    e.booted |= failed == 0;
    failed
}

/// `cycles`만큼 간다. 0이면 더 갈 수 있다. 칩의 리셋은 다시 켜고 이어 간다. 나머지는 멈춘 까닭이다: 2 모르는 명령, 3 중단점,
/// 4 예외 한도, 5 semihosting, 6 감시점, 7 비용 모델, 9 `esp32sim_boot`를 부르지 않았다.
///
/// # Safety
/// `esp32sim_set_jit`와 같다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_run(e: *mut Emu, cycles: u32, unix_ms: f64) -> u32 {
    // SAFETY: `esp32sim_set_jit`와 같다.
    let e = unsafe { &mut *e };
    if !e.booted { return 9; }
    esp_soc::host::set_unix_time_ms(unix_ms as u64);
    let m = &mut e.m;
    m.max_cycles = m.bus.cycles + u64::from(cycles);
    loop {
        match m.run(u64::MAX) {
            Stop::Halted | Stop::MaxInsns => return 0,
            Stop::SwReset => {
                let cause = m.bus.reset_cause();
                log(&format!("[emu] chip reset at t={:.3}s: cause {cause:#x} ({})", m.seconds(), esp_periph::reset_cause_name(cause)));
                m.reboot();
            }
            Stop::Unimplemented(pc, raw) => { log(&format!("[emu] unimplemented instruction at {pc:08x} {} (raw {raw:#x})", m.sym(pc))); return 2; }
            Stop::Ebreak(pc) => { log(&format!("[emu] ebreak at {pc:08x} {}", m.sym(pc))); return 3; }
            Stop::Breakpoint(_) => return 3,
            Stop::Exceptions(_) => return 4,
            Stop::Simcall(_) => return 5,
            Stop::Watch(..) => return 6,
            Stop::CostModel { reason, .. } | Stop::CostModelLifecycle { reason, .. } => { log(&format!("[emu] cost model: {reason}")); return 7; }
        }
    }
}

/// 지금까지 간 사이클. 240 MHz로 센다.
///
/// # Safety
/// `e`는 살아 있는 칩이고 고치는 호출과 겹치지 않아야 한다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_cycles(e: *mut Emu) -> f64 {
    // SAFETY: 부르는 쪽이 위의 조건을 지킨다.
    unsafe { &*e }.m.bus.cycles as f64
}

/// 시험용. 지금까지 실행한 명령 수.
///
/// # Safety
/// `esp32sim_cycles`와 같다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_insns(e: *mut Emu) -> f64 {
    // SAFETY: `esp32sim_cycles`와 같다.
    unsafe { &*e }.m.insns() as f64
}

/// 쌓인 메시지를 꺼내고 개수를 돌려준다. 아래 세 함수가 번호로 읽는다.
///
/// # Safety
/// `esp32sim_set_jit`와 같다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_out_take(e: *mut Emu) -> u32 {
    // SAFETY: `esp32sim_set_jit`와 같다.
    let e = unsafe { &mut *e };
    e.out = e.m.web.as_ref().map(|web| web.take_outbox()).unwrap_or_default();
    e.out.len() as u32
}

/// 메시지의 종류. 1은 JSON이다. 없는 번호는 0이다.
///
/// # Safety
/// `esp32sim_cycles`와 같다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_out_kind(e: *mut Emu, i: u32) -> u32 {
    // SAFETY: `esp32sim_cycles`와 같다.
    unsafe { &*e }.out.get(i as usize).map_or(0, |message| message.0.into())
}

/// 메시지의 바이트. 다음 `esp32sim_out_take`까지 유효하다. 없는 번호는 null이다.
///
/// # Safety
/// `esp32sim_cycles`와 같다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_out_ptr(e: *mut Emu, i: u32) -> *const u8 {
    // SAFETY: `esp32sim_cycles`와 같다.
    unsafe { &*e }.out.get(i as usize).map_or(std::ptr::null(), |message| message.1.as_ptr())
}

/// 메시지의 바이트 수. 없는 번호는 0이다.
///
/// # Safety
/// `esp32sim_cycles`와 같다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_out_len(e: *mut Emu, i: u32) -> usize {
    // SAFETY: `esp32sim_cycles`와 같다.
    unsafe { &*e }.out.get(i as usize).map_or(0, |message| message.1.len())
}

/// 웹 페이지의 JSON 메시지 하나(시리얼 입력 등)를 넣는다. UTF-8이 아니면 버린다.
///
/// # Safety
/// `esp32sim_load`와 같다.
#[no_mangle]
pub unsafe extern "C" fn esp32sim_in_text(e: *mut Emu, ptr: *const u8, len: usize) {
    // SAFETY: `esp32sim_load`와 같다.
    let (e, text) = unsafe { (&mut *e, std::str::from_utf8(bytes(ptr, len))) };
    if let (Some(web), Ok(text)) = (&e.m.web, text) { web.push_incoming(text.to_string()); }
}
