// CO5300 AMOLED display driver.
// Translated from Arduino_CO5300.h/.cpp.
// Resolution: 410x502, col_offset=22, RGB565.

use esp_hal::delay::Delay;
use esp_hal::gpio::Output;

use crate::board;
use crate::drivers::qspi_bus::QspiBus;

const CMD_SWRESET: u8 = 0x01;
const CMD_SLPOUT: u8 = 0x11;
const CMD_INVOFF: u8 = 0x20;
const CMD_DISPOFF: u8 = 0x28;
const CMD_DISPON: u8 = 0x29;
const CMD_CASET: u8 = 0x2A;
const CMD_PASET: u8 = 0x2B;
const CMD_RAMWR: u8 = 0x2C;
const CMD_MADCTL: u8 = 0x36;
const CMD_PIXFMT: u8 = 0x3A;
const CMD_SPIMODECTL: u8 = 0xC4;
const CMD_WCTRLD1: u8 = 0x53;
const CMD_BRIGHTNESS: u8 = 0x51;
const CMD_BRIGHTNESS_HBM: u8 = 0x63;
const CMD_WCE: u8 = 0x58;

const MADCTL_RGB: u8 = 0x00;

const RST_DELAY_MS: u32 = 200;
const SLPOUT_DELAY_MS: u32 = 120;
const SLPIN_DELAY_MS: u32 = 120;

pub struct Co5300Display<'d> {
    bus: QspiBus<'d>,
    reset: Output<'d>,
    delay: Delay,
    width: u16,
    height: u16,
    col_offset: u16,
    row_offset: u16,
}

impl<'d> Co5300Display<'d> {
    pub fn new(bus: QspiBus<'d>, reset: Output<'d>) -> Self {
        Self {
            bus,
            reset,
            delay: Delay::new(),
            width: board::LCD_WIDTH,
            height: board::LCD_HEIGHT,
            col_offset: board::LCD_COL_OFFSET,
            row_offset: board::LCD_ROW_OFFSET,
        }
    }

    pub fn init(&mut self) {
        self.reset.set_high();
        self.delay.delay_millis(10);
        self.reset.set_low();
        self.delay.delay_millis(RST_DELAY_MS);
        self.reset.set_high();
        self.delay.delay_millis(RST_DELAY_MS);

        self.bus.write_command(CMD_SLPOUT);
        self.delay.delay_millis(SLPOUT_DELAY_MS);

        self.bus.write_c8d8(0xFE, 0x00);
        self.bus.write_c8d8(CMD_SPIMODECTL, 0x80);
        self.bus.write_c8d8(CMD_PIXFMT, 0x55);
        self.bus.write_c8d8(CMD_WCTRLD1, 0x20);
        self.bus.write_c8d8(CMD_BRIGHTNESS_HBM, 0xFF);
        self.bus.write_command(CMD_DISPON);
        self.bus.write_c8d8(CMD_BRIGHTNESS, 0xD0);
        self.bus.write_c8d8(CMD_WCE, 0x00);
        self.bus.write_c8d8(CMD_MADCTL, MADCTL_RGB);

        self.delay.delay_millis(10);
        self.bus.write_command(CMD_INVOFF);
    }

    pub fn set_addr_window(&mut self, x: u16, y: u16, w: u16, h: u16) {
        let x_start = x + self.col_offset;
        let x_end = x_start + w - 1;
        let y_start = y + self.row_offset;
        let y_end = y_start + h - 1;

        self.bus.write_c8d16d16(CMD_CASET, x_start, x_end);
        self.bus.write_c8d16d16(CMD_PASET, y_start, y_end);
        self.bus.write_command(CMD_RAMWR);
    }

    pub fn bus_mut(&mut self) -> &mut QspiBus<'d> {
        &mut self.bus
    }

    pub fn set_brightness(&mut self, brightness: u8) {
        self.bus.write_c8d8(CMD_BRIGHTNESS, brightness);
    }

    pub fn display_on(&mut self) {
        self.bus.write_command(CMD_SLPOUT);
        self.delay.delay_millis(SLPOUT_DELAY_MS);
        self.bus.write_command(CMD_DISPON);
        self.delay.delay_millis(20);
    }

    pub fn display_off(&mut self) {
        self.bus.write_command(CMD_DISPOFF);
        self.delay.delay_millis(20);
        self.bus.write_command(0x10);
        self.delay.delay_millis(SLPIN_DELAY_MS);
    }
}
