# LG Ambilight: WLED extension

This checkout extends upstream `adeze/lg-hue-sync` 1.5.1 with direct WLED DDP
output and a German TV/browser interface. The daemon captures HDMI and Live TV using the same webOS video interface.
The built-in tuner is identified by the foreground app ID `com.webos.app.livetv`.
Home and other known apps pause capture until a supported source returns.

The interface is served on port 8088. The installed webOS launcher is named
**LG Ambilight**. The systemd service remains `lg-hue-sync`; the Homebrew boot
hook is `50-lg-hue-sync`.

## Settings

- WLED address and segment, four individual edge counts, first corner,
  direction and pixel offset.
- Output cadence from 20–60 FPS in the UI, brightness, saturation, gamma,
  temporal smoothing, sampling depth, bar detection and optional HDR compression.
- Bounded five-second RGB/white/side tests, manual start/stop and capture restart.
- Browser setup using the TV's LAN address.
- MQTT broker settings, optional TLS, Home Assistant switch discovery, retained
  state/availability and non-retained ON/OFF commands. Retained commands are ignored.

`wled.json` is saved beside `config.json` with mode 0600. The API never returns
the MQTT password. An empty password input retains the existing password when
broker and username are unchanged. Changing the username clears that association.

## Shared WLED controller

The output refuses to send until the selected segment exists with the exact
LED count, grouping 1 and spacing 0. WLED must have **Realtime → Use main segment
only** enabled, with that segment selected as `mainseg`. Readiness is checked on
a separate worker every two seconds; checks do not block frame processing.

No WLED hardware-output settings, presets, master brightness or segment-selection
settings are written by this app. Set up the new physical strip and its segment
before enabling output. Do not change the main segment while output is running;
the next readiness check will stop output after a conflicting configuration change.

RGB is sent via DDP on UDP 4048, with packet splitting above 480 pixels. WLED
handles the strip's configured RGBW conversion. The output samples only frames
from an actual capture backend; mock frames never drive LEDs.

## Installation and verification

Follow the upstream operations guide and its host/build gates. The isolated Zig
build documented there was used locally; inspect every ARM artifact for ELF32,
little-endian ARM EABI5 soft float, `/lib/ld-linux.so.3` and glibc <= 2.28.

`scripts/deploy.sh` verifies the transferred binary hash, installs the launcher
through `scripts/install_app_tv.py`, then provisions the native capture role and
the persistent boot hook. The installer retains Luna stdin until the terminal
installation event; closing it early can silently cancel the request on webOS.
Apply native role registration after package installation and before service start.

Packaging embeds the WLED settings interface directly in the TV application and
points its API requests at localhost. No browser redirect is required on webOS.

For the validated C4 firmware, `restart_on_resume` in the native configuration
requests a fresh supervised process when resuming from a pause or recovering a
capture session. The hardware is released before exit. systemd restarts only the
Ambilight process; the TV is not rebooted. This avoids reinitializing a capture
session in the same process on firmware that rejects that operation. Other
configurations retain upstream behaviour by default.

Local checks cannot prove Netflix/Dolby Vision colour accuracy, cold-boot
behaviour or physical LED output. Validate these separately on the actual TV.
The uninstall script backs up both configuration files unless purge is requested.
