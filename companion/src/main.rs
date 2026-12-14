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
use embassy_time::{with_timeout, Duration, Instant, Timer};

use esp_hal::delay::Delay;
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
use crate::ui::orb::{OrbRender, OrbState};

use embassy_net::tcp::TcpSocket;
use embassy_net::{Config as NetConfig, StackResources};

// Audio tick period: 20 ms, 320 mono samples at 16 kHz.
const TICK_MS: u64 = 20;
const TICK_SAMPLES: usize = 320;

/// Apply a server state message to the session and visual state.
fn handle_text(t: &str, state: &mut OrbState, session: &mut Session, pending_followup: &mut bool) {
    match orbis::json_str(t, "type") {
        Some("state") => {
            let s = orbis::json_str(t, "state").unwrap_or("idle");
            *state = orbis::state_from_server(s, true);
        }
        Some("assistant_done") => {
            session.turn_id = orbis::json_u32(t, "turn_id").unwrap_or(0);
            session.followup = orbis::json_bool(t, "followup").unwrap_or(false);
            *pending_followup = session.followup;
        }
        _ => {}
    }
}

/// Action triggered by a tap: interrupt while speaking, otherwise ensure
/// the microphone is active, and in wake mode open a command window right
/// away without requiring the wake word.
fn tap_command(state: OrbState, ui_state: OrbState, session: &mut Session) -> Option<&'static str> {
    if ui_state == OrbState::Speaking || state == OrbState::Thinking {
        session.mic_active = true;
        Some("{\"type\":\"interrupt\",\"listen\":true}")
    } else if session.wake_mode {
        if !session.mic_active {
            session.mic_active = true;
            Some("{\"type\":\"start\"}")
        } else if state == OrbState::Listening {
            Some("{\"type\":\"interrupt\",\"listen\":true}")
        } else {
            Some("{\"type\":\"start\"}")
        }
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
    esp_alloc::heap_allocator!(size: 200 * 1024);

    let peripherals = esp_hal::init(
        esp_hal::Config::default().with_cpu_clock(esp_hal::clock::CpuClock::_240MHz),
    );

    esp_alloc::psram_allocator!(peripherals.PSRAM, esp_hal::psram);

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    println!("[BOOT] Orbis companion");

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

    let mut wifi_up = false;
    if net::wifi::has_credentials() {
        if wifi_controller.set_config(&net::wifi::mode_config()).is_ok()
            && wifi_controller.start().is_ok()
        {
            match with_timeout(Duration::from_secs(15), wifi_controller.connect_async()).await {
                Ok(Ok(())) => {
                    for _ in 0..100 {
                        if stack.config_v4().is_some() {
                            break;
                        }
                        Timer::after(Duration::from_millis(100)).await;
                    }
                    wifi_up = stack.config_v4().is_some();
                }
                Ok(Err(e)) => println!("[WIFI] connect failed: {:?}", e),
                Err(_) => println!("[WIFI] connect timed out"),
            }
        }
    }
    println!("[WIFI] connected={}", wifi_up);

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
    // Boot chime: a short 440 Hz tone confirms the speaker path.
    if audio_codec.unmute().is_ok() {
        pa_en.set_high();
        let mut phase: u32 = 0;
        let mut tone = [0i16; 256];
        for _ in 0..18 {
            for s in tone.iter_mut() {
                phase = phase.wrapping_add(1802);
                *s = if phase & 0x8000 == 0 { 4000 } else { -4000 };
            }
            let _ = audio.playback_mono(&tone);
            let _ = audio.capture_mono(&mut scratch);
            Timer::after(Duration::from_millis(16)).await;
        }
        pa_en.set_low();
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

    // Socket buffers live for the whole program; one socket is held at a time.
    static mut WS_RX: [u8; 8192] = [0u8; 8192];
    static mut WS_TX: [u8; 8192] = [0u8; 8192];

    let mut ws: Option<WsClient<'static>> = None;
    let mut ws_connected = false;
    let mut next_reconnect = Instant::now();

    // Audio + animation plumbing.
    let mut playback_in: Vec<i16> = Vec::with_capacity(8192);
    let mut playback_pos: usize = 0;
    let mut tx_fifo: Vec<i16> = Vec::with_capacity(4096);
    let mut mic_pending: Vec<i16> = Vec::with_capacity(4096);
    let mut resampler = Resampler::new();
    let mut mic_scratch = [0i16; 1024];
    let mut pending_followup = false;
    let mut level: u8 = 0;
    let mut pa_active = false;
    let mut last_audio_output: Option<Instant> = None;

    let mut next_audio = Instant::now();
    let mut next_render = Instant::now();
    let mut next_touch = Instant::now();
    let mut rendered_state = OrbState::Connecting;
    let mut band_buf = alloc::vec![0u16; ui::orb::ORB_W * ui::orb::BAND_H];
    let mut status_buf = alloc::vec![0u16; ui::STATUS_W * ui::STATUS_H];

    // Button + touch.
    let boot_button = Input::new(peripherals.GPIO0, InputConfig::default().with_pull(Pull::Up));
    let mut boot_prev = true;

    loop {
        let now = Instant::now();

        // Reconnect WebSocket when the previous one closed.
        if ws.is_none() && wifi_up && now >= next_reconnect {
            let mut client = WsClient::new(TcpSocket::new(
                stack,
                unsafe { &mut WS_RX },
                unsafe { &mut WS_TX },
            ));
            // connect() can block for seconds (TCP + handshake). Keep the TX
            // DMA fed meanwhile, otherwise the ring drains and the DAC stalls.
            let connect_result = {
                let mut connect = core::pin::pin!(client.connect(host, port));
                loop {
                    match embassy_futures::select::select(
                        connect.as_mut(),
                        Timer::after(Duration::from_millis(10)),
                    )
                    .await
                    {
                        embassy_futures::select::Either::First(r) => break r,
                        embassy_futures::select::Either::Second(_) => {
                            let _ = audio.capture_mono(&mut mic_scratch);
                            let half = [0i16; TICK_SAMPLES / 2];
                            let _ = audio.playback_mono(&half);
                        }
                    }
                }
            };
            match connect_result {
                Ok(()) => {
                    ws = Some(client);
                    ws_connected = false;
                    state = OrbState::Connecting;
                }
                Err(_) => {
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
                            state = OrbState::Idle;
                            if session.wake_mode && !session.mic_active {
                                session.mic_active = true;
                                client.queue_text("{\"type\":\"start\"}");
                            }
                        } else {
                            handle_text(text, &mut state, &mut session, &mut pending_followup);
                        }
                    }
                    Frame::Binary(b) => {
                        if b.len() >= 5 && b[0] == 2 {
                            let samples = (b.len() - 5) / 2;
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
            ws = None;
            ws_connected = false;
            state = OrbState::Offline;
            session.mic_active = false;
            pending_followup = false;
            playback_in.clear();
            playback_pos = 0;
            tx_fifo.clear();
            mic_pending.clear();
            resampler.reset();
            next_reconnect = Instant::now() + Duration::from_secs(1);
        }

        // Audio tick: runs whether or not the WebSocket is connected, so the
        // TX DMA keeps being fed and never reaches its drained state.
        if now >= next_audio {
            next_audio += Duration::from_millis(TICK_MS);
            if next_audio < now {
                next_audio = now + Duration::from_millis(TICK_MS);
            }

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
                    mic_pending.extend_from_slice(&mic_scratch[..n]);
                }
            } else {
                mic_pending.clear();
            }

            // Playback: resample 24 kHz server audio to 16 kHz, exactly one
            // 20 ms tick worth of samples per tick so nothing is dropped.
            let mut out = [0i16; TICK_SAMPLES];
            let mut produced_audio = 0usize;
            if playback_pos < playback_in.len() {
                let (consumed, produced) =
                    resampler.feed(&playback_in[playback_pos..], &mut out);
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
                    last_audio_output = Some(now);
                }
            }
            // The driver only accepts whole 16 ms DMA chunks, so keep the
            // remainder in a small FIFO until a descriptor is free.
            tx_fifo.extend_from_slice(&out);
            let written = audio.playback_mono(&tx_fifo);
            if written > 0 {
                tx_fifo.drain(..written);
            }

            // Power amp + DAC only while sound is expected, with a short
            // tail so consecutive sentences do not pop.
            let pa_should = playback_pos < playback_in.len()
                || produced_audio > 0
                || last_audio_output
                    .map_or(false, |t| (now - t) < Duration::from_millis(400));
            if pa_should != pa_active {
                pa_active = pa_should;
                if pa_should {
                    let _ = audio_codec.unmute();
                    pa_en.set_high();
                } else {
                    pa_en.set_low();
                    let _ = audio_codec.shutdown();
                }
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
                    }
                }
            }
        }

        // Audio being played keeps the orb in the speaking look.
        let ui_playing = playback_pos < playback_in.len() || pa_active;
        let ui_state = display_state(state, ui_playing);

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
                            resampler.reset();
                            level = 0;
                            last_audio_output = None;
                            pending_followup = false;
                        }
                        if let Some(client) = ws.as_mut() {
                            client.queue_text(cmd);
                        }
                    }
                } else if !session.mic_active {
                    session.mic_active = true;
                    if let Some(client) = ws.as_mut() {
                        client.queue_text("{\"type\":\"start\"}");
                    }
                }
            } else if session.mic_active && !session.wake_mode {
                session.mic_active = false;
                if let Some(client) = ws.as_mut() {
                    client.queue_text("{\"type\":\"stop\"}");
                }
            }
        }

        if now >= next_touch {
            next_touch = now + Duration::from_millis(8);
            match touch.poll() {
                Ok((_, swipe)) => {
                    if let Some(sw) = swipe {
                        match sw {
                            SwipeDirection::Up => {
                                session.wake_mode = true;
                                session.mic_active = true;
                                if let Some(client) = ws.as_mut() {
                                    client.queue_text("{\"type\":\"start\"}");
                                }
                            }
                            SwipeDirection::Down => {
                                session.mic_active = false;
                                if let Some(client) = ws.as_mut() {
                                    client.queue_text("{\"type\":\"stop\"}");
                                }
                            }
                            SwipeDirection::Tap => {
                                if let Some(cmd) = tap_command(state, ui_state, &mut session) {
                                    if cmd.starts_with("{\"type\":\"interrupt") {
                                        playback_in.clear();
                                        playback_pos = 0;
                                        tx_fifo.clear();
                                        resampler.reset();
                                        level = 0;
                                        last_audio_output = None;
                                        pending_followup = false;
                                    }
                                    if let Some(client) = ws.as_mut() {
                                        client.queue_text(cmd);
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Err(_) => {}
            }
        }

        // === Render ===
        if now >= next_render {
            next_render = now + Duration::from_millis(33);
            let render = OrbRender {
                state: ui_state,
                level,
                t: (now.as_millis() & 0xFFFF_FFFF) as u32,
            };
            ui::orb::render_to_display(&mut display, &mut band_buf, &render);

            if ui_state != rendered_state {
                rendered_state = ui_state;
                ui::render_status(ui_state, &mut status_buf);
                display.set_addr_window(0, ui::STATUS_Y, ui::STATUS_W as u16, ui::STATUS_H as u16);
                display.bus_mut().begin_pixels();
                let bytes = unsafe {
                    core::slice::from_raw_parts(
                        status_buf.as_ptr() as *const u8,
                        ui::STATUS_W * ui::STATUS_H * 2,
                    )
                };
                display.bus_mut().write_wire_bytes(bytes);
                display.bus_mut().end_pixels();
            }
        }

        if let Some(client) = ws.as_mut() {
            client.pump_tx().await;
        }

        Timer::after(Duration::from_millis(2)).await;
    }
}
