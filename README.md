# LG Ambilight für webOS und WLED

LG Ambilight passt die Farben eines WLED-Streifens an das Fernsehbild an. Die App läuft direkt auf dem LG-Fernseher und unterstützt **Satellitenfernsehen über den eingebauten Tuner (Live-TV)** sowie HDMI-Quellen wie Apple TV. Der Dienst startet mit webOS und überträgt die Farben per DDP an WLED.

## Live-TV über Satellit

Wähle am LG **Live TV** und schalte auf einen Sat-Sender. Die App erkennt den internen Tuner automatisch. Beim Wechsel zu LG Home oder einer anderen internen App pausiert die Bildauswertung. Wenn du zu Live-TV oder HDMI zurückkehrst, läuft sie wieder an. Wenn du Ambilight von Hand stoppst, startest du es auch von Hand wieder.

Im Praxistest mit dem internen Sat-Tuner empfing WLED rund 30 Farbaktualisierungen pro Sekunde. Die Bildaufnahme hängt von Modell, Firmware und Sender ab.

## Einstellungen

Die App bietet getrennte LED-Zahlen für alle vier Bildschirmkanten, Startposition, Laufrichtung und Pixelversatz. Helligkeit, Sättigung, Gamma, Glättung und Bilder pro Sekunde sind einstellbar. Mit Testmustern lässt sich die Zuordnung vor dem ersten Einsatz prüfen. Optional stellt MQTT einen Ambilight-Schalter in Home Assistant bereit.

## Voraussetzungen

- LG-Fernseher mit kompatibler webOS-Firmware, bestehendem Root-Zugriff, funktionierendem SSH und verfügbarem Python 3 auf dem Fernseher.
- Sat-Empfang über den eingebauten Tuner oder eine HDMI-Quelle.
- WLED-Controller und adressierbarer LED-Streifen. Fernseher und WLED müssen sich im lokalen Netz erreichen können. DDP nutzt UDP-Port 4048.
- Zum Bauen und Installieren sind SSH, Make, `uv` und `ares-rs-package` nötig. Der ARMv7-Build verwendet entweder die native webOS-Toolchain auf macOS oder Docker. Die Einrichtung steht in der [Build- und Betriebsdokumentation](docs/operations.md).

## Installation

1. Klone dieses Repository und wechsle in das Projektverzeichnis. Prüfe, ob die SSH-Anmeldung als Root funktioniert. Setze dazu unten die Adresse deines Fernsehers ein.

   ```sh
   TV_IP=192.0.2.10
   ssh "root@$TV_IP" true
   ```

2. Richte auf macOS die native Toolchain ein und baue den Dienst. Wenn du bereits mit Docker arbeitest, verwende stattdessen `make build-docker`.

   ```sh
   make native-setup
   make build
   ```

3. Installiere den frisch gebauten Dienst und die TV-App. Das Skript prüft den übertragenen Build, installiert die App und richtet den Autostart ein. Ein vorhandener Dienst mit derselben App-ID wird aktualisiert. Sichere bei einem Wechsel von LG Hue Sync vorher dessen Einstellungen.

   ```sh
   bash scripts/deploy.sh "$TV_IP" 22 --reuse
   make status "TV_IP=$TV_IP"
   curl "http://$TV_IP:8088/api/status"
   ```

4. Richte den TV-Streifen in WLED als eigenes Segment mit Gruppierung 1 und Abstand 0 ein. Wähle es als Hauptsegment und aktiviere unter **Realtime** die Option **Use main segment only**. Das ist besonders wichtig, wenn weitere Leuchten am selben WLED-Controller hängen.
5. Öffne **LG Ambilight** auf dem Fernseher oder rufe `http://<TV-IP>:8088/` im Browser auf. Trage WLED-Adresse, Segmentnummer und LED-Zahl pro Kante ein. Die Summe muss der Länge des WLED-Segments entsprechen. Prüfe die Ausrichtung mit einem Testmuster und starte Ambilight mit einem laufenden Sat-Sender oder einer aktiven HDMI-Quelle.
6. Öffne `http://<WLED-IP>/json/info`. Bei laufender Übertragung steht dort `"live": true` und `"lm": "DDP"`. Unter `http://<TV-IP>:8088/api/wled` kannst du prüfen, ob der Zähler `frames` bei erneutem Aufruf steigt.

Die Weboberfläche hat keine eigene Anmeldung. Betreibe Port 8088 ausschließlich in einem vertrauenswürdigen lokalen Netz.

## Home Assistant und Standby

Aktiviere MQTT in der App, um Ambilight über Home Assistant ein- und auszuschalten. Eine eigene Home-Assistant-Automation kann den TV-Streifen im Standby als warmweiße Beleuchtung nutzen. Bei einem geteilten Controller müssen dafür Segmentzuordnung und Verhalten des Hauptschalters zur eigenen Verkabelung passen. Die getrennte Schaltung von zweipoligen Schrankleuchten hängt von der Hardware ab.

Die [Beispielautomation](integrations/home-assistant/standby.example.json) zeigt das für einen gemeinsamen WLED-Controller. Passe die Entitäts-IDs und den Namen des Boot-Presets an und lege den Helligkeitshelfer `input_number.tv_streifen_warmweiss_helligkeit` mit einem Bereich von 0 bis 100 und einem Startwert von 15 Prozent an. Das Beispiel setzt ein RGBW-TV-Segment voraus und schaltet den gemeinsamen WLED-Hauptschalter aus, wenn TV und Schrankbeleuchtung aus sind.

## Deinstallation

```sh
bash scripts/uninstall.sh "$TV_IP" 22
```

Das Skript entfernt den Dienst und sichert standardmäßig die vorhandenen Konfigurationsdateien auf dem Fernseher.

## Herkunft und Lizenz

Die Bildaufnahme und der webOS-Dienst basieren auf [LG Hue Sync 1.5.1 von adeze](https://github.com/adeze/lg-hue-sync/tree/b7b85c8). Diese Variante ergänzt die Unterstützung für den internen TV-Tuner, den WLED-Ausgang und eine deutschsprachige Oberfläche. Der ursprüngliche Copyright-Hinweis steht in der [MIT-Lizenz](LICENSE).
