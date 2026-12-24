//! 핀이 무엇에 이어졌는지. 레지스터의 연결만 본다. 주변장치가 켜졌는지, 신호가 흐르는지는 보지 않는다.
use crate::periph::{ClassicGpio, Peripherals};

/// 값은 `npm/src/Esp32Sim.ts`의 `PIN_FUNCTIONS` 순서와 같다.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PinFunction { None = 0, Gpio = 1, Pwm = 2, I2c = 3, Spi = 4, Uart = 5, Rmt = 6, Analog = 7, Other = 8 }

/// GPIO matrix의 출력 신호 번호. IDF v5.5.4 soc/esp32/include/soc/gpio_sig_map.h: HSPI 8~13, 61, 62, UART0 14~16, UART1 17, 18, I2CEXT0 29, 30,
/// PWM0 32~37, VSPI 63~70, LEDC 71~86, RMT 87~94, I2CEXT1 95, 96, PWM1 108~113, UART2 198, 199.
fn output(number: usize) -> PinFunction {
    match number {
        8..=13 | 61..=70 => PinFunction::Spi,
        14..=18 | 198 | 199 => PinFunction::Uart,
        29 | 30 | 95 | 96 => PinFunction::I2c,
        32..=37 | 71..=86 | 108..=113 => PinFunction::Pwm,
        87..=94 => PinFunction::Rmt,
        _ => PinFunction::Other,
    }
}
/// 핀에서 읽기만 하는 신호: RMT_SIG_IN 83~90, SPI의 MISO와 UART의 RXD, CTS, DSR. 둘째 값은 그 주변장치의 클럭 비트도 준다
/// (v5.5.4 soc/esp32/register/soc/dport_reg.h:945-967 DPORT_PERIP_CLK_EN_REG). 드라이버를 지워도 연결은 남고 클럭만 꺼지기 때문이다.
/// I2C는 출력도 이어져야 버스를 몬다. 출력이 끊긴 핀에 남은 입력 연결은 세지 않는다.
fn input(number: usize) -> Option<(PinFunction, u32)> {
    Some(match number {
        83..=90 => (PinFunction::Rmt, 9),
        8..=13 | 61 | 62 => (PinFunction::Spi, 6),
        63..=70 => (PinFunction::Spi, 16),
        14..=16 => (PinFunction::Uart, 2),
        17 | 18 => (PinFunction::Uart, 5),
        198 | 199 => (PinFunction::Uart, 23),
        _ => return None,
    })
}
/// GPIO matrix를 거치지 않는 IO_MUX 기능. IDF v5.5.4 soc/esp32/register/soc/io_mux_reg.h: U0(GPIO1, 3)은 0, U1(9, 10)과 U2(16, 17)는 4다.
/// HSPI와 VSPI는 1이고 핀은 `ClassicGpio::direct_signal`에 있다.
fn direct(pin: usize, function: u32) -> PinFunction {
    match (pin, function) {
        (1 | 3, 0) | (9 | 10 | 16 | 17, 4) => PinFunction::Uart,
        (_, 1) if ClassicGpio::direct_signal(pin).is_some() => PinFunction::Spi,
        _ => PinFunction::Other,
    }
}

impl Peripherals {
    pub fn pin_function(&self, pin: usize) -> PinFunction {
        let gpio = &self.gpio;
        if pin >= 40 { return PinFunction::None; }
        if gpio.rtc_pads >> pin & 1 != 0 { return PinFunction::Analog; }
        if !gpio.matrix_pad(pin) { return direct(pin, gpio.mux(pin) >> 12 & 7); }
        // GPIO_FUNCn_OUT_SEL_CFG: OEN_SEL(10)이면 출력은 GPIO_ENABLE을 따른다. IDF는 핀을 입력으로 바꿀 때 신호 번호를 두고 이것으로 끈다.
        let (config, enabled) = (gpio.gpio.func_out_sel[pin], gpio.gpio.enable >> pin & 1 != 0);
        let out = (config & 0x1ff) as usize;
        if pin < 34 && (enabled || out != 256 && config >> 10 & 1 == 0) {
            // 멈춘 LEDC는 정해진 값에 머문다. `pad_state`도 보통 출력으로 알린다.
            return if out == 256 || self.ledc.stopped(out) { PinFunction::Gpio } else { output(out) };
        }
        // ESP-IDF의 DAC 드라이버는 핀을 RTC에 넘기지 않고 디지털 입출력만 끈다.
        if self.adc.dac_outputs().iter().any(|&(dac, _)| usize::from(dac) == pin) { return PinFunction::Analog; }
        if !gpio.input_enabled(pin) { return PinFunction::None; }
        // GPIO_FUNCn_IN_SEL_CFG: SIG_IN_SEL(7)이면 비트 0~5의 핀을 신호 n에 잇는다.
        let clocks = self.dport.ram.read(0xc0);
        gpio.gpio.func_in_sel.iter().enumerate().filter(|&(_, &sel)| sel >> 7 & 1 != 0 && (sel & 0x3f) as usize == pin)
            .find_map(|(number, _)| input(number).filter(|&(_, clock)| clocks >> clock & 1 != 0)).map_or(PinFunction::Gpio, |(function, _)| function)
    }
}
