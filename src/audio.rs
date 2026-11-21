//! Where sound can go: the sound server's outputs (from `pactl`, which also
//! says which ports have something plugged in) and paired Bluetooth audio
//! devices (from BlueZ: battery level, and the ones that are switched off).
//! Everything here blocks; call it from a worker thread.

use std::collections::HashMap;

use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Laptop,
    Speakers,
    Headphones,
    Tv,
    Network,
}

impl Kind {
    pub fn icon(self) -> &'static str {
        match self {
            Kind::Laptop => "laptop",
            Kind::Speakers => "speaker",
            Kind::Headphones => "headphones",
            Kind::Tv => "tv",
            Kind::Network => "globe",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Output {
    /// The sink's `node.name`; empty for a Bluetooth device that's off.
    pub node: String,
    pub name: String,
    /// "Built-in · Stereo", "Bluetooth · 90% battery"…
    pub detail: String,
    pub kind: Kind,
    /// The system's default output (where Raag plays unless told).
    pub default: bool,
    /// BlueZ object path of a paired device that isn't connected.
    pub connect: Option<String>,
}

/// Every output worth offering, the default first among equals.
pub fn outputs() -> Vec<Output> {
    let bt = bluetooth();
    let mut out = sinks(&bt).or_else(|| pipewire(&bt)).unwrap_or_default();
    // Paired Bluetooth audio that's switched off: offer to connect it.
    for d in bt.values().filter(|d| !d.connected) {
        out.push(Output {
            node: String::new(),
            name: d.name.clone(),
            detail: "Bluetooth · Not connected".into(),
            kind: d.kind,
            default: false,
            connect: Some(d.path.clone()),
        });
    }
    out
}

struct Bt {
    path: String,
    name: String,
    connected: bool,
    battery: Option<u8>,
    kind: Kind,
}

/// The sound server's outputs, through `pactl` (PulseAudio's tool, which
/// PipeWire answers too): it works inside the Flatpak's sandbox with the
/// sound permission alone, and says which ports have something plugged in.
fn sinks(bt: &HashMap<String, Bt>) -> Option<Vec<Output>> {
    let pactl = |args: &[&str]| {
        std::process::Command::new("pactl")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| o.stdout)
    };
    let default = pactl(&["get-default-sink"])
        .map(|o| String::from_utf8_lossy(&o).trim().to_string())
        .unwrap_or_default();
    let list: Vec<Value> =
        serde_json::from_slice(&pactl(&["-f", "json", "list", "sinks"])?).ok()?;
    Some(describe_sinks(&list, &default, bt, laptop()))
}

/// The same from PipeWire's own `pw-dump`, where `pactl` isn't installed
/// (outside the Flatpak; its runtime has both).
fn pipewire(bt: &HashMap<String, Bt>) -> Option<Vec<Output>> {
    let raw = std::process::Command::new("pw-dump")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let objs: Vec<Value> = serde_json::from_slice(&raw.stdout).ok()?;
    let props = |o: &Value| o.pointer("/info/props").cloned().unwrap_or(Value::Null);
    let s = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let n = |p: &Value, k: &str| {
        p.get(k)
            .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok()))
    };

    let default = objs
        .iter()
        // Metadata keeps its properties at the top level, not under "info".
        .filter(|o| {
            o.get("type").and_then(Value::as_str) == Some("PipeWire:Interface:Metadata")
                && s(o.get("props").unwrap_or(&Value::Null), "metadata.name") == "default"
        })
        .flat_map(|o| {
            o.get("metadata")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        })
        .find(|m| m.get("key").and_then(Value::as_str) == Some("default.audio.sink"))
        .and_then(|m| {
            m.pointer("/value/name")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();

    // Device id → (props, output routes as (devices, available)).
    type Routes = Vec<(Vec<i64>, String)>;
    let mut devices: HashMap<i64, (Value, Routes)> = HashMap::new();
    for o in objs
        .iter()
        .filter(|o| o.get("type").and_then(Value::as_str) == Some("PipeWire:Interface:Device"))
    {
        let Some(id) = o.get("id").and_then(Value::as_i64) else {
            continue;
        };
        let routes = o
            .pointer("/info/params/EnumRoute")
            .and_then(Value::as_array)
            .map(|rs| {
                rs.iter()
                    .filter(|r| r.get("direction").and_then(Value::as_str) == Some("Output"))
                    .map(|r| {
                        let devs = r
                            .get("devices")
                            .and_then(Value::as_array)
                            .map(|d| d.iter().filter_map(Value::as_i64).collect())
                            .unwrap_or_default();
                        (
                            devs,
                            r.get("available")
                                .and_then(Value::as_str)
                                .unwrap_or("unknown")
                                .to_string(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        devices.insert(id, (props(o), routes));
    }

    let laptop = laptop();
    let mut out = Vec::new();
    for o in objs
        .iter()
        .filter(|o| o.get("type").and_then(Value::as_str) == Some("PipeWire:Interface:Node"))
    {
        let p = props(o);
        if s(&p, "media.class") != "Audio/Sink" {
            continue;
        }
        let node = s(&p, "node.name");
        let dev = n(&p, "device.id").and_then(|id| devices.get(&id));
        let profile_dev = n(&p, "card.profile.device");
        // A port with nothing plugged in (HDMI without a screen, an empty
        // headphone jack) isn't somewhere you can play.
        if let (Some((_, routes)), Some(pd)) = (dev, profile_dev)
            && routes
                .iter()
                .any(|(devs, avail)| devs.contains(&pd) && avail == "no")
            && node != default
        {
            continue;
        }
        let dprops = dev.map(|d| d.0.clone()).unwrap_or(Value::Null);
        let api = s(&p, "device.api");
        let nick = s(&p, "node.nick");
        let desc = s(&p, "node.description");
        let lname = format!("{node} {nick} {desc}").to_lowercase();
        let channels = n(&p, "audio.channels").unwrap_or(2);
        let layout = match channels {
            1 => "Mono",
            2 => "Stereo",
            _ => "Surround",
        };
        let (name, kind, detail) = if api == "bluez5" {
            let addr = s(&p, "api.bluez5.address");
            let b = bt.get(&addr);
            let kind = b.map(|b| b.kind).unwrap_or(Kind::Headphones);
            let detail = match b.and_then(|b| b.battery) {
                Some(pct) => format!("Bluetooth · {pct}% battery"),
                None => "Bluetooth".into(),
            };
            (desc.clone(), kind, detail)
        } else if lname.contains("hdmi")
            || lname.contains("displayport")
            || s(&dprops, "device.icon_name") == "video-display"
        {
            let num = nick
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<String>();
            (
                format!("HDMI / DisplayPort {num}").trim().to_string(),
                Kind::Tv,
                format!("HDMI · {layout}"),
            )
        } else if lname.contains("headphone") {
            (
                "Headphones".into(),
                Kind::Headphones,
                format!("Wired · {layout}"),
            )
        } else if api == "alsa"
            && (s(&dprops, "device.bus") == "pci" || nick.eq_ignore_ascii_case("speaker"))
        {
            (
                if laptop {
                    "Laptop Speakers"
                } else {
                    "Speakers"
                }
                .into(),
                if laptop { Kind::Laptop } else { Kind::Speakers },
                format!("Built-in · {layout}"),
            )
        } else if s(&dprops, "device.bus") == "usb" {
            let kind = if lname.contains("headset") {
                Kind::Headphones
            } else {
                Kind::Speakers
            };
            (desc.clone(), kind, format!("USB · {layout}"))
        } else if ["raop", "tunnel", "snapcast", "airplay", "zeroconf"]
            .iter()
            .any(|w| lname.contains(w) || api.contains(w))
        {
            (desc.clone(), Kind::Network, "Network".into())
        } else {
            (
                if desc.is_empty() {
                    node.clone()
                } else {
                    desc.clone()
                },
                Kind::Speakers,
                layout.into(),
            )
        };
        out.push(Output {
            default: node == default,
            node,
            name,
            detail,
            kind,
            connect: None,
        });
    }
    Some(out)
}

/// Whether this computer runs on a battery (its speakers are a laptop's).
fn laptop() -> bool {
    std::fs::read_dir("/sys/class/power_supply").is_ok_and(|d| {
        d.flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("BAT"))
    })
}

/// `pactl -f json list sinks` as outputs worth offering.
fn describe_sinks(
    list: &[Value],
    default: &str,
    bt: &HashMap<String, Bt>,
    laptop: bool,
) -> Vec<Output> {
    let s = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let n = |p: &Value, k: &str| {
        p.get(k)
            .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok()))
    };
    let mut out = Vec::new();
    for sink in list {
        let p = sink.get("properties").cloned().unwrap_or(Value::Null);
        let node = s(sink, "name");
        // A port with nothing plugged in (HDMI without a screen, an empty
        // headphone jack) isn't somewhere you can play.
        let active = s(sink, "active_port");
        let unplugged = sink
            .get("ports")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|port| s(port, "name") == active)
            .is_some_and(|port| s(port, "availability") == "not available");
        if unplugged && node != default {
            continue;
        }
        // Device properties come with the sink's own.
        let dprops = &p;
        let api = s(&p, "device.api");
        let nick = s(&p, "node.nick");
        let desc = match s(sink, "description") {
            d if d.is_empty() => s(&p, "node.description"),
            d => d,
        };
        let lname = format!("{node} {nick} {desc}").to_lowercase();
        let channels = n(&p, "audio.channels").unwrap_or(2);
        let layout = match channels {
            1 => "Mono",
            2 => "Stereo",
            _ => "Surround",
        };
        let (name, kind, detail) = if api == "bluez5" {
            let addr = s(&p, "api.bluez5.address");
            let b = bt.get(&addr);
            let kind = b.map(|b| b.kind).unwrap_or(Kind::Headphones);
            let detail = match b.and_then(|b| b.battery) {
                Some(pct) => format!("Bluetooth · {pct}% battery"),
                None => "Bluetooth".into(),
            };
            (desc.clone(), kind, detail)
        } else if lname.contains("hdmi")
            || lname.contains("displayport")
            || s(dprops, "device.icon_name") == "video-display"
        {
            let num = nick
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<String>();
            (
                format!("HDMI / DisplayPort {num}").trim().to_string(),
                Kind::Tv,
                format!("HDMI · {layout}"),
            )
        } else if lname.contains("headphone") {
            (
                "Headphones".into(),
                Kind::Headphones,
                format!("Wired · {layout}"),
            )
        } else if api == "alsa"
            && (s(dprops, "device.bus") == "pci" || nick.eq_ignore_ascii_case("speaker"))
        {
            (
                if laptop {
                    "Laptop Speakers"
                } else {
                    "Speakers"
                }
                .into(),
                if laptop { Kind::Laptop } else { Kind::Speakers },
                format!("Built-in · {layout}"),
            )
        } else if s(dprops, "device.bus") == "usb" {
            let kind = if lname.contains("headset") {
                Kind::Headphones
            } else {
                Kind::Speakers
            };
            (desc.clone(), kind, format!("USB · {layout}"))
        } else if ["raop", "tunnel", "snapcast", "airplay", "zeroconf"]
            .iter()
            .any(|w| lname.contains(w) || api.contains(w))
        {
            (desc.clone(), Kind::Network, "Network".into())
        } else {
            (
                if desc.is_empty() {
                    node.clone()
                } else {
                    desc.clone()
                },
                Kind::Speakers,
                layout.into(),
            )
        };
        out.push(Output {
            default: node == default,
            node,
            name,
            detail,
            kind,
            connect: None,
        });
    }
    out
}

/// Paired Bluetooth audio devices, by address.
fn bluetooth() -> HashMap<String, Bt> {
    let Ok(bus) = gtk::gio::bus_get_sync(gtk::gio::BusType::System, gtk::gio::Cancellable::NONE)
    else {
        return HashMap::new();
    };
    let reply = bus.call_sync(
        Some("org.bluez"),
        "/",
        "org.freedesktop.DBus.ObjectManager",
        "GetManagedObjects",
        None,
        None,
        gtk::gio::DBusCallFlags::NONE,
        1500,
        gtk::gio::Cancellable::NONE,
    );
    let Ok(reply) = reply else {
        return HashMap::new();
    };
    // a{oa{sa{sv}}}
    let mut out = HashMap::new();
    let objects = reply.child_value(0);
    for i in 0..objects.n_children() {
        let entry = objects.child_value(i);
        let path: String = entry.child_value(0).get::<String>().unwrap_or_default();
        let ifaces = entry.child_value(1);
        let mut dev: Option<gtk::glib::VariantDict> = None;
        let mut battery = None;
        for j in 0..ifaces.n_children() {
            let iface = ifaces.child_value(j);
            let name: String = iface.child_value(0).get().unwrap_or_default();
            let dict = gtk::glib::VariantDict::new(Some(&iface.child_value(1)));
            match name.as_str() {
                "org.bluez.Device1" => dev = Some(dict),
                "org.bluez.Battery1" => battery = dict.lookup::<u8>("Percentage").ok().flatten(),
                _ => {}
            }
        }
        let Some(d) = dev else { continue };
        let uuids: Vec<String> = d.lookup("UUIDs").ok().flatten().unwrap_or_default();
        // A2DP sink, headset or hands-free: something that plays sound.
        let audio = uuids.iter().any(|u| {
            ["0000110b", "00001108", "0000111e", "0000110d"]
                .iter()
                .any(|p| u.starts_with(p))
        });
        let paired = d.lookup::<bool>("Paired").ok().flatten().unwrap_or(false);
        if !audio || !paired {
            continue;
        }
        let icon: String = d.lookup("Icon").ok().flatten().unwrap_or_default();
        let kind = if icon.contains("headset") || icon.contains("headphone") {
            Kind::Headphones
        } else {
            Kind::Speakers
        };
        let addr: String = d.lookup("Address").ok().flatten().unwrap_or_default();
        out.insert(
            addr,
            Bt {
                path,
                name: d
                    .lookup::<String>("Alias")
                    .ok()
                    .flatten()
                    .unwrap_or_default(),
                connected: d
                    .lookup::<bool>("Connected")
                    .ok()
                    .flatten()
                    .unwrap_or(false),
                battery,
                kind,
            },
        );
    }
    out
}

/// Ask BlueZ to connect a paired device (it then shows up as an output).
pub fn connect(path: &str) -> Result<(), String> {
    let bus = gtk::gio::bus_get_sync(gtk::gio::BusType::System, gtk::gio::Cancellable::NONE)
        .map_err(|e| e.to_string())?;
    bus.call_sync(
        Some("org.bluez"),
        path,
        "org.bluez.Device1",
        "Connect",
        None,
        None,
        gtk::gio::DBusCallFlags::NONE,
        20_000,
        gtk::gio::Cancellable::NONE,
    )
    .map(|_| ())
    .map_err(|e| e.message().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `pactl -f json list sinks` says on a laptop with three empty
    /// HDMI ports, its speakers, and Bluetooth headphones.
    #[test]
    fn sinks_from_pactl() {
        let sink = |name: &str, desc: &str, nick: &str, port: &str, avail: &str, extra: Value| {
            let mut props = serde_json::json!({
                "node.nick": nick, "device.api": "alsa", "device.bus": "pci",
                "audio.channels": "2"
            });
            if let (Some(p), Some(e)) = (props.as_object_mut(), extra.as_object()) {
                p.extend(e.clone());
            }
            serde_json::json!({
                "name": name, "description": desc, "active_port": port,
                "ports": [{"name": port, "availability": avail}],
                "properties": props
            })
        };
        let list = vec![
            sink(
                "alsa.HDMI3",
                "cAVS HDMI / DisplayPort 3 Output",
                "HDMI 3",
                "[Out] HDMI3",
                "not available",
                serde_json::json!({"device.icon_name": "video-display"}),
            ),
            sink(
                "alsa.Speaker",
                "cAVS Speaker",
                "Speaker",
                "[Out] Speaker",
                "availability unknown",
                serde_json::json!({}),
            ),
            sink(
                "bluez_output.AA_BB",
                "Headphones",
                "Headphones",
                "headset-output",
                "availability unknown",
                serde_json::json!({"device.api": "bluez5", "api.bluez5.address": "AA:BB"}),
            ),
        ];
        let mut bt = HashMap::new();
        bt.insert(
            "AA:BB".to_string(),
            Bt {
                path: "/org/bluez/hci0/dev_AA_BB".into(),
                name: "Headphones".into(),
                connected: true,
                battery: Some(80),
                kind: Kind::Headphones,
            },
        );
        let out = describe_sinks(&list, "alsa.Speaker", &bt, true);
        let names: Vec<(&str, &str, bool)> = out
            .iter()
            .map(|o| (o.name.as_str(), o.detail.as_str(), o.default))
            .collect();
        assert_eq!(
            names,
            [
                ("Laptop Speakers", "Built-in · Stereo", true),
                ("Headphones", "Bluetooth · 80% battery", false),
            ]
        );
        // An empty HDMI port still shows if it's the default.
        let out = describe_sinks(&list, "alsa.HDMI3", &bt, true);
        assert_eq!(out[0].name, "HDMI / DisplayPort 3");
    }

    /// Prints what this machine offers (reads the sound server and BlueZ).
    #[test]
    #[ignore]
    fn list_outputs() {
        for o in super::outputs() {
            eprintln!(
                "{:<28} {:<32} {:?} default={} connect={:?} node={}",
                o.name, o.detail, o.kind, o.default, o.connect, o.node
            );
        }
    }
}
