// ES8311 audio codec for speaker output, 16 kHz 16-bit I2S.
// Register sequence mirrors the Waveshare C driver es8311_init().

use embedded_hal::i2c::I2c;

const ES8311_ADDR: u8 = 0x18;

// Output volume as a raw register value. The datasheet encodes volume as
// (percent * 256 / 100) - 1, so 70% = 178 = 0xB2; 0xB0 is about 69%.
const DEFAULT_VOLUME: u8 = 0xB0;

pub struct Es8311<I> {
    i2c: I,
}

impl<I: I2c> Es8311<I> {
    pub fn new(i2c: I) -> Self {
        Self { i2c }
    }

    fn write_reg(&mut self, reg: u8, val: u8) -> Result<(), I::Error> {
        self.i2c.write(ES8311_ADDR, &[reg, val])
    }

    fn read_reg(&mut self, reg: u8) -> Result<u8, I::Error> {
        let mut buf = [0u8];
        self.i2c.write_read(ES8311_ADDR, &[reg], &mut buf)?;
        Ok(buf[0])
    }

    /// Initialize the ES8311 for 16 kHz 16-bit I2S playback.
    /// MCLK = 16000 * 256 = 4,096,000 Hz, coefficients from the datasheet table.
    pub fn init(&mut self) -> Result<(), I::Error> {
        // Reset sequence: write 0x1F, then 0x00, then the 0x80 power-on command.
        self.write_reg(0x00, 0x1F)?;
        self.write_reg(0x00, 0x00)?;
        self.write_reg(0x00, 0x80)?;

        // Enable all clocks, MCLK from pin.
        self.write_reg(0x01, 0x3F)?;

        // Reg 0x02: pre_div = 1, pre_multi = 0 (1x) for MCLK = 4.096 MHz.
        let reg02 = self.read_reg(0x02).unwrap_or(0) & 0x07;
        self.write_reg(0x02, reg02)?;

        // Reg 0x03: fs_mode = 0, adc_osr = 0x10.
        self.write_reg(0x03, 0x10)?;

        // Reg 0x04: dac_osr = 0x10.
        self.write_reg(0x04, 0x10)?;

        // Reg 0x05: adc_div = 1, dac_div = 1.
        self.write_reg(0x05, 0x00)?;

        // Reg 0x06: BCLK divider = 4.
        let mut reg06 = self.read_reg(0x06).unwrap_or(0) & 0xE0;
        reg06 |= 4 - 1;
        self.write_reg(0x06, reg06)?;

        // Reg 0x07/0x08: LRCK high = 0, low = 0xFF.
        self.write_reg(0x07, 0x00)?;
        self.write_reg(0x08, 0xFF)?;

        // Serial data port: 16-bit I2S for both DAC and ADC.
        self.write_reg(0x09, 0x0C)?;
        self.write_reg(0x0A, 0x0C)?;

        // Power up analog blocks.
        self.write_reg(0x0D, 0x01)?;
        self.write_reg(0x0E, 0x02)?;
        self.write_reg(0x12, 0x00)?;
        self.write_reg(0x13, 0x10)?;
        self.write_reg(0x1C, 0x6A)?;
        self.write_reg(0x37, 0x08)?;

        self.write_reg(0x32, DEFAULT_VOLUME)?;
        Ok(())
    }

    pub fn set_volume(&mut self, vol: u8) -> Result<(), I::Error> {
        self.write_reg(0x32, vol)
    }

    /// Power down the DAC path without muting the digital stream.
    pub fn mute(&mut self) -> Result<(), I::Error> {
        self.write_reg(0x12, 0x00)?;
        self.write_reg(0x13, 0x00)?;
        self.write_reg(0x32, 0x00)
    }

    /// Re-enable the analog output path after mute() or shutdown().
    pub fn unmute(&mut self) -> Result<(), I::Error> {
        self.write_reg(0x0D, 0x01)?;
        self.write_reg(0x0E, 0x02)?;
        self.write_reg(0x12, 0x00)?;
        self.write_reg(0x13, 0x10)?;
        self.write_reg(0x32, DEFAULT_VOLUME)
    }

    /// Cut every analog block. Use between playback events to save current.
    pub fn shutdown(&mut self) -> Result<(), I::Error> {
        self.write_reg(0x32, 0x00)?;
        self.write_reg(0x13, 0x00)?;
        self.write_reg(0x12, 0x20)?;
        self.write_reg(0x0E, 0xFF)?;
        self.write_reg(0x0D, 0xFC)
    }
}
