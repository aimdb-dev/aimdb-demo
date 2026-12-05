//! The computer page's hub with several senders at once: the on-page node
//! and a simulated fleet driven by `impl Simulatable`, each on its own route
//! (DESIGN.md §4, §5); and flashing, which must end the old instance (§9).
#![cfg(target_arch = "wasm32")]
mod common;
use common::*;

use live_graphs::node::{Firmware, NodeGateway};
use live_graphs::wasm::rt;
use live_graphs::{Bus, SCHEME};
use live_web::LiveHub;
use serde::Deserialize;
use wasm_bindgen_test::*;

wasm_bindgen_test_configure!(run_in_browser);

#[derive(Deserialize, Debug)]
struct View {
    frames_total: usize,
    contracts: bool,
    fleet: bool,
    raw: Raw,
    graph: Vec<GraphNode>,
    counts: Counts,
    nodes: Vec<String>,
    admitted: Option<Admitted>,
    frames: Vec<Frame>,
}

#[derive(Deserialize, Debug)]
struct GraphNode {
    place: String,
    kind: String,
    firmware: String,
    verdict: Option<String>,
    disagree: Option<bool>,
    accepted: u64,
    upgraded: u64,
    rejected: u64,
}

#[derive(Deserialize, Debug, PartialEq)]
struct Raw {
    read: u64,
    disagree: u64,
}

#[derive(Deserialize, Debug, PartialEq)]
struct Readings {
    dashboard: Option<f64>,
    told: Option<f64>,
    lenient: Option<f64>,
}

#[derive(Deserialize, Debug)]
struct Counts {
    accepted: u64,
    upgraded: u64,
    too_new: u64,
    shape_mismatch: u64,
    malformed: u64,
}

#[derive(Deserialize, Debug)]
struct Admitted {
    place: String,
    power_mw: u32,
}

#[derive(Deserialize, Debug)]
struct Frame {
    place: String,
    kind: String,
    verdict: Option<String>,
    readings: Option<Readings>,
}

fn view(hub: &LiveHub) -> View {
    serde_wasm_bindgen::from_value(hub.view().unwrap()).unwrap()
}

/// `hub.simulate` options, as the page writes them.
fn opts(json: &str) -> wasm_bindgen::JsValue {
    js_sys::JSON::parse(json).unwrap()
}

/// A fast simulated gateway on `firmware`, with a fixed seed.
async fn simulate(hub: &LiveHub, name: &str, firmware: &str) -> live_web::SimGateway {
    let o = format!(
        r#"{{"firmware":"{firmware}","intervalMs":50,"baseW":320,"variationW":80,"seed":7}}"#
    );
    hub.simulate(name.into(), opts(&o)).await.unwrap()
}

/// Expected verdict per firmware.
fn verdict_of(fw: &str) -> &'static str {
    match fw {
        "v1" => "upgraded",
        "v2" => "accepted",
        "v3" => "too_new",
        "unbumped" => "shape_mismatch",
        _ => "malformed",
    }
}

/// The on-page node and five simulated gateways, five firmwares, all
/// sending at once: every frame gets its own route's verdict, never a
/// neighbour's.
#[wasm_bindgen_test]
async fn every_frame_gets_its_own_verdict_while_the_fleet_sends() {
    let hub = LiveHub::start(String::new()).await;
    let here = hub.node("here".into()).await.unwrap();
    here.flash("v1".into()).await.unwrap();
    let fleet = [
        ("roof-east", "v2"),
        ("line-3", "v3"),
        ("pump-12", "unbumped"),
        ("dock-b", "none"),
        ("lab", "v1"),
    ];
    let mut gateways = Vec::new();
    for (place, fw) in fleet {
        gateways.push(simulate(&hub, place, fw).await);
    }
    // The on-page node sends in between, with no await between its sends
    // and the fleet's ticks.
    for round in 0..10u16 {
        here.send(300 + round);
        sleep(40).await;
    }
    until("every gateway has sent three times", 3000, || {
        let v = view(&hub);
        fleet.iter().all(|(p, _)| {
            v.graph
                .iter()
                .any(|g| g.place == *p && g.accepted + g.rejected >= 3)
        })
    })
    .await;
    hub.set_fleet(false);
    sleep(150).await;

    let v = view(&hub);
    let senders: Vec<(&str, &str)> = std::iter::once(("here", "v1")).chain(fleet).collect();
    for f in &v.frames {
        let (_, fw) = senders.iter().find(|s| s.0 == f.place).unwrap();
        assert_eq!(f.verdict.as_deref(), Some(verdict_of(fw)), "{f:?}");
        assert_eq!(f.kind, if f.place == "here" { "here" } else { "sim" });
    }
    assert!(v.nodes.is_empty(), "no visitor has joined: {:?}", v.nodes);
    // The graph: one node per sender, with its firmware, last verdict and
    // its own route's counters (DESIGN.md §7). Every frame is counted on
    // exactly one route.
    assert_eq!(v.graph.len(), senders.len(), "{:?}", v.graph);
    let mut counted = 0;
    for (place, fw) in &senders {
        let g = v.graph.iter().find(|g| g.place == *place).unwrap();
        let want = verdict_of(fw);
        let shown = match *fw {
            "v1" => "@1",
            "v2" => "@2",
            "v3" => "@3",
            other => other,
        };
        assert_eq!(g.firmware, shown, "{g:?}");
        assert_eq!(g.verdict.as_deref(), Some(want), "{g:?}");
        assert_eq!(g.kind, if *place == "here" { "here" } else { "sim" });
        let n = g.accepted + g.rejected;
        assert!(n >= 3, "{g:?}");
        let ok = matches!(want, "accepted" | "upgraded");
        assert_eq!(g.accepted, if ok { n } else { 0 }, "{g:?}");
        assert_eq!(g.upgraded, if want == "upgraded" { n } else { 0 }, "{g:?}");
        counted += n;
    }
    assert_eq!(counted as usize, v.frames_total, "one route per frame");
    let upgraded: u64 = v.graph.iter().map(|g| g.upgraded).sum();
    assert_eq!(v.counts.upgraded, upgraded);
    assert_eq!(
        v.counts.too_new + v.counts.shape_mismatch + v.counts.malformed + v.counts.accepted,
        counted
    );
    assert_eq!(
        v.graph.iter().find(|g| g.place == "here").unwrap().accepted,
        10
    );
    // The stage shows the on-page node, not the fleet.
    let a = v.admitted.expect("the on-page node's value");
    assert_eq!(a.place, "here");
    assert_eq!(a.power_mw % 1000, 0, "watts migrated to milliwatts: {a:?}");
    drop(gateways);
}

/// A simulated @1 gateway is admitted and migrated like a phone: its
/// readings come from `impl Simulatable`, whole watts around its base.
/// Flashed to @3 for one reading, as the page does now and then, it is
/// refused; flashed back, admitted again.
#[wasm_bindgen_test]
async fn a_simulated_v1_gateway_is_migrated() {
    let hub = LiveHub::start(String::new()).await;
    let g = simulate(&hub, "roof-east", "v1").await;
    assert_eq!((g.place(), g.firmware()), ("roof-east".into(), "v1".into()));
    until("three readings", 2000, || view(&hub).frames_total >= 3).await;
    let v = view(&hub);
    for f in &v.frames {
        assert_eq!((f.place.as_str(), f.kind.as_str()), ("roof-east", "sim"));
        assert_eq!(f.verdict.as_deref(), Some("upgraded"), "{f:?}");
    }
    assert!(v.admitted.is_none(), "the stage never shows the fleet");
    // The migrated record, as MCP reads it.
    let get =
        r#"{"t":"req","id":1,"method":"record.get","params":{"name":"live.roof-east.power"}}"#;
    let reply: serde_json::Value =
        serde_json::from_str(&hub.read_aimx_frame(get.into()).await.unwrap()).unwrap();
    let mw = reply["ok"]["value"]["power_mw"].as_u64().unwrap();
    assert_eq!(mw % 1000, 0, "whole watts, migrated: {reply}");
    assert!(
        (240_000..=400_000).contains(&mw),
        "base ± variation: {reply}"
    );

    // One odd frame.
    g.flash("v3".into()).await.unwrap();
    until("a refused reading", 2000, || {
        view(&hub).frames[0].verdict.as_deref() == Some("too_new")
    })
    .await;
    g.flash("v1".into()).await.unwrap();
    until("admitted again", 2000, || {
        view(&hub).frames[0].verdict.as_deref() == Some("upgraded")
    })
    .await;
    g.stop();
    assert!(!g.running());
}

/// Fleet off: the simulated gateways stop, the on-page node keeps sending,
/// and the counters keep their totals.
#[wasm_bindgen_test]
async fn fleet_off_leaves_only_real_senders() {
    let hub = LiveHub::start(String::new()).await;
    assert!(hub.fleet_on() && view(&hub).fleet);
    let here = hub.node("here".into()).await.unwrap();
    let a = simulate(&hub, "carport", "v2").await;
    let b = simulate(&hub, "press-7", "v1").await;
    until("both gateways send", 2000, || {
        let v = view(&hub);
        ["carport", "press-7"]
            .iter()
            .all(|p| v.graph.iter().any(|g| g.place == *p))
    })
    .await;

    hub.set_fleet(false);
    assert!(!hub.fleet_on() && !view(&hub).fleet);
    assert!(!a.running() && !b.running());
    // A reading the tick has already handed over may still be on its way.
    sleep(100).await;
    let before = view(&hub);
    let sim_counted = |v: &View| -> u64 {
        v.graph
            .iter()
            .filter(|g| g.kind == "sim")
            .map(|g| g.accepted + g.rejected)
            .sum()
    };
    assert!(sim_counted(&before) >= 2, "{before:?}");

    for w in [326, 327, 328] {
        here.send(w);
        sleep(100).await;
    }
    until("the on-page node's frames", 2000, || {
        view(&hub).frames_total == before.frames_total + 3
    })
    .await;
    sleep(200).await;
    let v = view(&hub);
    assert_eq!(
        v.frames_total,
        before.frames_total + 3,
        "no more fleet frames"
    );
    assert!(v.frames.iter().take(3).all(|f| f.place == "here"));
    assert_eq!(
        sim_counted(&v),
        sim_counted(&before),
        "the fleet's totals stay"
    );
    assert_eq!(v.counts.accepted, before.counts.accepted + 3);

    // While off, no gateway starts; on again, it does.
    assert!(hub
        .simulate("carport".into(), opts(r#"{"intervalMs":50}"#))
        .await
        .is_err());
    hub.set_fleet(true);
    let c = simulate(&hub, "carport", "v2").await;
    until("the fleet sends again", 2000, || {
        view(&hub).frames[0].place == "carport"
    })
    .await;
    c.stop();
}

/// A fleet name accepts only `simulate`: nobody can push values into a
/// simulated gateway by hand, and `simulate` takes only fleet names.
#[wasm_bindgen_test]
async fn fleet_names_only_accept_simulate() {
    let hub = LiveHub::start(String::new()).await;
    assert!(hub.node("roof-east".into()).await.is_err());
    for name in ["here", "1", "nowhere"] {
        assert!(
            hub.simulate(name.into(), opts("{}")).await.is_err(),
            "{name}"
        );
    }
    for bad in [
        r#"{"firmware":"v9"}"#,
        r#"{"intervalMs":0}"#,
        r#"{"baseW":-1}"#,
        r#"{"variationW":70000}"#,
        r#"{"watts":3}"#,
    ] {
        assert!(
            hub.simulate("lab".into(), opts(bad)).await.is_err(),
            "{bad}"
        );
    }
    let g = hub
        .simulate("lab".into(), wasm_bindgen::JsValue::UNDEFINED)
        .await
        .unwrap();
    assert_eq!(g.firmware(), "v2", "the default firmware");
    assert!(
        hub.simulate("lab".into(), opts("{}")).await.is_err(),
        "one gateway per name"
    );
    g.stop();
    let again = hub.simulate("lab".into(), opts("{}")).await.unwrap();
    again.stop();
    assert_eq!(
        LiveHub::simulated_by(),
        "power_reading@2 \u{b7} impl Simulatable (contracts/r3)"
    );
}

/// Contracts off reaches the fleet too: a simulated gateway sends its
/// firmware's plain JSON on `<place>/raw`, read by the three receivers, and
/// no admission counter moves.
#[wasm_bindgen_test]
async fn with_contracts_off_the_fleet_sends_untyped_json() {
    let hub = LiveHub::start(String::new()).await;
    hub.set_contracts(false);
    let g = simulate(&hub, "chiller-4", "v2").await;
    until("raw readings", 2000, || view(&hub).frames_total >= 3).await;
    g.stop();
    let v = view(&hub);
    for f in &v.frames {
        assert_eq!((f.place.as_str(), f.verdict.as_ref()), ("chiller-4", None));
        let r = f.readings.as_ref().expect("read by the receivers");
        let w = r.told.unwrap();
        assert_eq!(
            r.lenient,
            Some(w * 1000.0),
            "@2's milliwatts, guessed: {r:?}"
        );
        assert_eq!(r.dashboard, None, "{r:?}");
    }
    let g = v.graph.iter().find(|g| g.place == "chiller-4").unwrap();
    assert_eq!(g.firmware, "JSON");
    assert_eq!((g.accepted, g.rejected), (0, 0), "nothing is checked");
    assert!(v.raw.read >= 3);
}

/// Visitors' places are not local nodes: a page cannot send as a visitor.
#[wasm_bindgen_test]
async fn a_page_node_cannot_take_a_visitors_place() {
    let hub = LiveHub::start(String::new()).await;
    assert!(hub.node("1".into()).await.is_err());
    assert!(hub.node("nowhere".into()).await.is_err());
    assert!(hub.node("here".into()).await.is_ok());
}

/// A stopped node sends nothing.
#[wasm_bindgen_test]
async fn a_stopped_node_sends_nothing() {
    let hub = LiveHub::start(String::new()).await;
    let n = hub.node("here".into()).await.unwrap();
    sleep(20).await;
    n.send(100);
    until("first frame", 2000, || view(&hub).frames_total == 1).await;
    n.stop();
    n.send(100);
    sleep(100).await;
    assert_eq!(view(&hub).frames_total, 1);
}

/// A send right after a flash arrives: `flash` resolves once the new
/// instance is ready.
#[wasm_bindgen_test]
async fn a_send_right_after_a_flash_arrives() {
    let hub = LiveHub::start(String::new()).await;
    let n = hub.node("here".into()).await.unwrap();
    for (i, fw) in ["v1", "v3", "v2", "unbumped", "none", "v1"]
        .iter()
        .enumerate()
    {
        n.flash(fw.to_string()).await.unwrap();
        n.send(200);
        until("the frame after a flash", 2000, || {
            view(&hub).frames_total == i + 1
        })
        .await;
    }
    let v = view(&hub);
    let verdicts: Vec<_> = v
        .frames
        .iter()
        .rev()
        .map(|f| f.verdict.clone().unwrap())
        .collect();
    assert_eq!(
        verdicts,
        [
            "upgraded",
            "too_new",
            "accepted",
            "shape_mismatch",
            "malformed",
            "upgraded"
        ]
    );
}

/// What a flash leaves behind, with and without aborting the old runner.
#[wasm_bindgen_test]
async fn flashing_ends_the_old_runner_only_when_aborted() {
    use std::cell::Cell;
    use std::rc::Rc;
    /// Set when the spawned runner task is dropped: completed or aborted.
    struct Done(Rc<Cell<bool>>);
    impl Drop for Done {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    /// (database freed, runner ended)
    async fn flash_once(abort: bool) -> (bool, bool) {
        let bus = Bus::new(SCHEME);
        let (gw, built) = NodeGateway::build(rt(), Firmware::V2, &bus, "1").await;
        let built = built.unwrap();
        let weak = std::sync::Arc::downgrade(built.db.inner());
        let ended = Rc::new(Cell::new(false));
        let guard = Done(ended.clone());
        let (run, handle) = futures_util::future::abortable(built.runner.run());
        wasm_bindgen_futures::spawn_local(async move {
            let _guard = guard;
            let _ = run.await;
        });
        sleep(20).await;
        gw.send(1, 1, 326);
        sleep(20).await;
        built.plugs.iter().for_each(|p| p.unplug());
        drop(built.db);
        drop(gw);
        if abort {
            handle.abort();
        }
        sleep(100).await;
        (weak.upgrade().is_none(), ended.get())
    }
    // The runner's tasks hold no strong reference to the database: it is
    // freed either way. Unplugging alone leaves the runner's task set
    // (buffers, connector pump) pending for the life of the page.
    assert_eq!(flash_once(false).await, (true, false), "unplug only");
    assert_eq!(flash_once(true).await, (true, true), "aborted");
}

/// The contracts switch (DESIGN.md §6): with contracts off, the node
/// sends its firmware's plain JSON, nothing is checked or rejected, and the
/// three baseline receivers read it. AimDB's counters do not move.
#[wasm_bindgen_test]
async fn with_contracts_off_every_value_passes_and_the_receivers_guess() {
    let hub = LiveHub::start(String::new()).await;
    let n = hub.node("here".into()).await.unwrap();
    n.send(326);
    until("checked frame", 2000, || view(&hub).frames_total == 1).await;
    assert_eq!(view(&hub).frames[0].verdict.as_deref(), Some("accepted"));

    hub.set_contracts(false);
    assert!(!view(&hub).contracts);
    assert_eq!(n.resend(), Some(2), "the last reading, again");
    until("raw frame", 2000, || view(&hub).frames_total == 2).await;
    let v = view(&hub);
    let f = &v.frames[0];
    assert_eq!(f.verdict, None, "nothing is checked: {f:?}");
    assert_eq!(
        f.readings,
        Some(Readings {
            dashboard: None,
            told: Some(326.0),
            lenient: Some(326_000.0)
        })
    );
    assert_eq!(
        v.raw,
        Raw {
            read: 1,
            disagree: 1
        }
    );
    let g = &v.graph[0];
    assert_eq!(
        (g.firmware.as_str(), g.verdict.as_deref(), g.disagree),
        ("JSON", None, Some(true)),
        "without a contract the hub cannot tell the firmware: {g:?}"
    );
    assert_eq!(
        (v.counts.accepted, v.counts.malformed),
        (1, 0),
        "AimDB's counters stay"
    );

    // The old firmware's watts read the same everywhere.
    n.flash("v1".into()).await.unwrap();
    n.send(383);
    until("v1 raw frame", 2000, || view(&hub).frames_total == 3).await;
    let v = view(&hub);
    assert_eq!(
        v.frames[0].readings,
        Some(Readings {
            dashboard: Some(383.0),
            told: Some(383.0),
            lenient: Some(383.0)
        })
    );
    assert_eq!(
        v.raw,
        Raw {
            read: 2,
            disagree: 1
        }
    );

    // Even @3 and the forgotten bump pass: there is nothing to check.
    for fw in ["v3", "unbumped", "none"] {
        n.flash(fw.into()).await.unwrap();
        n.send(200);
    }
    until("three more", 2000, || view(&hub).frames_total == 6).await;
    let v = view(&hub);
    assert!(v
        .frames
        .iter()
        .take(3)
        .all(|f| f.verdict.is_none() && f.readings.is_some()));
    assert_eq!(
        v.raw,
        Raw {
            read: 5,
            disagree: 4
        }
    );

    // Back on: checked again, and the counters for "off" start over next time.
    hub.set_contracts(true);
    n.flash("v1".into()).await.unwrap();
    n.resend();
    until("checked again", 2000, || view(&hub).frames_total == 7).await;
    assert_eq!(view(&hub).frames[0].verdict.as_deref(), Some("upgraded"));
}

#[wasm_bindgen_test]
async fn public_relay_reads_the_migrated_record() {
    let hub = LiveHub::start(String::new()).await;
    let node = hub.node("here".into()).await.unwrap();
    node.flash("v1".into()).await.unwrap();
    sleep(30).await;
    node.send(217);
    until("reading admitted", 2000, || view(&hub).admitted.is_some()).await;
    let request = |method: &str| {
        serde_json::json!({
            "t": "req", "id": 17, "method": method, "params": {"name": "live.here.power"}
        })
        .to_string()
    };
    let get = hub.read_aimx_frame(request("record.get")).await.unwrap();
    let reply: serde_json::Value = serde_json::from_str(&get).unwrap();
    assert_eq!(reply["id"], 17);
    assert_eq!(reply["ok"]["value"]["power_mw"], 217000);
    let set = hub.read_aimx_frame(request("record.set")).await.unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&set).unwrap()["err"],
        "denied"
    );
}
