// WiFi credentials and the Orbis endpoint, injected at compile time via env
// vars. The firmware builds without them and simply reports "offline" until
// they are set at flash time.

use esp_radio::wifi::{AuthMethod, ClientConfig, ModeConfig};

pub fn ssid() -> &'static str {
    option_env!("WIFI_SSID").unwrap_or("")
}

pub fn pass() -> &'static str {
    option_env!("WIFI_PASS").unwrap_or("")
}

pub fn has_credentials() -> bool {
    !ssid().is_empty()
}

pub fn mode_config() -> ModeConfig {
    let pass = pass();
    let client = ClientConfig::default()
        .with_ssid(alloc::string::String::from(ssid()))
        .with_password(alloc::string::String::from(pass))
        .with_auth_method(if pass.is_empty() {
            AuthMethod::None
        } else {
            AuthMethod::WpaWpa2Personal
        });
    ModeConfig::Client(client)
}

pub fn orbis_host() -> &'static str {
    option_env!("ORBIS_HOST").unwrap_or("192.168.1.100")
}

pub fn orbis_port() -> u16 {
    option_env!("ORBIS_PORT")
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(8765)
}

pub fn orbis_lang() -> &'static str {
    option_env!("ORBIS_LANG").unwrap_or("fr")
}

pub fn wake_mode() -> bool {
    option_env!("ORBIS_WAKE").map(|s| s == "1").unwrap_or(false)
}

/// Network stack runner, spawned once at boot.
#[embassy_executor::task]
pub async fn net_task(
    mut runner: embassy_net::Runner<'static, esp_radio::wifi::WifiDevice<'static>>,
) -> ! {
    runner.run().await
}
