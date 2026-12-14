#!/usr/bin/env bash
# Compile et flashe le compagnon Orbis sur la carte ESP32-S3.
# Les identifiants WiFi sont saisis sans echo et ne sont jamais ecrits sur disque.
set -euo pipefail
cd "$(dirname "$0")"

if [ "${1:-}" = "-h" ] || [ "${1:-}" = "--help" ]; then
  echo "Usage: ./companion/flash.sh"
  echo "Demande le SSID, le mot de passe WiFi, l'adresse du serveur et le port serie,"
  echo "puis compile et flashe le firmware sur la carte branchee en USB."
  exit 0
fi

if [ ! -f "$HOME/export-esp.sh" ]; then
  echo "Toolchain Espressif introuvable. Installer une fois :"
  echo "  cargo install espup cargo-espflash"
  echo "  espup install"
  exit 1
fi
# shellcheck disable=SC1091
source "$HOME/export-esp.sh"

if ! command -v cargo >/dev/null 2>&1; then
  echo "cargo est requis: https://rustup.rs"
  exit 1
fi
if ! command -v cargo-espflash >/dev/null 2>&1; then
  echo "cargo-espflash est requis: cargo install cargo-espflash"
  exit 1
fi
if ! rustup toolchain list 2>/dev/null | grep -q '^esp'; then
  echo "Toolchain esp absente: lancer espup install"
  exit 1
fi

valid_ipv4() {
  local ip="$1"
  [[ "$ip" =~ ^([0-9]{1,3}\.){3}[0-9]{1,3}$ ]] || return 1
  local old_ifs="$IFS"
  IFS=.
  local octet
  for octet in $ip; do
    [ "$((10#$octet))" -le 255 ] || { IFS="$old_ifs"; return 1; }
  done
  IFS="$old_ifs"
  return 0
}

detect_lan_ip() {
  local iface ip
  iface="$(route -n get default 2>/dev/null | awk '/interface:/{print $2; exit}')"
  if [ -n "$iface" ]; then
    ip="$(ipconfig getifaddr "$iface" 2>/dev/null || true)"
    if [ -n "$ip" ]; then
      printf '%s\n' "$ip"
      return 0
    fi
  fi
  for iface in en0 en1; do
    ip="$(ipconfig getifaddr "$iface" 2>/dev/null || true)"
    if [ -n "$ip" ]; then
      printf '%s\n' "$ip"
      return 0
    fi
  done
  return 1
}

echo "Configuration du compagnon Orbis"
echo "Le mot de passe WiFi ne sera ni affiche, ni enregistre dans un fichier."
echo

while true; do
  read -r -p "Nom du reseau WiFi (SSID) : " wifi_ssid
  if [ -n "$wifi_ssid" ]; then
    break
  fi
  echo "Le SSID ne peut pas etre vide."
done

read -r -s -p "Mot de passe WiFi (invisible, Entree pour un reseau ouvert) : " wifi_pass
echo

local_ip="$(detect_lan_ip || true)"
while true; do
  if [ -n "$local_ip" ]; then
    read -r -p "Adresse IPv4 du serveur Orbis [$local_ip] : " orbis_host
    orbis_host="${orbis_host:-$local_ip}"
  else
    read -r -p "Adresse IPv4 du serveur Orbis : " orbis_host
  fi
  if valid_ipv4 "$orbis_host"; then
    break
  fi
  echo "Adresse IPv4 invalide."
done

while true; do
  read -r -p "Port du serveur Orbis [8765] : " orbis_port
  orbis_port="${orbis_port:-8765}"
  case "$orbis_port" in
    ''|*[!0-9]*) ;;
    *)
      if [ "$orbis_port" -ge 1 ] && [ "$orbis_port" -le 65535 ]; then
        break
      fi
      ;;
  esac
  echo "Port invalide."
done

while true; do
  read -r -p "Langue du compagnon (fr/en) [fr] : " orbis_lang
  orbis_lang="${orbis_lang:-fr}"
  case "$orbis_lang" in
    fr|en) break ;;
    *) echo "Choisir fr ou en." ;;
  esac
done

while true; do
  read -r -p "Mode mot d'eveil (1) ou appui pour parler (0) [1] : " orbis_wake
  orbis_wake="${orbis_wake:-1}"
  case "$orbis_wake" in
    0|1) break ;;
    *) echo "Choisir 0 ou 1." ;;
  esac
done

default_serial=""
serial_count=0
for dev in /dev/cu.usbmodem* /dev/cu.usbserial* /dev/ttyACM* /dev/ttyUSB*; do
  if [ -e "$dev" ]; then
    if [ "$serial_count" -eq 0 ]; then
      default_serial="$dev"
    fi
    serial_count=$((serial_count + 1))
  fi
done

while true; do
  if [ -n "$default_serial" ]; then
    read -r -p "Port serie de la carte ESP32-S3 [$default_serial] : " serial_port
    serial_port="${serial_port:-$default_serial}"
  else
    read -r -p "Port serie de la carte ESP32-S3 (ex: /dev/cu.usbmodem3101) : " serial_port
  fi
  if [ -n "$serial_port" ] && [ -e "$serial_port" ]; then
    break
  fi
  echo "Port serie introuvable: $serial_port"
done

echo
echo "WiFi    : $wifi_ssid"
echo "Serveur : $orbis_host:$orbis_port"
echo "Langue  : $orbis_lang"
echo "Reveil  : $orbis_wake"
echo "Port    : $serial_port"
echo "Les identifiants WiFi sont uniquement injectes pendant la compilation."
echo "La carte va redemarrer apres le flashage."
read -r -p "Flasher maintenant ? [O/n] : " confirm
case "${confirm:-O}" in
  o|O|oui|Oui|y|Y|yes|Yes) ;;
  *) echo "Annule."; exit 0 ;;
esac

echo "Compilation et flashage en cours..."
exec env \
  WIFI_SSID="$wifi_ssid" \
  WIFI_PASS="$wifi_pass" \
  ORBIS_HOST="$orbis_host" \
  ORBIS_PORT="$orbis_port" \
  ORBIS_LANG="$orbis_lang" \
  ORBIS_WAKE="$orbis_wake" \
  cargo espflash flash --release --port "$serial_port"
