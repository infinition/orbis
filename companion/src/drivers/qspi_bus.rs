// QSPI bus driver for the CO5300 AMOLED display, DMA based.

use esp_hal::gpio::Output;
use esp_hal::spi::master::{Address, Command, DataMode, SpiDmaBus};
use esp_hal::Blocking;

// Largest single DMA transfer. Must stay within the SpiDmaBus TX buffer.
pub const DMA_CHUNK: usize = 10000;
const RAMWR_CONTINUOUS: u32 = 0x003C00;

pub struct QspiBus<'d> {
    spi: SpiDmaBus<'d, Blocking>,
    cs: Output<'d>,
}

impl<'d> QspiBus<'d> {
    pub fn new(spi: SpiDmaBus<'d, Blocking>, cs: Output<'d>) -> Self {
        Self { spi, cs }
    }

    fn cs_low(&mut self) {
        self.cs.set_low();
    }

    fn cs_high(&mut self) {
        self.cs.set_high();
    }

    pub fn write_command(&mut self, reg: u8) {
        self.cs_low();
        let _ = self.spi.half_duplex_write(
            DataMode::Single,
            Command::_8Bit(0x02, DataMode::Single),
            Address::_24Bit((reg as u32) << 8, DataMode::Single),
            0,
            &[],
        );
        self.cs_high();
    }

    pub fn write_c8d8(&mut self, reg: u8, data: u8) {
        self.cs_low();
        let _ = self.spi.half_duplex_write(
            DataMode::Single,
            Command::_8Bit(0x02, DataMode::Single),
            Address::_24Bit((reg as u32) << 8, DataMode::Single),
            0,
            &[data],
        );
        self.cs_high();
    }

    pub fn write_c8d16d16(&mut self, reg: u8, d1: u16, d2: u16) {
        let data = [(d1 >> 8) as u8, d1 as u8, (d2 >> 8) as u8, d2 as u8];
        self.cs_low();
        let _ = self.spi.half_duplex_write(
            DataMode::Single,
            Command::_8Bit(0x02, DataMode::Single),
            Address::_24Bit((reg as u32) << 8, DataMode::Single),
            0,
            &data,
        );
        self.cs_high();
    }

    /// Start a pixel stream. Pixels must be big-endian RGB565 (high byte
    /// first), which is exactly how the orb band buffer stores them.
    pub fn begin_pixels(&mut self) {
        self.cs_low();
        let _ = self.spi.half_duplex_write(
            DataMode::Quad,
            Command::_8Bit(0x32, DataMode::Single),
            Address::_24Bit(RAMWR_CONTINUOUS, DataMode::Single),
            0,
            &[],
        );
    }

    pub fn end_pixels(&mut self) {
        self.cs_high();
    }

    /// Stream raw pixel bytes in quad mode, split in DMA sized chunks.
    pub fn write_wire_bytes(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        while !rest.is_empty() {
            let n = rest.len().min(DMA_CHUNK);
            let _ = self.spi.half_duplex_write(
                DataMode::Quad,
                Command::None,
                Address::None,
                0,
                &rest[..n],
            );
            rest = &rest[n..];
        }
    }

    /// Stream `bytes` zero bytes in quad mode, used to clear the panel at boot.
    pub fn write_zeros(&mut self, bytes: usize) {
        let zeros = [0u8; 2048];
        let mut left = bytes;
        while left > 0 {
            let n = left.min(zeros.len());
            let _ = self.spi.half_duplex_write(
                DataMode::Quad,
                Command::None,
                Address::None,
                0,
                &zeros[..n],
            );
            left -= n;
        }
    }
}
