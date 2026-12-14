fn main() {
    for key in [
        "WIFI_SSID",
        "WIFI_PASS",
        "ORBIS_HOST",
        "ORBIS_PORT",
        "ORBIS_LANG",
        "ORBIS_WAKE",
    ] {
        println!("cargo:rerun-if-env-changed={}", key);
    }
    println!("cargo:rerun-if-changed=build.rs");
}
