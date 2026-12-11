//! WLED output for the LG capture pipeline. The selected segment must already
//! exist and be isolated in WLED; this module never changes controller wiring.
use crate::{
    capture::CapturedFrame,
    color::{RgbColor, ZoneSampler},
    config::LightZone,
};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    net::{IpAddr, SocketAddr, UdpSocket},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, RwLock,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub enabled: bool,
    pub host: String,
    pub segment: u8,
    /// Top, right, bottom, left, seen from in front of the television.
    pub sides: [u16; 4],
    pub corner: u8,
    pub offset: usize,
    pub reversed: bool,
    pub fps: u8,
    pub brightness: f32,
    pub saturation: f32,
    pub gamma: f32,
    pub smoothing: f32,
    pub depth: f32,
    pub bars: bool,
    pub hdr: bool,
    pub mqtt: MqttSettings,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            segment: 1,
            sides: [0; 4],
            corner: 0,
            offset: 0,
            reversed: false,
            fps: 30,
            brightness: 0.6,
            saturation: 1.0,
            gamma: 1.0,
            smoothing: 0.35,
            depth: 0.08,
            bars: true,
            hdr: false,
            mqtt: MqttSettings::default(),
        }
    }
}
impl Settings {
    pub fn count(&self) -> usize {
        self.sides.iter().map(|n| usize::from(*n)).sum()
    }
    pub fn validate(&self) -> Result<()> {
        if !self.host.is_empty() {
            let _: IpAddr = self
                .host
                .parse()
                .context("Bitte eine gültige WLED-IP-Adresse eingeben")?;
        }
        if self.enabled && (self.host.is_empty() || self.count() == 0) {
            bail!("WLED-Adresse und LED-Anzahl fehlen");
        }
        if self.count() > 1024 || (self.count() > 0 && self.offset >= self.count()) {
            bail!("LED-Anzahl oder Startposition ist ungültig");
        }
        if self.segment > 31 || self.corner > 3 || !(1..=60).contains(&self.fps) {
            bail!("Segment oder Bildrate ist ungültig");
        }
        self.mqtt.validate()?;
        for (name, value, min, max) in [
            ("Helligkeit", self.brightness, 0.0, 1.0),
            ("Sättigung", self.saturation, 0.0, 2.5),
            ("Gamma", self.gamma, 0.5, 2.0),
            ("Glättung", self.smoothing, 0.05, 1.0),
            ("Abtasttiefe", self.depth, 0.01, 0.3),
        ] {
            if !value.is_finite() || !(min..=max).contains(&value) {
                bail!("{name} liegt außerhalb des gültigen Bereichs");
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Controller {
    settings: RwLock<Settings>,
    path: RwLock<Option<PathBuf>>,
    revision: AtomicU64,
    ready_revision: AtomicU64,
    pub error: RwLock<Option<String>>,
    pub frames: AtomicU64,
    pub test_generation: AtomicU64,
}
impl Controller {
    pub fn load(&self, path: PathBuf) {
        if path.exists() {
            match std::fs::read(&path)
                .context("WLED-Konfiguration lesen")
                .and_then(|b| Ok(serde_json::from_slice::<Settings>(&b)?))
                .and_then(|s| {
                    s.validate()?;
                    Ok(s)
                }) {
                Ok(settings) => *self.settings.write().unwrap() = settings,
                Err(e) => *self.error.write().unwrap() = Some(e.to_string()),
            }
        }
        *self.path.write().unwrap() = Some(path);
        self.revision.fetch_add(1, Ordering::Relaxed);
    }
    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }
    pub fn save(&self, mut settings: Settings) -> Result<()> {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        settings.validate()?;
        // Serialize concurrent writes before creating the same private staging file.
        let mut current = self.settings.write().unwrap();
        if settings.mqtt.password.is_empty()
            && settings.mqtt.host == current.mqtt.host
            && settings.mqtt.username == current.mqtt.username
        {
            settings.mqtt.password = current.mqtt.password.clone();
        }
        let path = self
            .path
            .read()
            .unwrap()
            .clone()
            .context("Konfiguration noch nicht initialisiert")?;
        let staged = path.with_extension("json.new");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&staged)?;
        file.write_all(&serde_json::to_vec_pretty(&settings)?)?;
        file.sync_all()?;
        std::fs::rename(&staged, &path)?;
        std::fs::File::open(path.parent().context("Konfigurationsordner fehlt")?)?.sync_all()?;
        *current = settings;
        *self.error.write().unwrap() = None;
        self.revision.fetch_add(1, Ordering::Relaxed);
        self.cancel_test();
        Ok(())
    }
    pub fn cancel_test(&self) {
        self.test_generation
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| Some((v + 2) & !1))
            .ok();
    }
    pub fn ready(&self) -> bool {
        self.ready_revision.load(Ordering::Relaxed) == self.revision.load(Ordering::Relaxed)
            && self.settings().enabled
    }
}

pub fn web_address() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    Some(format!("http://{}:8088/", socket.local_addr().ok()?.ip()))
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct MqttSettings {
    pub enabled: bool,
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub username: String,
    pub password: String,
    pub client_id: String,
}
impl std::fmt::Debug for MqttSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MqttSettings")
            .field("enabled", &self.enabled)
            .finish_non_exhaustive()
    }
}
impl Default for MqttSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            host: String::new(),
            port: 1883,
            tls: false,
            username: String::new(),
            password: String::new(),
            client_id: "lg_ambilight".into(),
        }
    }
}
impl MqttSettings {
    fn validate(&self) -> Result<()> {
        if self.enabled && (self.host.trim().is_empty() || self.port == 0) {
            bail!("MQTT-Broker und Port fehlen");
        }
        if self.client_id.is_empty()
            || self.client_id.len() > 48
            || !self
                .client_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        {
            bail!("MQTT-Gerätekennung darf nur Buchstaben, Zahlen, _ und - enthalten");
        }
        Ok(())
    }
}

pub async fn mqtt(
    shared: Arc<crate::web::SharedState>,
    shutdown: tokio_util::sync::CancellationToken,
) {
    use rumqttc::{
        AsyncClient, Event, LastWill, MqttOptions, Packet, QoS, TlsConfiguration, Transport,
    };
    loop {
        let settings = shared.wled.settings().mqtt;
        if !settings.enabled {
            tokio::select! {_=shutdown.cancelled()=>return,_=tokio::time::sleep(Duration::from_secs(1))=>continue};
        }
        let base = format!("lgambilight/{}", settings.client_id);
        let command = format!("{base}/set");
        let state_topic = format!("{base}/state");
        let availability = format!("{base}/availability");
        let mut options = MqttOptions::new(&settings.client_id, &settings.host, settings.port);
        options
            .set_keep_alive(Duration::from_secs(15))
            .set_last_will(LastWill::new(
                &availability,
                "offline",
                QoS::AtLeastOnce,
                true,
            ));
        if !settings.username.is_empty() {
            options.set_credentials(&settings.username, &settings.password);
        }
        if settings.tls {
            options.set_transport(Transport::tls_with_config(TlsConfiguration::Native));
        }
        let (client, mut events) = AsyncClient::new(options, 16);
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut connected = false;
        let mut previous = None;
        loop {
            tokio::select! {
                _=shutdown.cancelled()=>{let _=client.try_publish(&availability,QoS::AtLeastOnce,true,"offline");let _=client.try_disconnect();let _=tokio::time::timeout(Duration::from_secs(1),async{for _ in 0..5{if events.poll().await.is_err(){break;}}}).await;return;},
                _=tick.tick()=>{
                    if shared.wled.settings().mqtt!=settings {let _=client.try_publish(&availability,QoS::AtLeastOnce,true,"offline");let _=client.try_disconnect();let _=tokio::time::timeout(Duration::from_secs(1),async{for _ in 0..5{if events.poll().await.is_err(){break;}}}).await;break;}
                    if connected {let active=shared.wled_requested_running();if previous!=Some(active) && client.try_publish(&state_topic,QoS::AtLeastOnce,true,if active{"ON"}else{"OFF"}).is_ok(){previous=Some(active);}}
                },
                event=events.poll()=>match event{
                    Ok(Event::Incoming(Packet::ConnAck(_)))=>{
                        connected=true;previous=None;
                        let _=client.try_subscribe(&command,QoS::AtLeastOnce);
                        let discovery=serde_json::json!({"name":"Ambilight","unique_id":format!("{}_switch",settings.client_id),"command_topic":command,"state_topic":state_topic,"availability_topic":availability,"device":{"identifiers":[format!("lgambilight_{}",settings.client_id)],"name":"LG Ambilight","manufacturer":"LG Ambilight Community","model":"webOS WLED","sw_version":env!("CARGO_PKG_VERSION")}});
                        let _=client.try_publish(format!("homeassistant/switch/{}/config",settings.client_id),QoS::AtLeastOnce,true,discovery.to_string());
                        let _=client.try_publish(&availability,QoS::AtLeastOnce,true,"online");
                    },
                    Ok(Event::Incoming(Packet::Publish(message))) if message.topic==command && !message.retain=>{
                        match message.payload.as_ref(){b"ON"=>{shared.wled_control(true).await;},b"OFF"=>{shared.wled_control(false).await;},_=>{}}
                    },
                    Err(_)=>{connected=false;tokio::select!{_=shutdown.cancelled()=>return,_=tokio::time::sleep(Duration::from_secs(3))=>{}}},
                    _=>{}
                }
            }
        }
    }
}

pub async fn monitor(controller: Arc<Controller>, shutdown: tokio_util::sync::CancellationToken) {
    loop {
        let revision = controller.revision.load(Ordering::Relaxed);
        let settings = controller.settings();
        if settings.enabled {
            let result = tokio::task::spawn_blocking(move || check(&settings)).await;
            if controller.revision.load(Ordering::Relaxed) == revision {
                match result {
                    Ok(Ok(_)) => {
                        controller.ready_revision.store(revision, Ordering::Relaxed);
                        *controller.error.write().unwrap() = None;
                    }
                    other => {
                        controller.ready_revision.store(0, Ordering::Relaxed);
                        *controller.error.write().unwrap() = Some(match other {
                            Ok(Err(e)) => e.to_string(),
                            Err(e) => e.to_string(),
                            _ => unreachable!(),
                        });
                    }
                }
            }
        } else {
            controller.ready_revision.store(0, Ordering::Relaxed);
        }
        tokio::select! {_ = shutdown.cancelled()=>break,_=tokio::time::sleep(Duration::from_secs(2))=>{}}
    }
}

pub fn zones(settings: &Settings) -> Vec<LightZone> {
    let mut result = Vec::with_capacity(settings.count());
    for (side, count) in settings.sides.iter().copied().enumerate() {
        for index in 0..count {
            let a = f32::from(index) / f32::from(count);
            let b = f32::from(index + 1) / f32::from(count);
            let d = settings.depth;
            let (x_min, x_max, y_min, y_max) = match side {
                0 => (a, b, 0.0, d),
                1 => (1.0 - d, 1.0, a, b),
                2 => (1.0 - b, 1.0 - a, 1.0 - d, 1.0),
                _ => (0.0, d, 1.0 - b, 1.0 - a),
            };
            result.push(LightZone {
                channel_id: (result.len() % 256) as u8,
                name: format!("{side}:{index}"),
                hue_channel_position: None,
                hue_device_id: None,
                hue_segment_index: None,
                hue_segment_count: None,
                hue_positions: vec![],
                x_min,
                x_max,
                y_min,
                y_max,
            });
        }
    }
    result
}

fn arrange(colors: Vec<RgbColor>, settings: &Settings) -> Vec<RgbColor> {
    if colors.is_empty() {
        return colors;
    }
    let count = colors.len();
    let corner: usize = settings
        .sides
        .iter()
        .take(usize::from(settings.corner))
        .map(|n| usize::from(*n))
        .sum();
    (0..count)
        .map(|i| {
            colors
                [(corner + settings.offset + if settings.reversed { count - i } else { i }) % count]
        })
        .collect()
}

fn read_json(host: &str, endpoint: &str) -> Result<serde_json::Value> {
    let address: IpAddr = host.parse()?;
    let authority = SocketAddr::new(address, 80);
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(800)))
        .max_redirects(0)
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let value = agent
        .get(format!("http://{authority}/json/{endpoint}"))
        .call()?
        .body_mut()
        .with_config()
        .limit(256 * 1024)
        .read_json()?;
    Ok(value)
}

/// A shared controller must be in main-segment-only realtime mode. No fallback
/// to whole-controller output is allowed, including for test colours.
pub fn check(settings: &Settings) -> Result<serde_json::Value> {
    settings.validate()?;
    if settings.host.is_empty() || settings.count() == 0 {
        bail!("Bitte zuerst WLED-Adresse und LED-Anzahl einstellen");
    }
    let config = read_json(&settings.host, "cfg")?;
    let state = read_json(&settings.host, "state")?;
    check_documents(settings, &config, &state)
}

fn check_documents(
    settings: &Settings,
    config: &serde_json::Value,
    state: &serde_json::Value,
) -> Result<serde_json::Value> {
    if config.pointer("/if/live/mso").and_then(|v| v.as_bool()) != Some(true) {
        bail!("In WLED unter Sync Interfaces „Use main segment only“ aktivieren. Die Schrankbeleuchtung wird sonst mit angesteuert.");
    }
    if state.get("mainseg").and_then(|v| v.as_u64()) != Some(u64::from(settings.segment)) {
        bail!(
            "In WLED muss das Ambilight-Segment {} als Hauptsegment ausgewählt sein.",
            settings.segment
        );
    }
    let segment = state
        .get("seg")
        .and_then(|v| v.as_array())
        .and_then(|s| {
            s.iter()
                .find(|s| s["id"].as_u64() == Some(u64::from(settings.segment)))
        })
        .context("Das gewählte Ambilight-Segment existiert noch nicht")?;
    let len = segment["len"].as_u64().unwrap_or_else(|| {
        segment["stop"]
            .as_u64()
            .unwrap_or(0)
            .saturating_sub(segment["start"].as_u64().unwrap_or(0))
    });
    if len != settings.count() as u64 {
        bail!(
            "Das WLED-Segment hat {len} LEDs, eingestellt sind {}.",
            settings.count()
        );
    }
    if segment["grp"].as_u64().unwrap_or(1) != 1 || segment["spc"].as_u64().unwrap_or(0) != 0 {
        bail!("Im Ambilight-Segment müssen Gruppierung 1 und Abstand 0 eingestellt sein");
    }
    Ok(serde_json::json!({"ok":true,"leds":len,"segment":settings.segment}))
}

pub struct Sender {
    socket: UdpSocket,
    sequence: u8,
}
impl Sender {
    fn new(host: &str) -> Result<Self> {
        let ip: IpAddr = host.parse()?;
        let socket = UdpSocket::bind(if ip.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" })?;
        socket.connect(SocketAddr::new(ip, 4048))?;
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket,
            sequence: 0,
        })
    }
    fn send(&mut self, colors: &[RgbColor]) -> Result<()> {
        let bytes: Vec<u8> = colors.iter().flat_map(|c| [c.r, c.g, c.b]).collect();
        for (index, data) in bytes.chunks(1440).enumerate() {
            self.sequence = self.sequence % 15 + 1;
            let mut packet = vec![
                if index * 1440 + data.len() == bytes.len() {
                    0x41
                } else {
                    0x40
                },
                self.sequence,
                0x0b,
                1,
            ];
            packet.extend_from_slice(&((index * 1440) as u32).to_be_bytes());
            packet.extend_from_slice(&(data.len() as u16).to_be_bytes());
            packet.extend_from_slice(data);
            match self.socket.send(&packet) {
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }
}

pub struct Output {
    controller: Arc<Controller>,
    revision: u64,
    settings: Settings,
    sampler: Option<ZoneSampler>,
    sender: Option<Sender>,
    next_frame: Option<Instant>,
}

fn frame_due(next: &mut Option<Instant>, now: Instant, period: Duration) -> bool {
    if next.is_some_and(|deadline| now < deadline) {
        return false;
    }
    let base = next
        .filter(|deadline| now.duration_since(*deadline) < period)
        .unwrap_or(now);
    *next = Some(base + period);
    true
}
impl Output {
    pub fn new(controller: Arc<Controller>) -> Self {
        Self {
            controller,
            revision: u64::MAX,
            settings: Settings::default(),
            sampler: None,
            sender: None,
            next_frame: None,
        }
    }
    pub fn frame(&mut self, frame: &CapturedFrame<'_>, hardware: bool) -> bool {
        let revision = self.controller.revision.load(Ordering::Relaxed);
        if revision != self.revision {
            self.revision = revision;
            self.settings = self.controller.settings();
            self.sender = None;
            self.next_frame = None;
            let mut sampler = ZoneSampler::new(
                zones(&self.settings),
                self.settings.smoothing,
                self.settings.hdr,
                self.settings.bars,
                self.settings.saturation,
                0.015,
            );
            sampler.set_gamma(self.settings.gamma);
            sampler.set_black_frame_timing(0, 0);
            self.sampler = Some(sampler);
        }
        if !hardware
            || !self.settings.enabled
            || self.controller.test_generation.load(Ordering::Relaxed) % 2 == 1
        {
            return false;
        }
        if !self.controller.ready() {
            self.sender = None;
            return false;
        }
        if !frame_due(
            &mut self.next_frame,
            Instant::now(),
            Duration::from_secs_f64(1.0 / f64::from(self.settings.fps)),
        ) {
            return false;
        }
        if self.sender.is_none() {
            match Sender::new(&self.settings.host) {
                Ok(sender) => {
                    self.sender = Some(sender);
                }
                Err(error) => {
                    self.sender = None;
                    *self.controller.error.write().unwrap() = Some(error.to_string());
                    return false;
                }
            }
        }
        let (Some(sampler), Some(sender)) = (&mut self.sampler, &mut self.sender) else {
            return false;
        };
        let colors = sampler
            .sample_frame(frame.data, frame.width, frame.height, frame.is_bgra)
            .0
            .into_iter()
            .map(|(_, c)| c.scale(self.settings.brightness))
            .collect();
        match sender.send(&arrange(colors, &self.settings)) {
            Ok(()) => {
                self.controller.frames.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(error) => {
                *self.controller.error.write().unwrap() = Some(error.to_string());
                self.sender = None;
                false
            }
        }
    }
    pub fn pause(&mut self) {
        self.sender = None;
        self.next_frame = None;
        self.controller.cancel_test();
        if let Some(s) = &mut self.sampler {
            s.reset_black_frame();
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestRequest {
    pub pattern: String,
}
pub async fn test(controller: Arc<Controller>, pattern: String) -> Result<()> {
    if !["red", "green", "blue", "white", "sides", "off"].contains(&pattern.as_str()) {
        bail!("Unbekanntes Testmuster");
    }
    let settings = controller.settings();
    let copy = settings.clone();
    tokio::task::spawn_blocking(move || check(&copy)).await??;
    let previous = controller
        .test_generation
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
            Some(if v % 2 == 0 { v + 1 } else { v + 2 })
        })
        .unwrap();
    let generation = if previous % 2 == 0 {
        previous + 1
    } else {
        previous + 2
    };
    tokio::spawn(async move {
        let result = async {
            let mut sender = Sender::new(&settings.host)?;
            let palette = [
                RgbColor::new(255, 0, 0),
                RgbColor::new(0, 255, 0),
                RgbColor::new(0, 0, 255),
                RgbColor::new(255, 180, 0),
            ];
            let mut colors = vec![];
            for (side, count) in settings.sides.iter().enumerate() {
                let c = match pattern.as_str() {
                    "red" => palette[0],
                    "green" => palette[1],
                    "blue" => palette[2],
                    "white" => RgbColor::new(255, 255, 255),
                    "off" => RgbColor::new(0, 0, 0),
                    _ => palette[side],
                };
                colors.extend(std::iter::repeat_n(
                    c.scale(settings.brightness.min(0.5)),
                    usize::from(*count),
                ));
            }
            let colors = arrange(colors, &settings);
            for _ in 0..100 {
                if controller.test_generation.load(Ordering::Relaxed) != generation {
                    return Ok::<(), anyhow::Error>(());
                }
                sender.send(&colors)?;
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Ok(())
        }
        .await;
        if let Err(e) = result {
            *controller.error.write().unwrap() = Some(e.to_string());
        }
        let _ = controller.test_generation.compare_exchange(
            generation,
            generation + 1,
            Ordering::Relaxed,
            Ordering::Relaxed,
        );
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_asymmetric_sides_clockwise_and_rotates_wiring() {
        let settings = Settings {
            sides: [2, 1, 2, 1],
            offset: 2,
            ..Settings::default()
        };
        let z = zones(&settings);
        assert_eq!(z.len(), 6);
        assert_eq!((z[0].x_min, z[0].x_max), (0.0, 0.5));
        assert_eq!(z[3].x_min, 0.5);
        assert_eq!(z[5].y_min, 0.0);
        let colors = (0..6).map(|v| RgbColor::new(v, 0, 0)).collect();
        assert_eq!(
            arrange(colors, &settings)
                .iter()
                .map(|c| c.r)
                .collect::<Vec<_>>(),
            [2, 3, 4, 5, 0, 1]
        );
    }
    #[test]
    fn rejects_missing_target_and_invalid_limits() {
        let mut s = Settings {
            enabled: true,
            ..Settings::default()
        };
        assert!(s.validate().is_err());
        s.enabled = false;
        s.brightness = f32::NAN;
        assert!(s.validate().is_err());
    }

    #[test]
    fn twenty_five_fps_does_not_quantize_to_twenty_on_sixty_fps_capture() {
        let start = Instant::now();
        let mut next = None;
        let mut sent = 0;
        for i in 0..600 {
            if frame_due(
                &mut next,
                start + Duration::from_nanos(i * 1_000_000_000 / 60),
                Duration::from_millis(40),
            ) {
                sent += 1;
            }
        }
        assert_eq!(sent, 250);
        let now = start + Duration::from_secs(30);
        assert!(frame_due(&mut next, now, Duration::from_millis(40)));
        assert!(!frame_due(&mut next, now, Duration::from_millis(40)));
    }

    #[test]
    fn refuses_whole_controller_and_wrong_segment_output() {
        use serde_json::json;
        let settings = Settings {
            sides: [50, 25, 50, 25],
            ..Settings::default()
        };
        let state =
            json!({"mainseg":1,"seg":[{"id":0,"len":1},{"id":1,"len":150,"grp":1,"spc":0}]});
        assert!(check_documents(&settings, &json!({"if":{"live":{"mso":false}}}), &state).is_err());
        let cfg = json!({"if":{"live":{"mso":true}}});
        assert!(check_documents(&settings, &cfg, &state).is_ok());
        let mut wrong = state.clone();
        wrong["mainseg"] = json!(0);
        assert!(check_documents(&settings, &cfg, &wrong).is_err());
        wrong = state.clone();
        wrong["seg"][1]["len"] = json!(149);
        assert!(check_documents(&settings, &cfg, &wrong).is_err());
    }

    #[test]
    fn corner_and_reverse_preserve_first_pixel() {
        let settings = Settings {
            sides: [2, 1, 2, 1],
            corner: 2,
            reversed: true,
            ..Settings::default()
        };
        let colors = (0..6).map(|v| RgbColor::new(v, 0, 0)).collect();
        assert_eq!(
            arrange(colors, &settings)
                .iter()
                .map(|c| c.r)
                .collect::<Vec<_>>(),
            [3, 2, 1, 0, 5, 4]
        );
    }
    #[test]
    fn ddp_splits_large_frames_and_sets_final_push_only() {
        let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
        receiver
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        socket.connect(receiver.local_addr().unwrap()).unwrap();
        let mut sender = Sender {
            socket,
            sequence: 15,
        };
        sender.send(&vec![RgbColor::new(1, 2, 3); 500]).unwrap();
        let mut packet = [0u8; 1500];
        let n = receiver.recv(&mut packet).unwrap();
        assert_eq!(n, 1450);
        assert_eq!(&packet[..4], &[0x40, 1, 0x0b, 1]);
        let n = receiver.recv(&mut packet).unwrap();
        assert_eq!(n, 70);
        assert_eq!(packet[0], 0x41);
        assert_eq!(u32::from_be_bytes(packet[4..8].try_into().unwrap()), 1440);
    }
}
