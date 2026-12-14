// ES7210 4-channel ADC codec for microphone capture, 16 kHz 16-bit I2S.
// Sequence mirrors esp-bsp es7210_config_codec(), in slave mode with the
// coefficient table entry for 16 kHz at a 4.096 MHz MCLK.

use embedded_hal::i2c::I2c;

const ES7210_ADDR: u8 = 0x40;

// 30 dB microphone gain, encoded as the low nibble (30 / 3 = 10 = 0x0A)
// with bit 4 set to select the analog gain path.
const MIC_GAIN: u8 = 0x0A | 0x10;

pub struct Es7210<I> {
    i2c: I,
}

impl<I: I2c> Es7210<I> {
    pub fn new(i2c: I) -> Self {
        Self { i2c }
    }

    fn write_reg(&mut self, reg: u8, val: u8) -> Result<(), I::Error> {
        self.i2c.write(ES7210_ADDR, &[reg, val])
    }

    /// Full init for dual-mic I2S capture. Two channels arrive on the
    /// shared I2S bus: left = MIC1, right = MIC2.
    pub fn init(&mut self) -> Result<(), I::Error> {
        // Software reset, then bring the device out of reset.
        self.write_reg(0x00, 0xFF)?;
        self.write_reg(0x00, 0x32)?;

        // Power-up initialization timing.
        self.write_reg(0x09, 0x30)?;
        self.write_reg(0x0A, 0x30)?;

        // High-pass filters for ADC1-4.
        self.write_reg(0x23, 0x2A)?;
        self.write_reg(0x22, 0x0A)?;
        self.write_reg(0x21, 0x2A)?;
        self.write_reg(0x20, 0x0A)?;

        // I2S interface: 16-bit samples, standard I2S, no TDM.
        self.write_reg(0x11, 0x60)?;
        self.write_reg(0x12, 0x00)?;

        // Analog power and VMID voltage.
        self.write_reg(0x40, 0xC3)?;

        // Mic bias at 2.87 V.
        self.write_reg(0x41, 0x70)?;
        self.write_reg(0x42, 0x70)?;

        // Mic gain for all four channels.
        self.write_reg(0x43, MIC_GAIN)?;
        self.write_reg(0x44, MIC_GAIN)?;
        self.write_reg(0x45, MIC_GAIN)?;
        self.write_reg(0x46, MIC_GAIN)?;

        // Power on the ADC channels.
        self.write_reg(0x47, 0x08)?;
        self.write_reg(0x48, 0x08)?;
        self.write_reg(0x49, 0x08)?;
        self.write_reg(0x4A, 0x08)?;

        // Sample rate 16 kHz at 4.096 MHz MCLK:
        // osr = 0x20, mainclk = adc_div(1) | doubler(1<<6) | dll(1<<7) = 0xC1,
        // lrck divider high = 0x01, low = 0x00.
        self.write_reg(0x07, 0x20)?;
        self.write_reg(0x02, 0xC1)?;
        self.write_reg(0x04, 0x01)?;
        self.write_reg(0x05, 0x00)?;

        // Power down the DLL.
        self.write_reg(0x06, 0x04)?;

        // Power on mic bias, ADCs and PGAs.
        self.write_reg(0x4B, 0x0F)?;
        self.write_reg(0x4C, 0x0F)?;

        // Enable the device.
        self.write_reg(0x00, 0x71)?;
        self.write_reg(0x00, 0x41)?;

        Ok(())
    }
}
