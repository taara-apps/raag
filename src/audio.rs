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
    Some(describe(from_pactl(&list), &default, bt, laptop()))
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
    let (sinks, default) = from_pw_dump(&objs);
    Some(describe(sinks, &default, bt, laptop()))
}

/// The outputs in what `pw-dump` says, and the default one's name.
fn from_pw_dump(objs: &[Value]) -> (Vec<Sink>, String) {
    let props = |o: &Value| o.pointer("/info/props").cloned().unwrap_or(Value::Null);
    let default = objs
        .iter()
        // Metadata keeps its properties at the top level, not under "info".
        .filter(|o| {
            o.get("type").and_then(Value::as_str) == Some("PipeWire:Interface:Metadata")
                && text(o.get("props").unwrap_or(&Value::Null), "metadata.name") == "default"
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

    let sinks = objs
        .iter()
        .filter(|o| o.get("type").and_then(Value::as_str) == Some("PipeWire:Interface:Node"))
        .map(|o| (o, props(o)))
        .filter(|(_, p)| text(p, "media.class") == "Audio/Sink")
        .map(|(_, p)| {
            let device = number(&p, "device.id").and_then(|id| devices.get(&id));
            let port = number(&p, "card.profile.device");
            let unplugged = device.zip(port).is_some_and(|((_, routes), port)| {
                routes
                    .iter()
                    .any(|(ports, available)| ports.contains(&port) && available == "no")
            });
            let of_device = |k| device.map(|(d, _)| text(d, k)).unwrap_or_default();
            Sink {
                node: text(&p, "node.name"),
                nick: text(&p, "node.nick"),
                description: text(&p, "node.description"),
                api: text(&p, "device.api"),
                bus: of_device("device.bus"),
                icon: of_device("device.icon_name"),
                bluetooth: text(&p, "api.bluez5.address"),
                channels: number(&p, "audio.channels"),
                unplugged,
            }
        })
        .collect();
    (sinks, default)
}

/// Whether this computer runs on a battery (its speakers are a laptop's).
fn laptop() -> bool {
    std::fs::read_dir("/sys/class/power_supply").is_ok_and(|d| {
        d.flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with("BAT"))
    })
}

/// An output as the sound server tells it, whichever tool was asked.
#[derive(Default, Debug, Clone, PartialEq)]
struct Sink {
    node: String,
    nick: String,
    description: String,
    /// "alsa", "bluez5"…
    api: String,
    /// "pci", "usb"…
    bus: String,
    icon: String,
    /// The Bluetooth address, if it's one of those.
    bluetooth: String,
    channels: Option<i64>,
    /// Nothing is plugged in (HDMI without a screen, an empty headphone
    /// jack).
    unplugged: bool,
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

/// A number, also when it's written as text.
fn number(v: &Value, key: &str) -> Option<i64> {
    v.get(key)
        .and_then(|v| v.as_i64().or_else(|| v.as_str()?.parse().ok()))
}

/// The outputs in what `pactl -f json list sinks` says.
fn from_pactl(list: &[Value]) -> Vec<Sink> {
    let read = |sink: &Value| {
        // Device properties come with the sink's own.
        let p = sink.get("properties").unwrap_or(&Value::Null);
        let active = text(sink, "active_port");
        let unplugged = sink
            .get("ports")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|port| text(port, "name") == active)
            .is_some_and(|port| text(port, "availability") == "not available");
        Sink {
            node: text(sink, "name"),
            nick: text(p, "node.nick"),
            description: match text(sink, "description") {
                d if d.is_empty() => text(p, "node.description"),
                d => d,
            },
            api: text(p, "device.api"),
            bus: text(p, "device.bus"),
            icon: text(p, "device.icon_name"),
            bluetooth: text(p, "api.bluez5.address"),
            channels: number(p, "audio.channels"),
            unplugged,
        }
    };
    list.iter().map(read).collect()
}

/// The outputs worth offering, named the way people call them.
fn describe(
    sinks: Vec<Sink>,
    default: &str,
    bt: &HashMap<String, Bt>,
    laptop: bool,
) -> Vec<Output> {
    let mut out = Vec::new();
    for sink in sinks {
        // Nowhere to play, unless it's what the system plays on anyway.
        if sink.unplugged && sink.node != default {
            continue;
        }
        let lname = format!("{} {} {}", sink.node, sink.nick, sink.description).to_lowercase();
        let layout = match sink.channels.unwrap_or(2) {
            1 => "Mono",
            2 => "Stereo",
            _ => "Surround",
        };
        let (name, kind, detail) = if sink.api == "bluez5" {
            let b = bt.get(&sink.bluetooth);
            let kind = b.map(|b| b.kind).unwrap_or(Kind::Headphones);
            let detail = match b.and_then(|b| b.battery) {
                Some(pct) => format!("Bluetooth · {pct}% battery"),
                None => "Bluetooth".into(),
            };
            (sink.description.clone(), kind, detail)
        } else if lname.contains("hdmi")
            || lname.contains("displayport")
            || sink.icon == "video-display"
        {
            let num = sink
                .nick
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
        } else if sink.api == "alsa"
            && (sink.bus == "pci" || sink.nick.eq_ignore_ascii_case("speaker"))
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
        } else if sink.bus == "usb" {
            let kind = if lname.contains("headset") {
                Kind::Headphones
            } else {
                Kind::Speakers
            };
            (sink.description.clone(), kind, format!("USB · {layout}"))
        } else if ["raop", "tunnel", "snapcast", "airplay", "zeroconf"]
            .iter()
            .any(|w| lname.contains(w) || sink.api.contains(w))
        {
            (sink.description.clone(), Kind::Network, "Network".into())
        } else {
            (
                if sink.description.is_empty() {
                    sink.node.clone()
                } else {
                    sink.description.clone()
                },
                Kind::Speakers,
                layout.into(),
            )
        };
        out.push(Output {
            default: sink.node == default,
            node: sink.node,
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
        let out = describe(from_pactl(&list), "alsa.Speaker", &bt, true);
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
        let out = describe(from_pactl(&list), "alsa.HDMI3", &bt, true);
        assert_eq!(out[0].name, "HDMI / DisplayPort 3");
    }

    /// One made-up machine, as each tool would tell it.
    fn machine(rng: &mut fastrand::Rng) -> (Vec<Value>, Vec<Value>, String) {
        fn one<'a>(rng: &mut fastrand::Rng, of: &[&'a str]) -> &'a str {
            of[rng.usize(..of.len())]
        }
        let (mut pactl, mut dump) = (vec![], vec![]);
        for i in 0..rng.i64(0..8) {
            let name = format!(
                "{}.{i}",
                one(rng, &["alsa_output", "bluez_output", "raop", "x"])
            );
            let nick = one(
                rng,
                &["", "HDMI 3", "Speaker", "Headphones", "USB Headset", "ਸਾਡੇ"],
            );
            let desc = one(
                rng,
                &["", "Living Room", "DisplayPort 2 Output", "Headphones"],
            );
            let api = one(rng, &["alsa", "bluez5", "airplay", ""]);
            let bus = one(rng, &["pci", "usb", ""]);
            let icon = one(rng, &["video-display", "audio-card-analog", ""]);
            let channels = rng.i64(1..=6);
            let unplugged = rng.bool();
            pactl.push(serde_json::json!({
                "name": name, "description": desc, "active_port": "out",
                "ports": [
                    {"name": "other", "availability": "not available"},
                    {"name": "out", "availability":
                        if unplugged { "not available" } else { "availability unknown" }},
                ],
                "properties": {
                    "node.nick": nick, "device.api": api, "device.bus": bus,
                    "device.icon_name": icon, "audio.channels": channels.to_string(),
                    "api.bluez5.address": "AA:BB",
                }
            }));
            dump.push(serde_json::json!({
                "id": 100 + i, "type": "PipeWire:Interface:Device",
                "info": {
                    "props": {"device.bus": bus, "device.icon_name": icon},
                    "params": {"EnumRoute": [
                        {"direction": "Input", "devices": [4], "available": "no"},
                        {"direction": "Output", "devices": [5], "available": "no"},
                        {"direction": "Output", "devices": [4],
                         "available": if unplugged { "no" } else { "unknown" }},
                    ]}
                }
            }));
            dump.push(serde_json::json!({
                "id": i, "type": "PipeWire:Interface:Node",
                "info": {"props": {
                    "media.class": "Audio/Sink", "node.name": name, "node.nick": nick,
                    "node.description": desc, "device.api": api, "device.id": 100 + i,
                    "card.profile.device": 4, "audio.channels": channels,
                    "api.bluez5.address": "AA:BB",
                }}
            }));
        }
        // A microphone isn't an output.
        dump.push(serde_json::json!({
            "id": 50, "type": "PipeWire:Interface:Node",
            "info": {"props": {"media.class": "Audio/Source", "node.name": "mic"}}
        }));
        let default = pactl.first().map(|s| text(s, "name")).unwrap_or_default();
        dump.push(serde_json::json!({
            "id": 51, "type": "PipeWire:Interface:Metadata",
            "props": {"metadata.name": "default"},
            "metadata": [{"key": "default.audio.sink", "value": {"name": default}}]
        }));
        (pactl, dump, default)
    }

    /// Stress: thousands of machines, and both tools give the same list.
    #[test]
    fn pactl_and_pipewire_tell_the_same_story() {
        let mut rng = fastrand::Rng::with_seed(13);
        let mut shown = 0;
        for _ in 0..5_000 {
            let (pactl, dump, default) = machine(&mut rng);
            let a = from_pactl(&pactl);
            let (b, said) = from_pw_dump(&dump);
            assert_eq!((&a, &default), (&b, &said));
            let out = describe(a.clone(), &default, &HashMap::new(), true);
            // Only empty ports are left out, and never the default.
            let offered = a.iter().filter(|s| !s.unplugged || s.node == default);
            assert_eq!(out.len(), offered.count());
            assert_eq!(out.iter().filter(|o| o.default).count(), a.len().min(1));
            shown += out.len();
        }
        assert!(shown > 5_000);
    }

    #[test]
    fn outputs_have_the_names_people_use() {
        let called = |api: &str, bus: &str, node: &str, description: &str, channels| {
            let sink = Sink {
                node: node.into(),
                description: description.into(),
                api: api.into(),
                bus: bus.into(),
                channels,
                ..Default::default()
            };
            let o = describe(vec![sink], "", &HashMap::new(), false).remove(0);
            (o.name, o.detail, o.kind)
        };
        let is = |name: &str, detail: &str, kind| (name.to_string(), detail.to_string(), kind);
        assert_eq!(
            called("alsa", "pci", "a", "Built-in Audio", None),
            is("Speakers", "Built-in · Stereo", Kind::Speakers)
        );
        assert_eq!(
            called("alsa", "usb", "a", "Fancy Headset", Some(1)),
            is("Fancy Headset", "USB · Mono", Kind::Headphones)
        );
        assert_eq!(
            called("alsa", "pci", "a", "Wired Headphones", Some(2)),
            is("Headphones", "Wired · Stereo", Kind::Headphones)
        );
        assert_eq!(
            called("", "", "raop.kitchen", "Kitchen", Some(2)),
            is("Kitchen", "Network", Kind::Network)
        );
        assert_eq!(
            called("", "", "odd_sink", "", Some(6)),
            is("odd_sink", "Surround", Kind::Speakers)
        );
    }

    #[test]
    fn odd_answers_dont_upset_anything() {
        let odd = serde_json::json!([
            null, 3, "sink", [], {}, {"properties": 7, "ports": "none"},
            {"id": "x", "type": "PipeWire:Interface:Device"},
            {"id": 1, "type": "PipeWire:Interface:Device",
             "info": {"params": {"EnumRoute": [null, {"direction": "Output", "devices": 4}]}}},
            {"type": "PipeWire:Interface:Node",
             "info": {"props": {"media.class": "Audio/Sink", "device.id": 1}}},
            {"type": "PipeWire:Interface:Metadata", "props": null, "metadata": {}},
        ]);
        let odd = odd.as_array().unwrap();
        assert_eq!(from_pactl(odd).len(), odd.len());
        assert_eq!(from_pw_dump(odd).0.len(), 1);
        describe(from_pactl(odd), "", &HashMap::new(), true);
        assert_eq!(from_pw_dump(&[]), (vec![], String::new()));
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
