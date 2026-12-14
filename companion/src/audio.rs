// Audio pipeline: full-duplex I2S at 16 kHz stereo 16-bit, plus the
// 24 kHz -> 16 kHz resampler for server audio and the stereo/mono
// conversions on each side.

use esp_hal::dma::{DmaTransferRxCircular, DmaTransferTxCircular};
use esp_hal::i2s::master::{I2sRx, I2sTx};
use esp_hal::Blocking;

// Hardware runs full-duplex at 16 kHz because the ES7210 (mic) and the
// ES8311 (speaker) share one BCLK/WS pair. The server streams 24 kHz mono.
pub const SAMPLE_RATE: u32 = 16_000;
pub const SERVER_RATE: u32 = 24_000;

// One 20 ms mono frame at 16 kHz, matching the Orbis protocol.
pub const FRAME_BYTES: usize = 640;
pub const FRAME_SAMPLES: usize = FRAME_BYTES / 2;

// Circular DMA buffers hold 64 ms of stereo audio each.
const DMA_BUF_BYTES: usize = 4096;

pub struct Audio<'a> {
    rx: DmaTransferRxCircular<'a, I2sRx<'a, Blocking>>,
    tx: DmaTransferTxCircular<'a, I2sTx<'a, Blocking>>,
    rx_scratch: [u8; DMA_BUF_BYTES],
    tx_scratch: [u8; DMA_BUF_BYTES],
}

impl<'a> Audio<'a> {
    pub fn new(
        rx: DmaTransferRxCircular<'a, I2sRx<'a, Blocking>>,
        tx: DmaTransferTxCircular<'a, I2sTx<'a, Blocking>>,
    ) -> Self {
        Self {
            rx,
            tx,
            rx_scratch: [0u8; DMA_BUF_BYTES],
            tx_scratch: [0u8; DMA_BUF_BYTES],
        }
    }

    /// Drain the RX DMA and convert stereo 16-bit to mono 16-bit (left
    /// channel). Returns the number of mono samples written to `out`.
    pub fn capture_mono(&mut self, out: &mut [i16]) -> usize {
        let avail = match self.rx.available() {
            Ok(n) => n,
            Err(_) => return 0,
        };
        if avail == 0 {
            return 0;
        }
        let want = avail.min(self.rx_scratch.len());
        let got = match self.rx.pop(&mut self.rx_scratch[..want]) {
            Ok(n) => n,
            Err(_) => 0,
        };
        let samples = got / 4;
        let n = out.len().min(samples);
        for i in 0..n {
            let lo = self.rx_scratch[4 * i] as u16;
            let hi = self.rx_scratch[4 * i + 1] as u16;
            out[i] = (lo | (hi << 8)) as i16;
        }
        n
    }

    /// Push mono 16-bit samples to the TX DMA as stereo (duplicated to both
    /// channels). Returns the number of samples actually pushed.
    pub fn playback_mono(&mut self, mono: &[i16]) -> usize {
        let free = match self.tx.available() {
            Ok(n) => n,
            Err(_) => return 0,
        };
        let max_samples = free / 4;
        let n = mono.len().min(max_samples);
        if n == 0 {
            return 0;
        }
        for i in 0..n {
            let b = mono[i].to_le_bytes();
            let j = i * 4;
            self.tx_scratch[j] = b[0];
            self.tx_scratch[j + 1] = b[1];
            self.tx_scratch[j + 2] = b[0];
            self.tx_scratch[j + 3] = b[1];
        }
        match self.tx.push(&self.tx_scratch[..n * 4]) {
            Ok(_) => n,
            Err(_) => 0,
        }
    }
}

/// Streaming 24 kHz -> 16 kHz resampler.
///
/// The ratio is exactly 2/3, so every group of 3 input samples yields 2
/// output samples: sample[0] and (sample[1] + sample[2]) / 2. This is an
/// exact linear interpolation with no phase error.
pub struct Resampler {
    buf: [i16; 3],
    len: u8,
}

impl Resampler {
    pub fn new() -> Self {
        Self { buf: [0; 3], len: 0 }
    }

    /// Feed 24 kHz mono samples, writing 16 kHz mono samples to `out`.
    /// Returns (input consumed, output produced).
    pub fn feed(&mut self, input: &[i16], out: &mut [i16]) -> (usize, usize) {
        let mut in_idx = 0usize;
        let mut out_idx = 0usize;

        while self.len < 3 && in_idx < input.len() {
            self.buf[self.len as usize] = input[in_idx];
            self.len += 1;
            in_idx += 1;
        }

        while self.len == 3 && out_idx + 1 < out.len() {
            let s0 = self.buf[0] as i32;
            let s1 = self.buf[1] as i32;
            let s2 = self.buf[2] as i32;
            out[out_idx] = s0 as i16;
            out[out_idx + 1] = ((s1 + s2) >> 1) as i16;
            out_idx += 2;
            self.len = 0;

            while self.len < 3 && in_idx < input.len() {
                self.buf[self.len as usize] = input[in_idx];
                self.len += 1;
                in_idx += 1;
            }
        }

        (in_idx, out_idx)
    }

    pub fn reset(&mut self) {
        self.len = 0;
    }
}
