#![no_std]
#![no_main]

extern crate alloc;

mod audio;
mod board;
mod codec;
mod drivers;
mod net;
mod orbis;
mod power;
mod touch;
mod ui;

use alloc::vec::Vec;
use core::cell::RefCell;

use embedded_hal_bus::i2c::RefCellDevice;
use esp_alloc as _;
use esp_backtrace as _;
use esp_println::println;

esp_bootloader_esp_idf::esp_app_desc!();

use embassy_executor::Spawner;
use embassy_time::{Duration, Instant, Timer};

use esp_hal::delay::Delay;
use esp_hal::rtc_cntl::{reset_reason, Rtc, RwdtStage};
use esp_hal::dma::{DmaRxBuf, DmaTxBuf};
use esp_hal::dma_buffers;
use esp_hal::gpio::{Input, InputConfig, Level, NoPin, Output, OutputConfig, Pull};
use esp_hal::i2c::master::{Config as I2cConfig, I2c};
use esp_hal::i2s::master::{Channels, Config as I2sConfig, DataFormat, I2s};
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::spi::Mode as SpiMode;
use esp_hal::time::Rate;
use esp_hal::timer::timg::TimerGroup;
use esp_radio::wifi::PowerSaveMode;
use static_cell::StaticCell;

use crate::audio::{Audio, Resampler, FRAME_BYTES, FRAME_SAMPLES};
use crate::codec::es7210::Es7210;
use crate::codec::es8311::Es8311;
use crate::drivers::co5300::Co5300Display;
use crate::drivers::qspi_bus::QspiBus;
use crate::net::ws::{Frame, WsClient};
use crate::orbis::Session;
use crate::power::Axp2101Power;
use crate::touch::{Ft3168Touch, SwipeDirection};
use crate::ui::chrome::{self, BottomInfo, HeaderInfo, ServerStatus, WifiStatus};
use crate::ui::orb::{OrbReaction, OrbRender, OrbState};

use embassy_net::tcp::TcpSocket;
use embassy_net::{Config as NetConfig, StackResources};

// Audio tick period: 20 ms, 320 mono samples at 16 kHz.
const TICK_MS: u64 = 20;
const TICK_SAMPLES: usize = 320;
// Time given to the ES8311 and the speaker amp to power up before the first
// sample of a reply is released, so the first word is not clipped.
const PA_WARMUP_MS: u64 = 120;

// UI timings.
const SLEEP_AFTER_MS: u64 = 30_000;
const SLEEP_DIM_MS: u64 = 60_000;
const FOLLOWUP_MS: u64 = 8_000;
const WAKE_CUE_MS: u64 = 2_500;
const MAX_TEXT_BYTES: usize = 1536;
const LISTEN_WINDOW_MS: u64 = 8_000;

// Panel brightness: CO5300 command 0x51 level, dimmed while sleeping then
// the panel is put to sleep entirely after SLEEP_DIM_MS.
const BRIGHTNESS_ACTIVE: u8 = 0xD0;
const BRIGHTNESS_SLEEP: u8 = 0x40;

/// On-screen feedback state that is not part of the network session.
struct UiState {
    silent: bool,
    sleeping: bool,
    last_activity: Instant,
    reaction: OrbReaction,
    reaction_start: Instant,
    wake_cue_until: Option<Instant>,
    followup_until: Option<Instant>,
    listen_until: Option<Instant>,
    text: Vec<u8>,
    text_turn: u32,
    text_rev: u32,
    user_text: Vec<u8>,
    user_turn: u32,
    user_rev: u32,
    /// Spoken audio accounting for the current reply, in 24 kHz source
    /// samples, used to reveal the reply text word by word while it plays.
    speech_total: u64,
    speech_played: u64,
    speech_done: bool,
    speech_scored: bool,
    speech_wps: f32,
    reveal_words: usize,
    reveal_len: usize,
    gaze_x: f32,
    gaze_y: f32,
    gaze_tx: f32,
    gaze_ty: f32,
    last_touch: Option<Instant>,
}

impl UiState {
    fn new() -> Self {
        UiState {
            silent: false,
            sleeping: false,
            last_activity: Instant::now(),
            reaction: OrbReaction::None,
            reaction_start: Instant::now(),
            wake_cue_until: None,
            followup_until: None,
            listen_until: None,
            text: Vec::with_capacity(MAX_TEXT_BYTES),
            text_turn: u32::MAX,
            text_rev: 0,
            user_text: Vec::with_capacity(MAX_TEXT_BYTES),
            user_turn: u32::MAX,
            user_rev: 0,
            speech_total: 0,
            speech_played: 0,
            speech_done: false,
            speech_scored: false,
            speech_wps: 2.6,
            reveal_words: 0,
            reveal_len: 0,
            gaze_x: 0.0,
            gaze_y: 0.0,
            gaze_tx: 0.0,
            gaze_ty: 0.0,
            last_touch: None,
        }
    }

    fn note_activity(&mut self, now: Instant) {
        self.sleeping = false;
        self.last_activity = now;
    }

    fn react(&mut self, r: OrbReaction, now: Instant) {
        if r == OrbReaction::None {
            return;
        }
        self.reaction = r;
        self.reaction_start = now;
        self.sleeping = false;
        self.last_activity = now;
    }

    fn reaction_ms(&self, now: Instant) -> u32 {
        (now - self.reaction_start).as_millis().min(u32::MAX as u64) as u32
    }

    fn expire(&mut self, now: Instant) {
        if self.reaction != OrbReaction::None {
            let dur = reaction_duration(self.reaction);
            if (now - self.reaction_start).as_millis() as u64 >= dur {
                self.reaction = OrbReaction::None;
            }
        }
        if let Some(until) = self.wake_cue_until {
            if now >= until {
                self.wake_cue_until = None;
            }
        }
        if let Some(until) = self.followup_until {
            if now >= until {
                self.followup_until = None;
            }
        }
        if let Some(until) = self.listen_until {
            if now >= until {
                self.listen_until = None;
            }
        }
    }

    fn open_listen_window(&mut self, now: Instant, ms: u64) {
        self.listen_until = Some(now + Duration::from_millis(ms));
    }

    fn active_listen(&self, now: Instant, state: OrbState) -> bool {
        state == OrbState::Listening
            && self
                .listen_until
                .map_or(false, |until| now < until)
    }

    fn reset_speech(&mut self) {
        self.speech_total = 0;
        self.speech_played = 0;
        self.speech_done = false;
        self.speech_scored = false;
        self.reveal_words = 0;
        self.reveal_len = 0;
    }

    /// Stop pacing the current reply and show it in full from now on.
    fn abandon_speech(&mut self) {
        self.reset_speech();
        self.speech_done = true;
    }

    fn append_text(&mut self, turn: u32, bytes: &[u8]) {
        if self.text_turn != turn {
            self.text_turn = turn;
            self.text.clear();
            self.reset_speech();
        }
        push_text_tail(&mut self.text, bytes);
        self.text_rev = self.text_rev.wrapping_add(1);
    }

    fn set_text(&mut self, turn: u32, bytes: &[u8]) {
        if self.text_turn != turn {
            self.reset_speech();
        }
        self.text_turn = turn;
        self.text.clear();
        push_text_tail(&mut self.text, bytes);
        self.text_rev = self.text_rev.wrapping_add(1);
    }

    fn visible_text(&self) -> &[u8] {
        let end = self.reveal_len.min(self.text.len());
        &self.text[..end]
    }

    /// Advance the word-by-word reveal from real playback progress.
    fn update_reveal(&mut self, state: OrbState) {
        let len = self.text.len();
        if len == 0 {
            if self.reveal_len != 0 {
                self.reveal_len = 0;
                self.text_rev = self.text_rev.wrapping_add(1);
            }
            return;
        }
        let text = core::str::from_utf8(&self.text).unwrap_or("");
        let words = word_count(text);
        let complete = self.silent
            || if self.speech_total == 0 {
                self.speech_done || !matches!(state, OrbState::Thinking | OrbState::Speaking)
            } else {
                self.speech_done && self.speech_played >= self.speech_total
            };
        if complete {
            if self.speech_total > 0
                && self.speech_done
                && !self.speech_scored
                && self.speech_played >= self.speech_total
                && words > 0
            {
                self.speech_scored = true;
                let seconds = self.speech_total as f32 / 24000.0;
                let rate = words as f32 / seconds.max(0.1);
                if (1.0..=6.0).contains(&rate) {
                    self.speech_wps = self.speech_wps * 0.6 + rate * 0.4;
                }
            }
            self.reveal_words = words;
            self.set_reveal_len(len);
            return;
        }
        if self.speech_total == 0 || self.speech_played == 0 || words == 0 {
            self.set_reveal_len(0);
            return;
        }
        let denom = if self.speech_done {
            self.speech_total as f32
        } else {
            let estimated = words as f32 * 24000.0 / self.speech_wps;
            (self.speech_total as f32).max(estimated)
        };
        let frac = (self.speech_played as f32 / denom.max(1.0)).clamp(0.0, 1.0);
        let target = (libm::ceilf(words as f32 * frac) as usize).clamp(1, words);
        if target > self.reveal_words {
            self.reveal_words = target;
        } else if self.reveal_words > words {
            self.reveal_words = words;
        }
        let end = prefix_end(text, self.reveal_words);
        self.set_reveal_len(end);
    }

    fn set_reveal_len(&mut self, len: usize) {
        if len != self.reveal_len {
            self.reveal_len = len;
            self.text_rev = self.text_rev.wrapping_add(1);
        }
    }

    fn set_user_text(&mut self, turn: u32, bytes: &[u8]) {
        if self.user_turn != turn {
            self.user_turn = turn;
            self.user_text.clear();
        }
        self.user_text.clear();
        push_text_tail(&mut self.user_text, bytes);
        self.user_rev = self.user_rev.wrapping_add(1);
    }

    fn begin_turn(&mut self, turn: u32) {
        self.user_turn = turn;
        self.user_text.clear();
        self.user_rev = self.user_rev.wrapping_add(1);
        self.text_turn = turn;
        self.text.clear();
        self.text_rev = self.text_rev.wrapping_add(1);
        self.reset_speech();
    }

    fn reset_transcript(&mut self) {
        self.user_turn = u32::MAX;
        self.user_text.clear();
        self.user_rev = self.user_rev.wrapping_add(1);
        self.text_turn = u32::MAX;
        self.text.clear();
        self.text_rev = self.text_rev.wrapping_add(1);
        self.reset_speech();
    }

    fn followup_ms(&self, now: Instant) -> u32 {
        match self.followup_until {
            Some(until) if now < until => (until - now).as_millis() as u32,
            _ => 0,
        }
    }
}

fn reaction_duration(r: OrbReaction) -> u64 {
    match r {
        OrbReaction::None => 0,
        OrbReaction::Surprised => 900,
        OrbReaction::Happy => 1100,
        OrbReaction::Love => 1300,
    }
}

fn push_text_tail(buf: &mut Vec<u8>, add: &[u8]) {
    buf.extend_from_slice(add);
    if buf.len() > MAX_TEXT_BYTES {
        let mut start = buf.len() - MAX_TEXT_BYTES;
        while start < buf.len() && (buf[start] & 0xC0) == 0x80 {
            start += 1;
        }
        buf.drain(..start);
    }
}

fn word_count(s: &str) -> usize {
    let mut count = 0usize;
    let mut in_word = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            in_word = false;
        } else if !in_word {
            in_word = true;
            count += 1;
        }
    }
    count
}

/// Byte offset just past the end of the `words` first whitespace-separated
/// words, always landing on a UTF-8 boundary.
fn prefix_end(s: &str, words: usize) -> usize {
    if words == 0 {
        return 0;
    }
    let mut count = 0usize;
    let mut in_word = false;
    for (i, ch) in s.char_indices() {
        if ch.is_whitespace() {
            if in_word {
                count += 1;
                if count >= words {
                    return i;
                }
                in_word = false;
            }
        } else {
            in_word = true;
        }
    }
    s.len()
}

/// Apply a server state message to the session and visual state.
fn handle_text(
    t: &str,
    state: &mut OrbState,
    session: &mut Session,
    pending_followup: &mut bool,
    ui_fx: &mut UiState,
    now: Instant,
) {
    match orbis::json_str(t, "type") {
        Some("state") => {
            let s = orbis::json_str(t, "state").unwrap_or("idle");
            let next = orbis::state_from_server(s, true);
            if *state == OrbState::Speaking
                && (next == OrbState::Listening || next == OrbState::Idle)
            {
                ui_fx.react(OrbReaction::Happy, now);
            }
            *state = next;
            if next != OrbState::Listening {
                ui_fx.followup_until = None;
                ui_fx.listen_until = None;
            }
            if next != OrbState::Idle && next != OrbState::Connecting {
                ui_fx.sleeping = false;
                ui_fx.last_activity = now;
            }
        }
        Some("wake") => {
            if let Some(id) = orbis::json_u32(t, "turn_id") {
                session.turn_id = id;
                ui_fx.begin_turn(id);
            }
            ui_fx.react(OrbReaction::Surprised, now);
            ui_fx.wake_cue_until = Some(now + Duration::from_millis(WAKE_CUE_MS));
            ui_fx.followup_until = None;
            ui_fx.open_listen_window(now, LISTEN_WINDOW_MS);
        }
        Some("partial") => {
            let turn = orbis::json_u32(t, "turn_id").unwrap_or(session.turn_id);
            if let Some(bytes) = orbis::json_text(t, "text") {
                if !bytes.is_empty() {
                    ui_fx.open_listen_window(now, LISTEN_WINDOW_MS);
                }
                ui_fx.set_user_text(turn, &bytes);
            }
        }
        Some("final") => {
            let turn = orbis::json_u32(t, "turn_id").unwrap_or(session.turn_id);
            session.turn_id = turn;
            if let Some(bytes) = orbis::json_text(t, "text") {
                if !bytes.is_empty() {
                    ui_fx.open_listen_window(now, 1_500);
                }
                ui_fx.set_user_text(turn, &bytes);
            }
        }
        Some("assistant_delta") => {
            let turn = orbis::json_u32(t, "turn_id").unwrap_or(session.turn_id);
            if let Some(bytes) = orbis::json_text(t, "text") {
                ui_fx.append_text(turn, &bytes);
            }
        }
        Some("assistant_done") => {
            session.turn_id = orbis::json_u32(t, "turn_id").unwrap_or(0);
            session.followup = orbis::json_bool(t, "followup").unwrap_or(false);
            *pending_followup = session.followup;
            ui_fx.speech_done = true;
            if let Some(bytes) = orbis::json_text(t, "text") {
                ui_fx.set_text(session.turn_id, &bytes);
            }
        }
        Some("audio_end") => {
            ui_fx.speech_done = true;
        }
        _ => {}
    }
}

/// Action triggered by a tap: interrupt while speaking or listening, otherwise
/// ensure the microphone is active, and in wake mode open a command window
/// right away without requiring the wake word.
fn tap_command(state: OrbState, ui_state: OrbState, session: &mut Session) -> Option<&'static str> {
    if ui_state == OrbState::Speaking
        || ui_state == OrbState::Listening
        || state == OrbState::Thinking
        || session.wake_mode
    {
        session.mic_active = true;
        Some("{\"type\":\"interrupt\",\"listen\":true}")
    } else if session.mic_active {
        session.mic_active = false;
        Some("{\"type\":\"stop\"}")
    } else {
        session.mic_active = true;
        Some("{\"type\":\"start\"}")
    }
}

/// Keep the orb in the speaking look while audio is still being played,
/// even after the server has already moved back to listening.
fn display_state(state: OrbState, playing: bool) -> OrbState {
    if playing && state != OrbState::Thinking {
        OrbState::Speaking
    } else {
        state
    }
}

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    esp_alloc::heap_allocator!(size: 150 * 1024);

    let peripherals = esp_hal::init(
        esp_hal::Config::default().with_cpu_clock(esp_hal::clock::CpuClock::_240MHz),
    );

    println!(
        "[BOOT] reset={:?}",
        reset_reason(esp_hal::system::Cpu::ProCpu)
    );
    let mut rtc = Rtc::new(peripherals.LPWR);

    esp_alloc::psram_allocator!(peripherals.PSRAM, esp_hal::psram);

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    let delay = Delay::new();

    // === I2C bus (shared by PMIC, touch, both codecs) ===
    let i2c = I2c::new(
        peripherals.I2C0,
        I2cConfig::default().with_frequency(Rate::from_khz(400)),
    )
    .expect("I2C failed")
    .with_sda(peripherals.GPIO15)
    .with_scl(peripherals.GPIO14);
    let i2c_ref = RefCell::new(i2c);

    // === Power ===
    let mut power = Axp2101Power::new(RefCellDevice::new(&i2c_ref));
    let _ = power.init();

    // === Display (80 MHz QSPI DMA) ===
    let spi_config = SpiConfig::default()
        .with_frequency(Rate::from_mhz(80))
        .with_mode(SpiMode::_0);
    let (rx_buf, rx_desc, tx_buf, tx_desc) = dma_buffers!(10000);
    let dma_rx = DmaRxBuf::new(rx_desc, rx_buf).unwrap();
    let dma_tx = DmaTxBuf::new(tx_desc, tx_buf).unwrap();
    let spi = Spi::new(peripherals.SPI2, spi_config)
        .expect("SPI failed")
        .with_sck(peripherals.GPIO11)
        .with_sio0(peripherals.GPIO4)
        .with_sio1(peripherals.GPIO5)
        .with_sio2(peripherals.GPIO6)
        .with_sio3(peripherals.GPIO7)
        .with_dma(peripherals.DMA_CH0)
        .with_buffers(dma_rx, dma_tx);
    let cs = Output::new(peripherals.GPIO12, Level::High, OutputConfig::default());
    let reset = Output::new(peripherals.GPIO8, Level::High, OutputConfig::default());
    let mut display = Co5300Display::new(QspiBus::new(spi, cs), reset);
    display.init();

    display.set_addr_window(0, 0, board::LCD_WIDTH, board::LCD_HEIGHT);
    display.bus_mut().begin_pixels();
    display
        .bus_mut()
        .write_zeros(board::LCD_WIDTH as usize * board::LCD_HEIGHT as usize * 2);
    display.bus_mut().end_pixels();

    // === Touch ===
    let mut touch_rst = Output::new(peripherals.GPIO9, Level::High, OutputConfig::default());
    let _touch_int = Input::new(peripherals.GPIO38, InputConfig::default().with_pull(Pull::Up));
    touch_rst.set_low();
    delay.delay_millis(10);
    touch_rst.set_high();
    delay.delay_millis(50);
    let mut touch = Ft3168Touch::new(RefCellDevice::new(&i2c_ref));
    let _ = touch.init();
    delay.delay_millis(20);

    // === WiFi + network stack ===
    static RADIO: StaticCell<esp_radio::Controller<'static>> = StaticCell::new();
    let radio_controller: &'static esp_radio::Controller<'static> =
        RADIO.init(esp_radio::init().expect("esp-radio init failed"));

    let wifi_config =
        esp_radio::wifi::Config::default().with_power_save_mode(PowerSaveMode::None);
    let (mut wifi_controller, wifi_interfaces) =
        esp_radio::wifi::new(radio_controller, peripherals.WIFI, wifi_config)
            .expect("WiFi init failed");

    let net_config = NetConfig::dhcpv4(Default::default());
    static RESOURCES: StaticCell<StackResources<3>> = StaticCell::new();
    let resources = RESOURCES.init(StackResources::new());
    let (stack, runner) = embassy_net::new(wifi_interfaces.sta, net_config, resources, 12345u64);
    _spawner.spawn(net::wifi::net_task(runner)).ok();

    let mut wifi_ready = false;
    if net::wifi::has_credentials() {
        match wifi_controller.set_config(&net::wifi::mode_config()) {
            Ok(()) => match wifi_controller.start() {
                Ok(()) => wifi_ready = true,
                Err(e) => println!("[WIFI] start failed: {:?}", e),
            },
            Err(e) => println!("[WIFI] set_config failed: {:?}", e),
        }
    }
    let mut wifi_up = false;

    // === Audio: I2S full-duplex, ES8311 speaker + ES7210 microphones ===
    //
    // The ES8311 and ES7210 share MCLK, BCLK and WS. esp-hal configures TX and
    // RX independently and never enables the internal BCK/WS loopback that
    // ESP-IDF turns on for full-duplex on the ESP32-S3 (i2s_ll_share_bck_ws
    // sets tx_conf.sig_loopback). Without it the RX module gets no clock and
    // captures nothing. tx_stop_en is also cleared so the master keeps
    // generating the clock when the TX FIFO momentarily drains.
    let i2s = I2s::new(
        peripherals.I2S0,
        peripherals.DMA_CH1,
        I2sConfig::new_tdm_philips()
            .with_sample_rate(Rate::from_hz(16000))
            .with_data_format(DataFormat::Data16Channel16)
            .with_channels(Channels::STEREO),
    )
    .expect("I2S failed")
    .with_mclk(peripherals.GPIO16);

    let (rx_buf, rx_desc, tx_buf, tx_desc) = esp_hal::dma_circular_buffers_chunk_size!(
        audio::RING_BYTES,
        audio::RING_BYTES,
        audio::CHUNK_BYTES
    );
    let tx_geom = audio::prepare_ring(&mut tx_desc[..], &mut tx_buf[..]);
    let rx_geom = audio::prepare_ring(&mut rx_desc[..], &mut rx_buf[..]);

    let i2s_tx = i2s
        .i2s_tx
        .with_bclk(peripherals.GPIO41)
        .with_ws(peripherals.GPIO45)
        .with_dout(peripherals.GPIO40)
        .build(tx_desc);

    let i2s_rx = i2s
        .i2s_rx
        .with_bclk(NoPin)
        .with_ws(NoPin)
        .with_din(peripherals.GPIO42)
        .build(rx_desc);

    let mut audio = Audio::new(i2s_tx, i2s_rx, tx_geom, rx_geom);

    // Feed silence from the first millisecond so the TX ring stays primed.
    let silence = [0i16; TICK_SAMPLES];
    let mut scratch = [0i16; 1024];
    for _ in 0..8 {
        let _ = audio.capture_mono(&mut scratch);
        let _ = audio.playback_mono(&silence);
        Timer::after(Duration::from_millis(TICK_MS)).await;
    }

    let mut audio_codec = Es8311::new(RefCellDevice::new(&i2c_ref));
    let mut pa_en = Output::new(peripherals.GPIO46, Level::Low, OutputConfig::default());
    if let Err(e) = audio_codec.init() {
        println!("[CODEC] ES8311 init failed: {:?}", e);
    }
    let _ = audio_codec.shutdown();

    let mut mic_codec = Es7210::new(RefCellDevice::new(&i2c_ref));
    if let Err(e) = mic_codec.init() {
        println!("[CODEC] ES7210 init failed: {:?}", e);
    }

    // === Session state ===
    let config_msg = alloc::format!(
        "{{\"type\":\"config\",\"language\":\"{}\"}}",
        net::wifi::orbis_lang()
    );
    let host = net::wifi::orbis_host();
    let port = net::wifi::orbis_port();

    let mut session = Session::new(net::wifi::wake_mode());
    let mut state = OrbState::Offline;
    let mut ui_fx = UiState::new();

    // Socket buffers live for the whole program; one socket is held at a time.
    static mut WS_RX: [u8; 8192] = [0u8; 8192];
    static mut WS_TX: [u8; 8192] = [0u8; 8192];

    let mut ws: Option<WsClient<'static>> = None;
    let mut ws_connected = false;
    let mut pending_wake_tap = false;
    let mut server_ready = false;
    let mut next_reconnect = Instant::now();
    let mut next_wifi_check = Instant::now();
    let mut next_wifi_try = Instant::now();

    // Audio + animation plumbing.
    let mut playback_in: Vec<i16> = Vec::with_capacity(8192);
    let mut playback_pos: usize = 0;
    let mut tx_fifo: Vec<i16> = Vec::with_capacity(4096);
    let mut mic_pending: Vec<i16> = Vec::with_capacity(4096);
    let mut resampler = Resampler::new();
    let mut mic_scratch = [0i16; 1024];
    let mut pending_followup = false;
    let mut level: u8 = 0;
    let mut mic_level: u8 = 0;
    let mut pa_active = false;
    let mut pa_warmup_until: Option<Instant> = None;
    let mut last_audio_output: Option<Instant> = None;
    // Stream positions used to keep the amp on until the audio queued in
    // tx_fifo and the DMA ring has really been sent to the speaker.
    let mut tx_written_total: u64 = 0;
    let mut audio_last_abs: Option<u64> = None;

    let mut next_audio = Instant::now();
    let mut next_render = Instant::now();
    let mut next_touch = Instant::now();
    let mut next_battery = Instant::now();
    let mut next_bottom = Instant::now();
    let mut next_reveal = Instant::now();
    let mut force_render = true;
    let mut sleep_since: Option<Instant> = None;
    let mut screen_dim = false;
    let mut screen_off = false;
    let mut bottom_dirty = true;
    let mut battery_pct: Option<u8> = None;
    let mut charging = false;
    let mut battery_logged = false;
    let mut last_header: Option<HeaderInfo> = None;
    let mut last_bottom_state = OrbState::Connecting;
    let mut last_bottom_sleep = false;
    let mut last_bottom_silent = false;
    let mut last_bottom_text_rev = 0u32;
    let mut last_bottom_user_rev = 0u32;
    let mut last_bottom_active = false;
    let mut last_bottom_wake_cue = false;

    let mut band_buf = alloc::vec![0u16; ui::chrome::SCREEN_W * 48];

    // Button + touch.
    let boot_button = Input::new(peripherals.GPIO0, InputConfig::default().with_pull(Pull::Up));
    let mut boot_prev = true;

    rtc.rwdt.enable();
    rtc.rwdt.set_timeout(
        RwdtStage::Stage0,
        esp_hal::time::Duration::from_millis(8000),
    );
    let mut next_heartbeat = Instant::now() + Duration::from_secs(5);

    loop {
        rtc.rwdt.feed();
        let now = Instant::now();

        if now >= next_heartbeat {
            next_heartbeat = now + Duration::from_secs(5);
            let free_int = esp_alloc::HEAP
                .free_caps(esp_alloc::MemoryCapability::Internal.into());
            let free_ext = esp_alloc::HEAP
                .free_caps(esp_alloc::MemoryCapability::External.into());
            println!(
                "[HB] up={} state={:?} srv={} int={} ext={} tx={} pb={}/{} mic={}",
                now.as_millis() / 1000,
                state,
                server_ready,
                free_int,
                free_ext,
                tx_fifo.len(),
                playback_pos,
                playback_in.len(),
                mic_pending.len()
            );
        }

        // Keep WiFi association alive: retry connect when the link drops and
        // enable the network only once DHCP assigned an address.
        if wifi_ready && now >= next_wifi_check {
            next_wifi_check = now + Duration::from_millis(500);
            let link = matches!(wifi_controller.is_connected(), Ok(true));
            if !link && now >= next_wifi_try {
                next_wifi_try = now + Duration::from_secs(5);
                let _ = wifi_controller.connect();
            }
            let up = link && stack.config_v4().is_some();
            if up != wifi_up {
                wifi_up = up;
                if up {
                    println!("[WIFI] connected");
                    next_reconnect = now;
                } else {
                    println!("[WIFI] link lost");
                    ws = None;
                    ws_connected = false;
                    server_ready = false;
                    state = OrbState::Offline;
                    session.mic_active = false;
                    pending_followup = false;
                    playback_in.clear();
                    playback_pos = 0;
                    tx_fifo.clear();
                    tx_written_total = 0;
                    audio_last_abs = None;
                    last_audio_output = None;
                    mic_pending.clear();
                    resampler.reset();
                    ui_fx.reaction = OrbReaction::None;
                    ui_fx.sleeping = false;
                    ui_fx.wake_cue_until = None;
                    ui_fx.followup_until = None;
                    ui_fx.listen_until = None;
                    ui_fx.reset_speech();
                    force_render = true;
                    bottom_dirty = true;
                    next_reconnect = now + Duration::from_secs(1);
                }
            }
        }

        // Reconnect WebSocket when the previous one closed.
        if ws.is_none() && wifi_up && now >= next_reconnect {
            let mut client = WsClient::new(TcpSocket::new(
                stack,
                unsafe { &mut WS_RX },
                unsafe { &mut WS_TX },
            ));
            // connect() can block for seconds (TCP + handshake). Keep the TX
            // DMA fed meanwhile, otherwise the ring drains and the DAC stalls.
            let connect_started = Instant::now();
            let connect_result = {
                let mut connect = core::pin::pin!(client.connect(host, port));
                loop {
                    if Instant::now() - connect_started >= Duration::from_secs(4) {
                        break Err(());
                    }
                    match embassy_futures::select::select(
                        connect.as_mut(),
                        Timer::after(Duration::from_millis(10)),
                    )
                    .await
                    {
                        embassy_futures::select::Either::First(r) => break r,
                        embassy_futures::select::Either::Second(_) => {
                            rtc.rwdt.feed();
                            let _ = audio.capture_mono(&mut mic_scratch);
                            let half = [0i16; TICK_SAMPLES / 2];
                            let _ = audio.playback_mono(&half);
                        }
                    }
                }
            };
            match connect_result {
                Ok(()) => {
                    println!("[WS] connected");
                    ws = Some(client);
                    ws_connected = false;
                    server_ready = false;
                    state = OrbState::Connecting;
                    session.mic_active = false;
                    pending_followup = false;
                    force_render = true;
                    bottom_dirty = true;
                }
                Err(_) => {
                    println!("[WS] connect failed");
                    next_reconnect = now + Duration::from_secs(3);
                }
            }
        }

        let mut closed_detected = false;
        if let Some(client) = ws.as_mut() {
            if !ws_connected {
                client.queue_text(&config_msg);
                ws_connected = true;
            }
            client.pump_tx().await;

            // Drain every complete frame, then move on.
            loop {
                let frame = match client.poll().await {
                    Some(f) => f,
                    None => break,
                };
                match frame {
                    Frame::Ping(p) => {
                        client.queue_pong(&p);
                    }
                    Frame::Text(t) => {
                        let text = core::str::from_utf8(&t).unwrap_or("");
                        if orbis::json_str(text, "type") == Some("ready") {
                            server_ready = true;
                            state = OrbState::Idle;
                            ui_fx.last_activity = now;
                            if session.wake_mode {
                                session.mic_active = true;
                                client.queue_text("{\"type\":\"start\"}");
                                if pending_wake_tap {
                                    pending_wake_tap = false;
                                    client.queue_text(
                                        "{\"type\":\"interrupt\",\"listen\":true}",
                                    );
                                    ui_fx.open_listen_window(now, LISTEN_WINDOW_MS);
                                    ui_fx.wake_cue_until = Some(
                                        now + Duration::from_millis(WAKE_CUE_MS),
                                    );
                                    ui_fx.react(OrbReaction::Surprised, now);
                                }
                            }
                            force_render = true;
                            bottom_dirty = true;
                        } else {
                            if let Some(ty) = orbis::json_str(text, "type") {
                                if ty != "partial" && ty != "assistant_delta" {
                                    println!("[MSG] {}", ty);
                                }
                            }
                            handle_text(
                                text,
                                &mut state,
                                &mut session,
                                &mut pending_followup,
                                &mut ui_fx,
                                now,
                            );
                            force_render = true;
                            bottom_dirty = true;
                        }
                    }
                    Frame::Binary(b) => {
                        if !ui_fx.silent && b.len() >= 5 && b[0] == 2 {
                            let samples = (b.len() - 5) / 2;
                            println!("[AUD] {} samples", samples);
                            ui_fx.speech_total = ui_fx.speech_total.saturating_add(samples as u64);
                            playback_in.reserve(samples);
                            for i in 0..samples {
                                let lo = b[5 + 2 * i] as u16;
                                let hi = b[6 + 2 * i] as u16;
                                playback_in.push((lo | (hi << 8)) as i16);
                            }
                        }
                    }
                    Frame::Pong | Frame::Close => {}
                }
                if client.is_closed() {
                    closed_detected = true;
                    break;
                }
            }
            if client.is_closed() {
                closed_detected = true;
            }
        }

        if closed_detected {
            println!("[WS] closed");
            ws = None;
            ws_connected = false;
            server_ready = false;
            state = OrbState::Offline;
            session.mic_active = false;
            pending_followup = false;
            playback_in.clear();
            playback_pos = 0;
            tx_fifo.clear();
            tx_written_total = 0;
            audio_last_abs = None;
            last_audio_output = None;
            mic_pending.clear();
            resampler.reset();
            ui_fx.reaction = OrbReaction::None;
            ui_fx.sleeping = false;
            ui_fx.wake_cue_until = None;
            ui_fx.followup_until = None;
            ui_fx.listen_until = None;
            ui_fx.reset_speech();
            force_render = true;
            bottom_dirty = true;
            next_reconnect = Instant::now() + Duration::from_secs(1);
        }

        // Audio tick: runs whether or not the WebSocket is connected, so the
        // TX DMA keeps being fed and never reaches its drained state.
        if now >= next_audio {
            let mut ticks = 0u32;
            while now >= next_audio && ticks < 4 {
                next_audio += Duration::from_millis(TICK_MS);
                ticks += 1;
            }
            if next_audio < now {
                next_audio = now + Duration::from_millis(TICK_MS);
            }
            for _ in 0..ticks {
            let tail = last_audio_output
                .map_or(false, |t| (now - t) < Duration::from_millis(400));
            let playing = playback_pos < playback_in.len() || tail || pa_active;

            // Mic: always drain the RX DMA (full-duplex), forward only while
            // the server expects speech and the speaker is silent.
            let n = audio.capture_mono(&mut mic_scratch);
            let mic_streaming = session.mic_active
                && state == OrbState::Listening
                && !playing
                && !pending_followup;
            if mic_streaming {
                if n > 0 {
                    let mut peak = 0i32;
                    for &s in &mic_scratch[..n] {
                        let a = (s as i32).abs();
                        if a > peak {
                            peak = a;
                        }
                    }
                    let target = ((peak >> 6).min(255)) as u16;
                    mic_level = ((mic_level as u16 * 3 + target) / 4) as u8;
                    mic_pending.extend_from_slice(&mic_scratch[..n]);
                }
            } else {
                mic_pending.clear();
                mic_level = (mic_level as u16 * 3 / 4) as u8;
            }

            // Power the amp and the codec up ahead of the first sample so
            // they settle while silence is still playing.
            let has_audio = playback_pos < playback_in.len();
            if has_audio && !pa_active && pa_warmup_until.is_none() {
                let _ = audio_codec.unmute();
                pa_en.set_high();
                pa_active = true;
                pa_warmup_until = Some(now + Duration::from_millis(PA_WARMUP_MS));
            }
            let warming = pa_warmup_until.map_or(false, |until| now < until);

            // Playback: resample 24 kHz server audio to 16 kHz, exactly one
            // 20 ms tick worth of samples per tick so nothing is dropped.
            let mut out = [0i16; TICK_SAMPLES];
            let mut produced_audio = 0usize;
            if has_audio && !warming {
                let (consumed, produced) =
                    resampler.feed(&playback_in[playback_pos..], &mut out);
                if consumed > 0 {
                    ui_fx.speech_played = ui_fx.speech_played.saturating_add(consumed as u64);
                }
                playback_pos += consumed;
                if playback_pos >= playback_in.len() {
                    playback_in.clear();
                    playback_pos = 0;
                } else if playback_pos >= 16384 {
                    playback_in.drain(..playback_pos);
                    playback_pos = 0;
                }
                produced_audio = produced;
                if produced > 0 {
                    let mut peak = 0u32;
                    for &s in &out[..produced] {
                        let a = (s as i32).unsigned_abs();
                        if a > peak {
                            peak = a;
                        }
                    }
                    level = ((level as u32 * 3 + (peak >> 7).min(255)) / 4) as u8;
                }
            }
            // Track the absolute end of the real audio in the TX stream so
            // the amplifier stays on while samples are still queued in the
            // FIFO or the DMA ring.
            if produced_audio > 0 {
                audio_last_abs = Some(
                    tx_written_total + tx_fifo.len() as u64 + produced_audio as u64,
                );
            }
            let pending_audio = audio_last_abs
                .map_or(0u64, |end| end.saturating_sub(tx_written_total));
            if pending_audio > 0 || produced_audio > 0 {
                last_audio_output = Some(now);
            }
            // Append the real samples produced this tick, then top up with
            // silence only when the FIFO is running low. Keeping silence out
            // of a deep FIFO lets queued audio drain instead of accumulating
            // latency that is never recovered.
            if produced_audio > 0 {
                tx_fifo.extend_from_slice(&out[..produced_audio]);
            }
            if tx_fifo.len() < TICK_SAMPLES {
                tx_fifo.extend_from_slice(&out[produced_audio..]);
            }
            let written = audio.playback_mono(&tx_fifo);
            if written > 0 {
                tx_fifo.drain(..written);
                tx_written_total += written as u64;
            }

            // Power amp + DAC only while sound is expected, with a short
            // tail so consecutive sentences do not pop. last_audio_output
            // is refreshed until the last queued sample enters the DMA ring.
            let pa_should = playback_pos < playback_in.len()
                || produced_audio > 0
                || last_audio_output
                    .map_or(false, |t| (now - t) < Duration::from_millis(400));
            if !pa_should && pa_active {
                pa_active = false;
                pa_warmup_until = None;
                pa_en.set_low();
                let _ = audio_codec.shutdown();
            }

            // Client-bound work: mic frames and follow-up signal.
            if let Some(client) = ws.as_mut() {
                while mic_pending.len() >= FRAME_SAMPLES {
                    if client.tx_backlog() < 4096 {
                        let mut bytes = [0u8; FRAME_BYTES];
                        for i in 0..FRAME_SAMPLES {
                            let b = mic_pending[i].to_le_bytes();
                            bytes[2 * i] = b[0];
                            bytes[2 * i + 1] = b[1];
                        }
                        client.queue_binary(&bytes);
                    }
                    mic_pending.drain(..FRAME_SAMPLES);
                }

                // Follow-up: reopen the listening window once playback drained.
                if pending_followup && !pa_active && playback_pos >= playback_in.len() {
                    pending_followup = false;
                    if session.wake_mode && session.mic_active {
                        let msg = alloc::format!(
                            "{{\"type\":\"playback_end\",\"turn_id\":{}}}",
                            session.turn_id
                        );
                        client.queue_text(&msg);
                        ui_fx.followup_until = Some(now + Duration::from_millis(FOLLOWUP_MS));
                        ui_fx.open_listen_window(now, LISTEN_WINDOW_MS);
                        bottom_dirty = true;
                    }
                }
            }
            }
        }

        // Battery level, polled every 5 s.
        if now >= next_battery {
            next_battery = now + Duration::from_secs(5);
            let pct = power.get_battery_percent().ok();
            let chg = power.is_charging().unwrap_or(false);
            if !battery_logged {
                battery_logged = true;
                println!("[BAT] pct={:?} charging={}", pct, chg);
            }
            if pct != battery_pct || chg != charging {
                battery_pct = pct;
                charging = chg;
            }
        }

        // Audio being played keeps the orb in the speaking look.
        let ui_playing = playback_pos < playback_in.len() || pa_active;
        if ui_playing {
            ui_fx.last_activity = now;
        }
        let ui_state = display_state(state, ui_playing);
        if now >= next_reveal {
            next_reveal = now + Duration::from_millis(20);
            ui_fx.update_reveal(ui_state);
        }

        ui_fx.expire(now);
        let active_listen = ui_fx.active_listen(now, ui_state);
        let followup_ms = ui_fx.followup_ms(now);
        let wake_cue_active = ui_fx
            .wake_cue_until
            .map_or(false, |until| now < until);
        if ui_fx.reaction == OrbReaction::None
            && !ui_fx.sleeping
            && matches!(ui_state, OrbState::Idle | OrbState::Listening)
            && !active_listen
            && followup_ms == 0
            && !wake_cue_active
            && (now - ui_fx.last_activity) >= Duration::from_millis(SLEEP_AFTER_MS)
        {
            ui_fx.sleeping = true;
            force_render = true;
            bottom_dirty = true;
        }

        // === Input ===
        let pressed = boot_button.is_low();
        if pressed != boot_prev {
            boot_prev = pressed;
            if pressed {
                if session.wake_mode {
                    if let Some(cmd) = tap_command(state, ui_state, &mut session) {
                        if cmd.starts_with("{\"type\":\"interrupt") {
                            playback_in.clear();
                            playback_pos = 0;
                            tx_fifo.clear();
                            tx_written_total = 0;
                            audio_last_abs = None;
                            resampler.reset();
                            level = 0;
                            last_audio_output = None;
                            pending_followup = false;
                            ui_fx.followup_until = None;
                            ui_fx.abandon_speech();
                        }
                        if let Some(client) = ws.as_mut() {
                            if session.wake_mode && !server_ready {
                                pending_wake_tap = true;
                            } else if session.wake_mode && server_ready {
                                client.queue_text("{\"type\":\"start\"}");
                                client.queue_text(cmd);
                            } else {
                                client.queue_text(cmd);
                            }
                        }
                        ui_fx.react(OrbReaction::Surprised, now);
                        ui_fx.wake_cue_until = Some(now + Duration::from_millis(WAKE_CUE_MS));
                        force_render = true;
                        bottom_dirty = true;
                    }
                } else if !session.mic_active {
                    session.mic_active = true;
                    ui_fx.note_activity(now);
                    if let Some(client) = ws.as_mut() {
                        client.queue_text("{\"type\":\"start\"}");
                    }
                    bottom_dirty = true;
                }
            } else if session.mic_active && !session.wake_mode {
                session.mic_active = false;
                if let Some(client) = ws.as_mut() {
                    client.queue_text("{\"type\":\"stop\"}");
                }
                bottom_dirty = true;
            }
        }

        if now >= next_touch {
            next_touch = now + Duration::from_millis(8);
            match touch.poll() {
                Ok((point, swipe)) => {
                    if let Some(tp) = point {
                        let dx = ((tp.x as f32 - 205.0) / 150.0).clamp(-1.0, 1.0);
                        let dy = ((tp.y as f32 - 230.0) / 190.0).clamp(-1.0, 1.0);
                        ui_fx.gaze_tx = dx * 100.0;
                        ui_fx.gaze_ty = dy * 100.0;
                        ui_fx.last_touch = Some(now);
                        if ui_fx.sleeping {
                            ui_fx.note_activity(now);
                        }
                    }
                    if let Some(sw) = swipe {
                        match sw {
                            SwipeDirection::Up => {
                                session.wake_mode = true;
                                session.mic_active = true;
                                ui_fx.note_activity(now);
                                if let Some(client) = ws.as_mut() {
                                    client.queue_text("{\"type\":\"start\"}");
                                }
                                bottom_dirty = true;
                            }
                            SwipeDirection::Down => {
                                session.mic_active = false;
                                if let Some(client) = ws.as_mut() {
                                    client.queue_text("{\"type\":\"stop\"}");
                                }
                                bottom_dirty = true;
                            }
                            SwipeDirection::Tap { x, y } => {
                                println!("[TOUCH] tap {} {}", x, y);
                                ui_fx.note_activity(now);
                                if chrome::silent_button_hit(x, y) {
                                    ui_fx.silent = !ui_fx.silent;
                                    if ui_fx.silent {
                                        // Drop any audio in flight right away.
                                        playback_in.clear();
                                        playback_pos = 0;
                                        tx_fifo.clear();
                                        tx_written_total = 0;
                                        audio_last_abs = None;
                                        mic_pending.clear();
                                        resampler.reset();
                                        level = 0;
                                        last_audio_output = None;
                                        if pa_active {
                                            pa_active = false;
                                            pa_warmup_until = None;
                                            pa_en.set_low();
                                            let _ = audio_codec.shutdown();
                                        }
                                    }
                                    ui_fx.abandon_speech();
                                    bottom_dirty = true;
                                } else if chrome::mic_button_hit(x, y) {
                                    if session.mic_active {
                                        session.mic_active = false;
                                        if let Some(client) = ws.as_mut() {
                                            client.queue_text("{\"type\":\"stop\"}");
                                        }
                                    } else {
                                        session.mic_active = true;
                                        ui_fx.followup_until = None;
                                        if let Some(client) = ws.as_mut() {
                                            client.queue_text("{\"type\":\"start\"}");
                                        }
                                    }
                                    bottom_dirty = true;
                                } else {
                                    // Tapping the orb acts like the wake word.
                                    playback_in.clear();
                                    playback_pos = 0;
                                    tx_fifo.clear();
                                    tx_written_total = 0;
                                    audio_last_abs = None;
                                    mic_pending.clear();
                                    resampler.reset();
                                    level = 0;
                                    last_audio_output = None;
                                    if pa_active {
                                        pa_active = false;
                                        pa_warmup_until = None;
                                        pa_en.set_low();
                                        let _ = audio_codec.shutdown();
                                    }
                                    pending_followup = false;
                                    ui_fx.followup_until = None;
                                    ui_fx.sleeping = false;
                                    ui_fx.note_activity(now);
                                    ui_fx.reset_transcript();
                                    session.mic_active = true;
                                    if let Some(client) = ws.as_mut() {
                                        if server_ready {
                                            client.queue_text("{\"type\":\"start\"}");
                                            client
                                                .queue_text("{\"type\":\"interrupt\",\"listen\":true}");
                                        } else {
                                            pending_wake_tap = true;
                                        }
                                    }
                                    ui_fx.react(OrbReaction::Surprised, now);
                                    ui_fx.wake_cue_until =
                                        Some(now + Duration::from_millis(WAKE_CUE_MS));
                                    ui_fx.open_listen_window(now, LISTEN_WINDOW_MS);
                                    force_render = true;
                                    bottom_dirty = true;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Err(_) => {}
            }
        }

        let active_listen = ui_fx.active_listen(now, ui_state);
        let followup_ms = ui_fx.followup_ms(now);
        let sleeping_now = ui_fx.sleeping
            && matches!(ui_state, OrbState::Idle | OrbState::Listening)
            && !active_listen
            && ui_fx.reaction == OrbReaction::None;

        // Progressive sleep: dim and slow the orb to 1 Hz for one minute,
        // then power the panel off. Touch, button or server activity wakes it.
        if sleeping_now {
            if sleep_since.is_none() {
                sleep_since = Some(now);
                screen_dim = true;
                display.set_brightness(BRIGHTNESS_SLEEP);
                println!("[PWR] sleep dim");
                force_render = true;
                bottom_dirty = true;
            }
            if screen_dim
                && !screen_off
                && now - sleep_since.unwrap() >= Duration::from_millis(SLEEP_DIM_MS)
            {
                display.display_off();
                screen_dim = false;
                screen_off = true;
                println!("[PWR] screen off");
            }
        } else {
            if screen_off || screen_dim {
                if screen_off {
                    display.display_on();
                    screen_off = false;
                }
                println!("[PWR] wake");
                display.set_brightness(BRIGHTNESS_ACTIVE);
                screen_dim = false;
                last_header = None;
                force_render = true;
                bottom_dirty = true;
                next_render = now;
                next_bottom = now;
            }
            sleep_since = None;
        }

        // === Render ===
        let offline_slow = ui_state == OrbState::Offline && ui_fx.reaction == OrbReaction::None;
        let render_due = now >= next_render || force_render;
        if render_due && !screen_off {
            let interval = if sleeping_now {
                1000
            } else if offline_slow {
                200
            } else {
                33
            };
            next_render = now + Duration::from_millis(interval);
            force_render = false;

            // Gaze follows a recent touch, then eases back to center.
            let gaze_allowed = matches!(ui_state, OrbState::Idle | OrbState::Listening)
                && !sleeping_now
                && ui_fx.reaction == OrbReaction::None;
            if !gaze_allowed
                || ui_fx
                    .last_touch
                    .map_or(true, |t| (now - t) >= Duration::from_millis(2200))
            {
                ui_fx.gaze_tx = 0.0;
                ui_fx.gaze_ty = 0.0;
            }
            ui_fx.gaze_x += (ui_fx.gaze_tx - ui_fx.gaze_x) * 0.28;
            ui_fx.gaze_y += (ui_fx.gaze_ty - ui_fx.gaze_y) * 0.28;

            let render = OrbRender {
                state: ui_state,
                level,
                t: (now.as_millis() & 0xFFFF_FFFF) as u32,
                sleeping: sleeping_now,
                reaction: ui_fx.reaction,
                reaction_ms: ui_fx.reaction_ms(now),
                gaze_x: ui_fx.gaze_x.clamp(-100.0, 100.0) as i8,
                gaze_y: ui_fx.gaze_y.clamp(-100.0, 100.0) as i8,
                active_listen,
            };
            ui::orb::render_to_display(
                &mut display,
                &mut band_buf[..ui::orb::ORB_W * ui::orb::BAND_H],
                &render,
            );
        }

        // Header redraw on change.
        let header_info = HeaderInfo {
            silent: ui_fx.silent,
            mic_on: session.mic_active,
            wifi: if wifi_up {
                WifiStatus::Up
            } else if wifi_ready {
                WifiStatus::Connecting
            } else {
                WifiStatus::Down
            },
            server: if server_ready && ws_connected {
                ServerStatus::Ready
            } else if ws.is_some() || wifi_up {
                ServerStatus::Connecting
            } else {
                ServerStatus::Offline
            },
            battery_pct,
            charging,
        };
        if !screen_off && last_header != Some(header_info) {
            last_header = Some(header_info);
            chrome::render_header_to_display(&mut display, &mut band_buf, &header_info);
        }

        // Bottom panel: continuous refresh while animated, otherwise on change.
        let wake_cue_now = ui_state == OrbState::Listening
            && ui_fx
                .wake_cue_until
                .map_or(false, |until| now < until);
        if ui_state != last_bottom_state
            || sleeping_now != last_bottom_sleep
            || ui_fx.silent != last_bottom_silent
            || ui_fx.text_rev != last_bottom_text_rev
            || ui_fx.user_rev != last_bottom_user_rev
            || active_listen != last_bottom_active
            || wake_cue_now != last_bottom_wake_cue
        {
            bottom_dirty = true;
            last_bottom_state = ui_state;
            last_bottom_sleep = sleeping_now;
            last_bottom_silent = ui_fx.silent;
            last_bottom_text_rev = ui_fx.text_rev;
            last_bottom_user_rev = ui_fx.user_rev;
            last_bottom_active = active_listen;
            last_bottom_wake_cue = wake_cue_now;
        }
        let bottom_animated = (ui_state == OrbState::Listening && active_listen)
            || matches!(ui_state, OrbState::Thinking | OrbState::Speaking)
            || followup_ms > 0
            || ui_fx.reaction != OrbReaction::None;
        if !screen_off && now >= next_bottom && (bottom_dirty || bottom_animated) {
            let full = bottom_dirty;
            bottom_dirty = false;
            next_bottom = now + Duration::from_millis(45);
            let text_str = core::str::from_utf8(ui_fx.visible_text()).unwrap_or("");
            let user_str = core::str::from_utf8(&ui_fx.user_text).unwrap_or("");
            let info = BottomInfo {
                silent: ui_fx.silent,
                state: ui_state,
                sleeping: sleeping_now,
                user_text: user_str,
                text: text_str,
                reply_present: !ui_fx.text.is_empty(),
                active_listen,
                wake_cue: wake_cue_now,
                level,
                mic_level,
                t: (now.as_millis() & 0xFFFF_FFFF) as u32,
                followup_ms,
            };
            if full {
                chrome::render_bottom_to_display(&mut display, &mut band_buf, &info);
            } else {
                chrome::render_bottom_strip_to_display(&mut display, &mut band_buf, &info);
            }
        }

        if let Some(client) = ws.as_mut() {
            client.pump_tx().await;
        }

        Timer::after(Duration::from_millis(1)).await;
    }
}
