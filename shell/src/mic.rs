//! The studio mic: the microphone cleaned before apps hear it. A PipeWire
//! filter-chain in its own `pipewire -c` process (no audio runs in the
//! shell), made a WirePlumber smart filter: apps still record from the
//! microphone as before and WirePlumber links them through it. Its graph is
//! always the same; a tier only sets its controls, so changing one does not
//! cut the sound.
//!
//! high-pass → DeepFilterNet → expander → EQ → compressor → de-esser →
//! limiter. The LSP controls are linear gains where they are levels, as the
//! plugins' own `.ttl` say: -20 dB is 0.1.

use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

/// The filter's own source, what others hear; and its capture stream.
pub const NODE: &str = "jelly-mic";
const INPUT: &str = "jelly-mic-in";
/// As `wpctl status` lists it, to keep it out of "Listen with".
pub const DESCRIPTION: &str = "Jelly studio mic";

const DFN: &str = "/usr/lib/ladspa/libdeep_filter_ladspa.so";
const LSP: &str = "/usr/lib/lv2/lsp-plugins.lv2";
const LSP_URI: &str = "http://lsp-plug.in/plugins/lv2/";
/// What has the plugins, for the note when they are missing.
pub const PACKAGES: &str = "deepfilternet-ladspa and lsp-plugins-lv2";

/// How much it does to the microphone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tier {
    /// The microphone as it is.
    Off,
    /// Noise gone, and never too loud: high-pass, DeepFilterNet held to
    /// 24 dB, the limiter.
    #[default]
    Clear,
    /// The whole chain, noise taken away entirely.
    Studio,
}

impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Off, Tier::Clear, Tier::Studio];

    /// As it is kept in `mics.json`.
    pub fn key(self) -> &'static str {
        match self {
            Tier::Off => "off",
            Tier::Clear => "clear",
            Tier::Studio => "studio",
        }
    }

    pub fn from_key(key: &str) -> Option<Tier> {
        Tier::ALL.into_iter().find(|tier| tier.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Tier::Off => "Off",
            Tier::Clear => "Clear voice",
            Tier::Studio => "Studio",
        }
    }
}

fn db(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Every control of the graph for a tier, as `node:port` and its value.
/// Off sets nothing: the filter is passed by (`filter.smart.disabled`).
pub fn controls(tier: Tier) -> Vec<(&'static str, f32)> {
    let studio = tier == Tier::Studio;
    let on = |yes: bool| if yes { 1.0 } else { 0.0 };
    vec![
        ("dfn:Attenuation Limit (dB)", if studio { 100.0 } else { 24.0 }),
        // Expander: quiet between words, not cut off.
        ("gate:enabled", on(studio)),
        ("gate:gt", db(-50.0)),
        ("gate:gr", db(-20.0)),
        ("gate:at", 5.0),
        ("gate:rt", 150.0),
        // Less mud, more presence and air.
        ("mud:Gain", if studio { -2.0 } else { 0.0 }),
        ("presence:Gain", if studio { 3.0 } else { 0.0 }),
        ("air:Gain", if studio { 2.0 } else { 0.0 }),
        // Levelling, with a little makeup only.
        ("comp:enabled", on(studio)),
        ("comp:cm", 0.0),
        ("comp:al", db(-20.0)),
        ("comp:cr", 3.0),
        ("comp:at", 10.0),
        ("comp:rt", 150.0),
        ("comp:kn", db(-6.0)),
        ("comp:mk", db(4.0)),
        // De-esser: a compressor that hears only 5 to 8 kHz.
        ("deess:enabled", on(studio)),
        ("deess:cm", 0.0),
        ("deess:scm", 0.0),
        ("deess:al", db(-30.0)),
        ("deess:cr", 4.0),
        ("deess:at", 1.0),
        ("deess:rt", 50.0),
        ("deess:shpm", 2.0),
        ("deess:shpf", 5000.0),
        ("deess:slpm", 2.0),
        ("deess:slpf", 8000.0),
        // A ceiling at -1 dB, which also catches a 200% boost.
        ("limit:enabled", 1.0),
        ("limit:th", db(-1.0)),
        ("limit:lk", 5.0),
        ("limit:boost", 0.0),
    ]
}

/// The `control = { … }` of one node, from a tier's controls.
fn control_block(node: &str, values: &[(&str, f32)]) -> String {
    let prefix = format!("{node}:");
    let pairs: Vec<String> = values
        .iter()
        .filter_map(|(name, value)| Some(format!("\"{}\" = {value}", name.strip_prefix(&prefix)?)))
        .collect();
    format!("control = {{ {} }}", pairs.join(" "))
}

/// The whole config of the filter process, starting at `tier`; with echo
/// cancelling between it and the microphone, against what plays.
pub fn conf(tier: Tier, echo: bool) -> String {
    let values = controls(tier);
    let block = |node: &str| control_block(node, &values);
    let lsp = |name: &str, plugin: &str| {
        format!("{{ type = lv2 name = {name} plugin = \"{LSP_URI}{plugin}\" {} }}", block(name))
    };
    let biquad = |name: &str, label: &str, freq: u32, q: f32| {
        let gain = values.iter().find(|(n, _)| *n == format!("{name}:Gain")).map_or(0.0, |v| v.1);
        format!(
            "{{ type = builtin name = {name} label = {label} \
             control = {{ \"Freq\" = {freq} \"Q\" = {q} \"Gain\" = {gain} }} }}"
        )
    };
    let nodes = [
        biquad("hpf", "bq_highpass", 80, 0.707),
        format!(
            "{{ type = ladspa name = dfn plugin = \"{DFN}\" label = deep_filter_mono {} }}",
            block("dfn")
        ),
        lsp("gate", "gate_mono"),
        biquad("mud", "bq_peaking", 250, 1.0),
        biquad("presence", "bq_peaking", 4000, 1.0),
        biquad("air", "bq_highshelf", 10000, 0.7),
        lsp("comp", "compressor_mono"),
        lsp("deess", "compressor_mono"),
        lsp("limit", "limiter_mono"),
    ];
    // The filter's own streams say "jelly", so the island does not count
    // them as an app listening.
    let echo = if echo {
        "{ name = libpipewire-module-echo-cancel
    args = {
        library.name = aec/libspa-aec-webrtc
        monitor.mode = true
        audio.rate = 48000
        audio.position = [ MONO ]
        capture.props = { node.name = \"jelly-echo-in\" node.passive = true application.name = \"jelly\" }
        source.props = {
            node.name = \"jelly-echo\" node.description = \"Jelly echo cancel\"
            filter.smart = true filter.smart.name = \"jelly-echo\"
            filter.smart.after = [ \"jelly-mic\" ]
        }
    }
  }"
    } else {
        ""
    };
    format!(
        "# Written by Jelly for its studio mic; written again each time it starts.
context.properties = {{ log.level = 0 }}
context.spa-libs = {{
    audio.convert.* = audioconvert/libspa-audioconvert
    support.*       = support/libspa-support
}}
context.modules = [
  {{ name = libpipewire-module-rt args = {{ nice.level = -11 }} flags = [ ifexists nofail ] }}
  {{ name = libpipewire-module-protocol-native }}
  {{ name = libpipewire-module-client-node }}
  {{ name = libpipewire-module-adapter }}
  {{ name = libpipewire-module-filter-chain
    args = {{
        node.description = \"{DESCRIPTION}\"
        media.name = \"{DESCRIPTION}\"
        audio.rate = 48000
        audio.channels = 1
        audio.position = [ MONO ]
        filter.graph = {{
            nodes = [
                {nodes}
            ]
            links = [
                {links}
            ]
            inputs = [ \"hpf:In\" ]
            outputs = [ \"limit:out\" ]
        }}
        capture.props = {{
            node.name = \"{INPUT}\"
            node.passive = true
            node.latency = 512/48000
            application.name = \"jelly\"
        }}
        playback.props = {{
            node.name = \"{NODE}\"
            node.description = \"{DESCRIPTION}\"
            media.class = Audio/Source
            node.latency = 512/48000
            filter.smart = true
            filter.smart.name = \"{NODE}\"
        }}
    }}
  }}
  {echo}
]
",
        nodes = nodes.join("\n                "),
        links = links().join("\n                "),
    )
}

/// Each node's audio ports, in the order of the chain: builtins say
/// `In`/`Out`, DeepFilterNet `Audio In`/`Audio Out`, LSP `in`/`out`.
const CHAIN: [(&str, &str, &str); 9] = [
    ("hpf", "In", "Out"),
    ("dfn", "Audio In", "Audio Out"),
    ("gate", "in", "out"),
    ("mud", "In", "Out"),
    ("presence", "In", "Out"),
    ("air", "In", "Out"),
    ("comp", "in", "out"),
    ("deess", "in", "out"),
    ("limit", "in", "out"),
];

/// Every node to the next: filter-chain links only what it is told to.
fn links() -> Vec<String> {
    CHAIN
        .windows(2)
        .map(|pair| {
            let ((from, _, out), (to, input, _)) = (pair[0], pair[1]);
            format!("{{ output = \"{from}:{out}\" input = \"{to}:{input}\" }}")
        })
        .collect()
}

/// The props `pw-cli set-param … Props` takes for a tier.
pub fn props(tier: Tier) -> String {
    let params: Vec<String> =
        controls(tier).iter().map(|(name, value)| format!("\"{name}\" {value}")).collect();
    format!("{{ params = [ {} ] }}", params.join(" "))
}

/// Whether the plugins are there.
pub fn ready() -> bool {
    Path::new(DFN).exists() && Path::new(LSP).exists()
}

/// What to do with the filter process: `running` is whether one runs and
/// with echo cancelling or not. It starts the first time it is wanted and
/// then stays, passed by when Off, so that going Off and back relinks
/// instead of cutting; echo changes the graph, so the process restarts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plan {
    Keep,
    Start,
    Restart,
}

pub fn plan(running: Option<bool>, tier: Tier, echo: bool) -> Plan {
    match running {
        None if tier != Tier::Off || echo => Plan::Start,
        None => Plan::Keep,
        Some(was) if was != echo => Plan::Restart,
        Some(_) => Plan::Keep,
    }
}

/// The filter process: started by this shell, or left by the one before
/// and taken over, so a shell reload does not cut the microphone.
enum Running {
    Ours(Child),
    Adopted(i32),
}

impl Running {
    fn alive(&mut self) -> bool {
        match self {
            Running::Ours(child) => matches!(child.try_wait(), Ok(None)),
            // SAFETY: signal 0 only asks whether the process is there.
            Running::Adopted(pid) => unsafe { libc::kill(*pid, 0) == 0 },
        }
    }
}

struct Engine {
    child: Option<Running>,
    echo: bool,
    /// The tier last set on the running filter.
    applied: Option<Tier>,
    /// What it failed to start with, not to be tried again on every read.
    failed: Option<(Tier, bool)>,
}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

fn runtime(name: &str) -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
    PathBuf::from(dir).join(name)
}

/// Takes over the filter a shell before this one left, so reloading the
/// shell does not cut the sound, and says whether it cancels echo. Two or
/// more are all ended, however stuck: two smart filters of one name
/// confuse WirePlumber, and one waiting on a hung PipeWire does not answer
/// a polite stop.
fn adopt_leftover() -> Option<(i32, bool)> {
    let path = runtime("jelly-mic.conf");
    let conf = path.to_string_lossy();
    let Ok(all) = std::fs::read_dir("/proc") else { return None };
    let found: Vec<i32> = all
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().and_then(|n| n.parse::<i32>().ok()))
        .filter(|pid| {
            let line = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            leftover(&line, &conf)
        })
        .collect();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let (kept, ended) = adopt(&found, &text);
    for pid in ended {
        // SAFETY: a plain signal to a process of ours, found just now.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
    kept
}

/// Of the filters found, the one to keep with whether it cancels echo (by
/// the config it was started with), and those to end.
fn adopt(found: &[i32], conf: &str) -> (Option<(i32, bool)>, Vec<i32>) {
    match found {
        [one] if !conf.is_empty() => {
            (Some((*one, conf.contains("libpipewire-module-echo-cancel"))), Vec::new())
        }
        _ => (None, found.to_vec()),
    }
}

/// Whether a `/proc/<pid>/cmdline` is a studio mic filter.
fn leftover(cmdline: &[u8], conf: &str) -> bool {
    let mut words = cmdline.split(|b| *b == 0).map(String::from_utf8_lossy);
    words.next().is_some_and(|program| program.ends_with("pipewire"))
        && words.any(|word| word == conf)
}

/// PipeWire's ids of the filter's nodes, from `pw-dump`.
pub fn node_ids(dump: &str) -> Vec<u32> {
    let Ok(serde_json::Value::Array(all)) = serde_json::from_str(dump) else { return Vec::new() };
    all.iter()
        .filter(|o| o["type"] == "PipeWire:Interface:Node")
        .filter(|o| [NODE, INPUT].iter().any(|name| o["info"]["props"]["node.name"] == *name))
        .filter_map(|o| o["id"].as_u64().map(|id| id as u32))
        .collect()
}

/// The filter's nodes, the source first; waits a little for a new one.
fn find_nodes(wait: Duration) -> Vec<u32> {
    let until = Instant::now() + wait;
    loop {
        let dump = Command::new("timeout").args(["-k", "1", "4", "pw-dump"]).output().ok();
        let text = dump.map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
        let ids = node_ids(&text.unwrap_or_default());
        if ids.len() == 2 || Instant::now() >= until {
            return ids;
        }
        // cost: PipeWire is not asked to say when the filter's nodes come;
        // every 200 ms until both are there or `until`, once per start.
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn start(tier: Tier, echo: bool) -> Option<Child> {
    let path = runtime("jelly-mic.conf");
    std::fs::write(&path, conf(tier, echo)).inspect_err(|e| log::warn!("studio mic: {e}")).ok()?;
    let child = Command::new("pipewire")
        .arg("-c")
        .arg(&path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .inspect_err(|e| log::warn!("could not start the studio mic: {e}"))
        .ok()?;
    Some(child)
}

fn stop(running: &mut Running) {
    match running {
        Running::Ours(child) => {
            let _ = child.kill();
            let _ = child.wait();
        }
        // Not our child: whoever took it over reaps it.
        // SAFETY: a plain signal to the filter we took over.
        Running::Adopted(pid) => unsafe {
            libc::kill(*pid, libc::SIGKILL);
        },
    }
}

/// Sets a tier on the running filter: its controls, then whether apps go
/// through it at all. Both without cutting the sound.
fn apply(tier: Tier, nodes: &[u32]) {
    for id in nodes {
        if tier != Tier::Off {
            let _ = Command::new("pw-cli")
                .args(["set-param", &id.to_string(), "Props", &props(tier)])
                .stdout(Stdio::null())
                .status();
        }
    }
    // The source node is the one WirePlumber knows the smart filter by.
    let disabled = if tier == Tier::Off { "true" } else { "false" };
    for id in nodes {
        let _ = Command::new("pw-metadata")
            .args(["-n", "filters", &id.to_string(), "filter.smart.disabled", disabled])
            .arg("Spa:String:JSON")
            .stdout(Stdio::null())
            .status();
    }
}

/// Makes the filter what the microphone in use keeps: started, restarted
/// for echo cancelling, or its controls set. Blocks a moment when it
/// starts, so not for the main thread. Does nothing without the plugins.
pub fn follow(tier: Tier, echo: bool) {
    // A test's shell leaves the real sound alone.
    if !ready() || std::env::var_os("JELLY_TEST").is_some() {
        return;
    }
    let Ok(mut engine) = ENGINE.lock() else { return };
    let engine = engine.get_or_insert_with(|| {
        let adopted = adopt_leftover();
        let echo = adopted.is_some_and(|(_, echo)| echo);
        let child = adopted.map(|(pid, _)| Running::Adopted(pid));
        // `applied` unknown: its controls are set again, which does not cut.
        Engine { child, echo, applied: None, failed: None }
    });
    // Gone on its own: a plugin failed, or PipeWire restarted.
    if let Some(child) = &mut engine.child
        && !child.alive()
    {
        log::warn!("the studio mic stopped");
        engine.child = None;
    }
    if engine.child.is_none() && engine.failed == Some((tier, echo)) {
        return;
    }
    let running = engine.child.as_ref().map(|_| engine.echo);
    match plan(running, tier, echo) {
        Plan::Keep if engine.applied == Some(tier) || engine.child.is_none() => return,
        Plan::Keep => {}
        Plan::Start | Plan::Restart => {
            if let Some(child) = &mut engine.child {
                stop(child);
            }
            engine.child = start(tier, echo).map(Running::Ours);
            engine.echo = echo;
            engine.applied = None;
        }
    }
    let nodes = find_nodes(Duration::from_secs(5));
    if nodes.is_empty() {
        log::warn!("the studio mic did not start: run pipewire -c $XDG_RUNTIME_DIR/jelly-mic.conf");
        if let Some(child) = &mut engine.child {
            stop(child);
        }
        (engine.child, engine.failed) = (None, Some((tier, echo)));
        return;
    }
    engine.failed = None;
    apply(tier, &nodes);
    engine.applied = Some(tier);
}

/// Records five seconds of the microphone and, with the filter on, of what
/// others hear at once, then plays them: as it was, then as others hear it.
pub fn test_command(mic: &str, filtered: bool) -> String {
    let record = |device: &str, file: &str| {
        format!(
            "timeout 5 parec --client-name=jelly --device='{device}' --file-format=wav \"$d/{file}\" &"
        )
    };
    format!(
        "d=${{XDG_RUNTIME_DIR:-/tmp}}; {} {} wait; \
         paplay --client-name=jelly \"$d/jelly-raw.wav\"; \
         paplay --client-name=jelly \"$d/jelly-heard.wav\"; \
         rm -f \"$d/jelly-raw.wav\" \"$d/jelly-heard.wav\"",
        record(&mic.replace('\'', ""), "jelly-raw.wav"),
        if filtered { record(NODE, "jelly-heard.wav") } else { String::new() },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_leftover_is_taken_over_and_more_are_ended() {
        let plain = conf(Tier::Clear, false);
        assert_eq!(adopt(&[42], &plain), (Some((42, false)), vec![]));
        assert_eq!(adopt(&[42], &conf(Tier::Clear, true)), (Some((42, true)), vec![]));
        assert_eq!(adopt(&[4, 5], &plain), (None, vec![4, 5]), "two confuse WirePlumber");
        assert_eq!(adopt(&[42], ""), (None, vec![42]), "its config is gone: not known");
        assert_eq!(adopt(&[], &plain), (None, vec![]));
    }

    #[test]
    fn only_a_studio_mic_filter_is_a_leftover() {
        let conf = "/run/user/1000/jelly-mic.conf";
        assert!(leftover(b"pipewire\0-c\0/run/user/1000/jelly-mic.conf\0", conf));
        assert!(leftover(b"/usr/bin/pipewire\0-c\0/run/user/1000/jelly-mic.conf\0", conf));
        assert!(!leftover(b"/usr/bin/pipewire\0", conf), "the sound server itself");
        assert!(!leftover(b"vim\0/run/user/1000/jelly-mic.conf\0", conf));
        assert!(!leftover(b"", conf));
    }

    #[test]
    fn each_tier_sets_the_same_graph_differently() {
        let (clear, studio) = (conf(Tier::Clear, false), conf(Tier::Studio, false));
        for text in [&clear, &studio] {
            let nodes = ["hpf", "dfn", "gate", "mud", "presence", "air", "comp", "deess", "limit"];
            let mut at = 0;
            for node in nodes {
                let found = text[at..].find(&format!("name = {node} ")).expect(node);
                at += found;
            }
            assert!(text.contains("label = deep_filter_mono"));
            assert!(text.contains(&format!("{LSP_URI}gate_mono")));
            assert!(text.contains("filter.smart = true"));
            assert!(text.contains("node.latency = 512/48000"));
            assert!(text.contains("audio.position = [ MONO ]"));
            assert!(!text.contains("echo-cancel"));
            for pair in CHAIN.windows(2) {
                let link = format!(
                    "output = \"{}:{}\" input = \"{}:{}\"",
                    pair[0].0, pair[0].2, pair[1].0, pair[1].1
                );
                assert!(text.contains(&link), "{link}");
            }
            assert!(text.contains("inputs = [ \"hpf:In\" ]"));
            assert!(text.contains("outputs = [ \"limit:out\" ]"));
            // Every brace closed.
            assert_eq!(text.matches('{').count(), text.matches('}').count());
            assert_eq!(text.matches('[').count(), text.matches(']').count());
        }
        assert!(clear.contains("\"Attenuation Limit (dB)\" = 24"));
        assert!(studio.contains("\"Attenuation Limit (dB)\" = 100"));
        assert!(clear.contains("control = { \"enabled\" = 0 \"gt\""), "no expander");
        assert!(studio.contains("control = { \"enabled\" = 1 \"gt\""));
        assert!(conf(Tier::Clear, true).contains("libpipewire-module-echo-cancel"));
    }

    #[test]
    fn tiers_change_only_values() {
        let names = |tier| controls(tier).into_iter().map(|(n, _)| n).collect::<Vec<_>>();
        assert_eq!(names(Tier::Clear), names(Tier::Studio), "the graph stays");
        let value = |tier, name| controls(tier).into_iter().find(|(n, _)| *n == name).unwrap().1;
        assert_eq!(value(Tier::Clear, "limit:enabled"), 1.0, "the limiter is always on");
        assert_eq!(value(Tier::Clear, "comp:enabled"), 0.0);
        assert_eq!(value(Tier::Studio, "comp:enabled"), 1.0);
        assert!((value(Tier::Studio, "comp:al") - 0.1).abs() < 1e-4, "-20 dB, linear");
        assert!((value(Tier::Clear, "limit:th") - 0.891).abs() < 1e-3, "-1 dB, linear");
        let props = props(Tier::Studio);
        assert!(props.starts_with("{ params = [ \"dfn:Attenuation Limit (dB)\" 100 "));
        assert!(props.ends_with(" ] }"));
    }

    #[test]
    fn the_process_starts_once_and_restarts_only_for_echo() {
        assert_eq!(plan(None, Tier::Off, false), Plan::Keep, "never wanted: not started");
        assert_eq!(plan(None, Tier::Clear, false), Plan::Start);
        assert_eq!(plan(None, Tier::Off, true), Plan::Start, "echo alone wants it");
        assert_eq!(plan(Some(false), Tier::Studio, false), Plan::Keep, "a tier is only values");
        assert_eq!(plan(Some(false), Tier::Off, false), Plan::Keep, "Off passes it by");
        assert_eq!(plan(Some(false), Tier::Clear, true), Plan::Restart);
        assert_eq!(plan(Some(true), Tier::Clear, false), Plan::Restart);
    }

    #[test]
    fn finds_its_own_nodes() {
        let dump = r#"[
            {"id":31,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"alsa_input.pci"}}},
            {"id":77,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"jelly-mic-in"}}},
            {"id":78,"type":"PipeWire:Interface:Node","info":{"props":{"node.name":"jelly-mic"}}},
            {"id":79,"type":"PipeWire:Interface:Port","info":{"props":{"node.name":"jelly-mic"}}}
        ]"#;
        assert_eq!(node_ids(dump), [77, 78]);
        assert!(node_ids("nope").is_empty());
    }

    #[test]
    fn tiers_are_kept_by_name() {
        for tier in Tier::ALL {
            assert_eq!(Tier::from_key(tier.key()), Some(tier));
        }
        assert_eq!(Tier::from_key("loud"), None);
    }

    #[test]
    fn the_test_records_both_then_plays_raw_first() {
        assert!(!test_command("alsa_input.usb", false).contains("--device='jelly-mic'"));
        let command = test_command("alsa_input.usb", true);
        let raw = command.find("paplay --client-name=jelly \"$d/jelly-raw.wav\"").unwrap();
        let heard = command.find("paplay --client-name=jelly \"$d/jelly-heard.wav\"").unwrap();
        assert!(raw < heard);
        assert!(command.contains("--device='alsa_input.usb'"));
        assert!(command.contains("--device='jelly-mic'"));
        assert!(command.contains("timeout 5"));
    }
}
