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
use crate::drivers::framebuffer::Framebuffer;
use crate::drivers::qspi_bus::QspiBus;
use crate::net::ws::{Frame, WsClient};
use crate::orbis::Session;
use crate::power::Axp2101Power;
use crate::touch::Ft3168Touch;
use crate::ui::orb::{OrbRender, OrbState};

use embassy_net::tcp::TcpSocket;
use embassy_net::{Config as NetConfig, StackResources};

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

#[esp_rtos::main]
async fn main(_spawner: Spawner) {
    esp_alloc::heap_allocator!(size: 200 * 1024);

    let peripherals = esp_hal::init(
        esp_hal::Config::default().with_cpu_clock(esp_hal::clock::CpuClock::_160MHz),
    );

    esp_alloc::psram_allocator!(peripherals.PSRAM, esp_hal::psram);

    let timg0 = TimerGroup::new(peripherals.TIMG0);
    esp_rtos::start(timg0.timer0);

    esp_println::logger::init_logger_from_env();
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
    println!("[POWER] OK");

    // === Display (80 MHz QSPI DMA) ===
    let spi_config = SpiConfig::default()
        .with_frequency(Rate::from_mhz(80))
        .with_mode(SpiMode::_0);
    let (rx_buf, rx_desc, tx_buf, tx_desc) = dma_buffers!(8000);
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
    println!("[DISPLAY] OK");

    let mut fb = Framebuffer::new();
    fb.clear();
    fb.flush(&mut display);

    // === Touch ===
    let mut touch_rst = Output::new(peripherals.GPIO9, Level::High, OutputConfig::default());
    let _touch_int = Input::new(peripherals.GPIO38, InputConfig::default().with_pull(Pull::Up));
    touch_rst.set_low();
    delay.delay_millis(10);
    touch_rst.set_high();
    delay.delay_millis(50);
    let mut touch = Ft3168Touch::new(RefCellDevice::new(&i2c_ref));
    let _ = touch.init();
    println!("[TOUCH] OK");

    // === Audio codecs, then I2S ===
    let mut audio_codec = Es8311::new(RefCellDevice::new(&i2c_ref));
    let mut pa_en = Output::new(peripherals.GPIO46, Level::Low, OutputConfig::default());
    let _ = audio_codec.init();
    let _ = audio_codec.shutdown();

    let mut mic_codec = Es7210::new(RefCellDevice::new(&i2c_ref));
    let _ = mic_codec.init();
    println!("[CODEC] OK");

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

    let (rx_buf, rx_desc, tx_buf, tx_desc) = esp_hal::dma_circular_buffers!(4096, 4096);

    let mut i2s_tx = i2s
        .i2s_tx
        .with_bclk(peripherals.GPIO41)
        .with_ws(peripherals.GPIO45)
        .with_dout(peripherals.GPIO40)
        .build(tx_desc);

    let mut i2s_rx = i2s
        .i2s_rx
        .with_bclk(NoPin)
        .with_ws(NoPin)
        .with_din(peripherals.GPIO42)
        .build(rx_desc);

    let tx_transfer = i2s_tx.write_dma_circular(tx_buf).expect("TX DMA failed");
    let rx_transfer = i2s_rx.read_dma_circular(rx_buf).expect("RX DMA failed");
    let mut audio = Audio::new(rx_transfer, tx_transfer);
    println!("[AUDIO] I2S full-duplex OK");

    // === WiFi + network stack ===
    static RADIO: StaticCell<esp_radio::Controller<'static>> = StaticCell::new();
    let radio_controller: &'static esp_radio::Controller<'static> =
        RADIO.init(esp_radio::init().expect("esp-radio init failed"));

    let wifi_config =
        esp_radio::wifi::Config::default().with_power_save_mode(PowerSaveMode::Maximum);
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
        println!("[WIFI] connecting to \"{}\"...", net::wifi::ssid());
        if let Err(e) = wifi_controller.set_config(&net::wifi::mode_config()) {
            println!("[WIFI] set_config failed: {:?}", e);
        } else if let Err(e) = wifi_controller.start() {
            println!("[WIFI] start failed: {:?}", e);
        } else {
            // Scan once to confirm the target SSID and its auth method.
            match with_timeout(
                Duration::from_secs(8),
                wifi_controller.scan_with_config_async(esp_radio::wifi::ScanConfig::default()),
            )
            .await
            {
                Ok(Ok(aps)) => {
                    println!("[WIFI] scan: {} networks", aps.len());
                    for ap in aps.iter().take(12) {
                        println!(
                            "[WIFI]   \"{}\" ch={} rssi={} auth={:?}",
                            ap.ssid, ap.channel, ap.signal_strength, ap.auth_method
                        );
                    }
                }
                Ok(Err(e)) => println!("[WIFI] scan failed: {:?}", e),
                Err(_) => println!("[WIFI] scan timed out"),
            }

            match with_timeout(Duration::from_secs(15), wifi_controller.connect_async()).await {
                Ok(Ok(())) => {
                    for _ in 0..100 {
                        if stack.config_v4().is_some() {
                            break;
                        }
                        Timer::after(Duration::from_millis(100)).await;
                    }
                    wifi_up = stack.config_v4().is_some();
                    println!("[WIFI] link ok, dhcp={}", wifi_up);
                }
                Ok(Err(e)) => println!("[WIFI] connect failed: {:?}", e),
                Err(_) => println!("[WIFI] connect timed out"),
            }
        }
    }
    println!("[WIFI] connected={}", wifi_up);

    // === Session state ===
    let config_msg = alloc::format!(
        "{{\"type\":\"config\",\"language\":\"{}\"}}",
        net::wifi::orbis_lang()
    );
    let host = net::wifi::orbis_host();
    let port = net::wifi::orbis_port();

    let mut session = Session::new(net::wifi::wake_mode());
    let mut state = OrbState::Offline;
    let mut rendered_state = OrbState::Connecting;

    // Socket buffers live for the whole program; one socket is held at a time.
    static mut WS_RX: [u8; 8192] = [0u8; 8192];
    static mut WS_TX: [u8; 8192] = [0u8; 8192];

    let mut ws: Option<WsClient<'static>> = None;
    let mut ws_connected = false;
    let mut next_reconnect = Instant::now();

    // Audio + animation plumbing.
    let mut playback_in: Vec<i16> = Vec::with_capacity(8192);
    let mut mic_pending: Vec<i16> = Vec::with_capacity(4096);
    let mut resampler = Resampler::new();
    let mut mic_scratch = [0i16; 1024];
    let mut pending_followup = false;
    let mut level: u8 = 0;
    let mut pa_active = false;
    let mut last_playback = Instant::now();

    let mut next_audio = Instant::now();
    let mut next_render = Instant::now();

    // Button + touch.
    let boot_button = Input::new(peripherals.GPIO0, InputConfig::default().with_pull(Pull::Up));
    let mut boot_prev = true;

    println!("[MAIN] entering loop");

    loop {
        let now = Instant::now();

        // Reconnect WebSocket when the previous one closed.
        if ws.is_none() && wifi_up && now >= next_reconnect {
            let mut client = WsClient::new(TcpSocket::new(
                stack,
                unsafe { &mut WS_RX },
                unsafe { &mut WS_TX },
            ));
            match client.connect(host, port).await {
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
                let _ = client.send_text(&config_msg).await;
                ws_connected = true;
            }

            // Drain every complete frame, then move on.
            loop {
                let frame = match client.poll().await {
                    Some(f) => f,
                    None => break,
                };
                match frame {
                    Frame::Ping(p) => {
                        let _ = client.send_pong(&p).await;
                    }
                    Frame::Text(t) => {
                        let text = core::str::from_utf8(&t).unwrap_or("");
                        if orbis::json_str(text, "type") == Some("ready") {
                            state = OrbState::Idle;
                            if session.wake_mode && !session.mic_active {
                                session.mic_active = true;
                                let _ = client.send_text("{\"type\":\"start\"}").await;
                            }
                        } else {
                            handle_text(text, &mut state, &mut session, &mut pending_followup);
                        }
                    }
                    Frame::Binary(b) => {
                        if b.len() >= 5 && b[0] == 2 {
                            let samples = (b.len() - 5) / 2;
                            for i in 0..samples {
                                let lo = b[5 + 2 * i] as u16;
                                let hi = b[5 + 2 * i + 1] as u16;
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

            if !closed_detected && now >= next_audio {
                next_audio = now + Duration::from_millis(20);

                // Mic: always drain the RX DMA (full-duplex), keep only what we
                // forward. This also prevents a stale-audio burst on resume.
                let n = audio.capture_mono(&mut mic_scratch);
                if n > 0 && session.mic_active && state == OrbState::Listening && playback_in.is_empty()
                {
                    mic_pending.extend_from_slice(&mic_scratch[..n]);
                }

                while mic_pending.len() >= FRAME_SAMPLES {
                    let mut bytes = [0u8; FRAME_BYTES];
                    for i in 0..FRAME_SAMPLES {
                        let b = mic_pending[i].to_le_bytes();
                        bytes[2 * i] = b[0];
                        bytes[2 * i + 1] = b[1];
                    }
                    mic_pending.drain(..FRAME_SAMPLES);
                    if session.mic_active {
                        let _ = client.send_binary(&bytes).await;
                    }
                }

                // Playback: resample 24 kHz server audio down to 16 kHz.
                if !playback_in.is_empty() {
                    let mut out = [0i16; 512];
                    let (consumed, produced) = resampler.feed(&playback_in, &mut out);
                    if consumed > 0 {
                        playback_in.drain(..consumed);
                    }
                    if produced > 0 {
                        if state == OrbState::Speaking {
                            let mut peak = 0u32;
                            for &s in &out[..produced] {
                                let a = (s as i32).unsigned_abs();
                                if a > peak {
                                    peak = a;
                                }
                            }
                            level = ((level as u32 * 3 + (peak >> 7).min(255)) / 4) as u8;
                        }
                        let _ = audio.playback_mono(&out[..produced]);
                        last_playback = now;
                    }
                }

                // Follow-up: reopen the listening window once playback drained.
                if pending_followup && playback_in.is_empty() {
                    pending_followup = false;
                    if session.wake_mode && session.mic_active {
                        let msg = alloc::format!(
                            "{{\"type\":\"playback_end\",\"turn_id\":{}}}",
                            session.turn_id
                        );
                        let _ = client.send_text(&msg).await;
                    }
                }

                // Power amp + DAC only while sound is expected, with a short
                // tail so consecutive sentences do not pop.
                let pa_should = !playback_in.is_empty()
                    || (now - last_playback) < Duration::from_millis(400);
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
            }
        }

        if closed_detected {
            ws = None;
            ws_connected = false;
            state = OrbState::Offline;
            session.mic_active = false;
            pending_followup = false;
            playback_in.clear();
            next_reconnect = now + Duration::from_secs(1);
        }

        // === Input ===
        let pressed = boot_button.is_low();
        if pressed != boot_prev {
            boot_prev = pressed;
            if pressed {
                if state == OrbState::Speaking || state == OrbState::Thinking {
                    session.mic_active = true;
                    if let Some(client) = ws.as_mut() {
                        let _ = client.send_text("{\"type\":\"interrupt\",\"listen\":true}").await;
                    }
                } else if !session.mic_active {
                    session.mic_active = true;
                    if let Some(client) = ws.as_mut() {
                        let _ = client.send_text("{\"type\":\"start\"}").await;
                    }
                }
            } else if session.mic_active && !session.wake_mode {
                session.mic_active = false;
                if let Some(client) = ws.as_mut() {
                    let _ = client.send_text("{\"type\":\"stop\"}").await;
                }
            }
        }

        if let Ok((_, Some(swipe))) = touch.poll() {
            match swipe {
                crate::touch::SwipeDirection::Up => {
                    session.wake_mode = true;
                    session.mic_active = true;
                    if let Some(client) = ws.as_mut() {
                        let _ = client.send_text("{\"type\":\"start\"}").await;
                    }
                }
                crate::touch::SwipeDirection::Down => {
                    session.wake_mode = false;
                    session.mic_active = false;
                    if let Some(client) = ws.as_mut() {
                        let _ = client.send_text("{\"type\":\"stop\"}").await;
                    }
                }
                _ => {}
            }
        }

        // === Render ===
        if now >= next_render {
            next_render = now + Duration::from_millis(50);
            let render = OrbRender {
                state,
                level,
                t: (now.as_millis() & 0xFFFF_FFFF) as u32,
            };
            let (x, y, w, h) = ui::orb::render(&mut fb, &render);
            fb.flush_region(&mut display, x, y, w, h);

            if state != rendered_state {
                rendered_state = state;
                let (lx, ly, lw, lh) = ui::draw_status(&mut fb, state);
                fb.flush_region(&mut display, lx, ly, lw, lh);
            }
        }

        Timer::after(Duration::from_millis(2)).await;
    }
}
