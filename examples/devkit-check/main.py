# 실물 ESP32와 에뮬레이터에서 같은 값을 재서 시리얼에 찍는다. 배선과 실행 방법은 README.md에 있다.
# main.py로 저장하고 켠다. 도중에 스스로 세 번 다시 켜지고, 마지막 줄은 "CHECK end"다.
import json, machine, os, time
from machine import ADC, DAC, I2C, PWM, Pin

STATE = 'devkit-check.json'  # 다시 켜진 뒤 이어서 할 일과, 그 전의 시각


def report(name, **values):
    print('CHECK', name, *('%s=%s' % (key, values[key]) for key in sorted(values)))


def spread(values):
    values = sorted(values)
    return {'min': values[0], 'med': values[len(values) // 2], 'max': values[-1]}


def leave(step):
    with open(STATE, 'w') as file:
        json.dump([step, time.time_ns() // 1000], file)
    time.sleep_ms(100)  # 시리얼이 다 나가게 둔다


def took(action):
    start = time.ticks_us()
    try:
        action()
    except OSError:
        pass  # 부품이 없어 응답이 없는 것이 맞다
    return time.ticks_diff(time.ticks_us(), start)


def pwm():
    out, read = Pin(18), Pin(19, Pin.IN)
    for freq, duty in ((50, 4915), (1000, 16384), (1000, 49152), (20000, 32768)):
        wave = PWM(out, freq=freq, duty_u16=duty)
        time.sleep_ms(50)
        for level in (1, 0):
            machine.time_pulse_us(read, level, 100000)  # 이미 시작한 펄스를 도중부터 잴 수 있어 버린다
            widths = [machine.time_pulse_us(read, level, 100000) for _ in range(20)]
            report('pwm', freq=freq, duty=duty, level=level, **spread(widths))
        wave.deinit()


def code_speed():
    out = Pin(18, Pin.OUT)

    def toggle():
        for _ in range(1000):
            out.value(1)
            out.value(0)

    report('toggle1000', **spread([took(toggle) for _ in range(5)]))
    for wait in (10, 100, 1000):
        report('sleep_us', us=wait, **spread([took(lambda: time.sleep_us(wait)) for _ in range(20)]))


def analog():
    dac, adc = DAC(Pin(25)), ADC(Pin(34), atten=ADC.ATTN_11DB)
    for code in (0, 16, 32, 64, 96, 128, 160, 192, 224, 240, 255):
        dac.write(code)
        time.sleep_ms(10)
        report('adc', dac=code, raw=spread([adc.read_u16() >> 4 for _ in range(25)])['med'],
               **spread([adc.read_uv() // 1000 for _ in range(25)]))
    Pin(25, Pin.IN)


def i2c():
    for freq in (100000, 400000):
        bus = I2C(0, scl=Pin(22), sda=Pin(21), freq=freq)
        report('i2c_scan', freq=freq, found=len(bus.scan()), **spread([took(bus.scan) for _ in range(3)]))
        report('i2c_nack', freq=freq, **spread([took(lambda: bus.writeto(0x3c, bytes(20))) for _ in range(10)]))


def pulls():
    for name, pull in (('up', Pin.PULL_UP), ('down', Pin.PULL_DOWN)):
        pin = Pin(4, Pin.IN, pull)
        time.sleep_ms(1)
        report('pull', pull=name, value=pin.value())
    Pin(4, Pin.IN, None)
    out, read = Pin(18, Pin.OPEN_DRAIN, value=1), Pin(19, Pin.IN, Pin.PULL_UP)
    for level in (1, 0, 1):
        out.value(level)
        time.sleep_ms(1)
        report('open_drain', write=level, own=out.value(), other=read.value())
    Pin(18, Pin.IN)
    Pin(19, Pin.IN, None)


def back(step, before):
    report(step, reset_cause=machine.reset_cause(), wake_reason=machine.wake_reason(),
           ms=(time.time_ns() // 1000 - before) // 1000)


step, before = 'start', 0
if STATE in os.listdir():
    with open(STATE) as file:
        step, before = json.load(file)

if step == 'start':
    report('begin', version=os.uname().release, mhz=machine.freq() // 1000000)
    for part in (pwm, code_speed, analog, i2c, pulls):
        part()
    leave('deepsleep')
    machine.deepsleep(2000)
if step == 'deepsleep':
    back(step, before)
    leave('lightsleep_reset')
    start = time.ticks_us()
    machine.lightsleep(500)
    report('lightsleep', ms=time.ticks_diff(time.ticks_us(), start) // 1000)
    leave('wdt')
if step == 'lightsleep_reset':
    back(step, before)  # 깨어나지 못하고 다시 켜졌다
    leave('wdt')
if step in ('deepsleep', 'lightsleep_reset'):
    machine.WDT(timeout=2000)
    while True:
        pass
if step == 'wdt':
    back(step, before)
    os.remove(STATE)
    print('CHECK end')
