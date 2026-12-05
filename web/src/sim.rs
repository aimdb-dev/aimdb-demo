//! A simulated gateway's sim graph (DESIGN.md §5): a small AimDB instance
//! with one local record, `sim.power`, written by `.simulate()` from
//! revision 3's `impl Simulatable`, and a tap that hands each reading to the
//! gateway's node.
//!
//! The node is a `FlashableNode` at the gateway's place, so a simulated
//! reading goes through the same firmware, send path and admission as a
//! visitor's phone. The simulation only decides the next value.

use aimdb_core::buffer::BufferCfg;
use aimdb_core::AimDbBuilder;
use aimdb_data_contracts::{Key, RandomWalkParams, SimProfile, SimulatableRegistrarExt};
use aimdb_wasm_adapter::WasmAdapter;
use contracts_r3::PowerReadingV2;
use live_graphs::wasm::{rt, spawn, Running};
use live_graphs::{buf, Built};
use rand::rngs::SmallRng;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// The sim graph's one record. Local: no link, never on the bus.
const SIM_RECORD: &str = "sim.power";
/// Readings waiting for the hub's send tick; the oldest go first.
pub const QUEUE: usize = 8;

/// Watts handed from the tap (which must be `Send`) to the page's send
/// tick, where the `!Send` node lives (DESIGN.md §4.2).
pub type Queue = Arc<Mutex<VecDeque<u16>>>;

/// Builds and starts the sim graph. Every reading `impl Simulatable`
/// produces lands in the returned queue as whole watts, at most [`QUEUE`]
/// of them, dropping the oldest.
pub async fn start(interval_ms: u64, params: RandomWalkParams, rng: SmallRng) -> (Running, Queue) {
    let queue: Queue = Arc::default();
    let q = queue.clone();
    let mut b = AimDbBuilder::new().runtime(rt());
    b.configure(Key::<PowerReadingV2>::new(SIM_RECORD), |r| {
        buf::<WasmAdapter, _, _>(r, BufferCfg::SpmcRing { capacity: 8 })
            .simulate(
                SimProfile {
                    interval_ms,
                    params,
                },
                rng,
            )
            .tap(move |_ctx, consumer| async move {
                let mut reader = consumer.subscribe();
                loop {
                    match reader.recv().await {
                        Ok(v) => push(&q, watts(&v.value)),
                        // Fell behind: the next reading is still good.
                        Err(aimdb_core::DbError::BufferLagged { .. }) => continue,
                        Err(_) => break,
                    }
                }
            });
    });
    let (db, runner) = b.build().await.expect("sim graph");
    let running = spawn(Built {
        db,
        runner,
        plugs: Vec::new(),
    });
    (running, queue)
}

/// The simulated reading in whole watts, as a node sends it. The impl only
/// produces whole watts inside `u16`.
fn watts(v: &PowerReadingV2) -> u16 {
    u16::try_from(v.power_mw / 1000).unwrap_or(u16::MAX)
}

fn push(q: &Queue, w: u16) {
    let mut q = q.lock().unwrap();
    if q.len() == QUEUE {
        q.pop_front();
    }
    q.push_back(w);
}
