//! A simulated gateway's sim graph (DESIGN.md §5): a small AimDB instance
//! with one local record, `sim.power`, written by `.simulate()` from
//! revision 3's `impl Simulatable`. The gateway reads it with a reader and
//! hands each reading to its node.
//!
//! The node is a `FlashableNode` at the gateway's place, so a simulated
//! reading goes through the same firmware, send path and admission as a
//! visitor's phone. The simulation only decides the next value.

use aimdb_core::buffer::{BufferCfg, Reader};
use aimdb_core::AimDbBuilder;
use aimdb_data_contracts::{Key, RandomWalkParams, SimProfile, SimulatableRegistrarExt};
use aimdb_wasm_adapter::WasmAdapter;
use contracts_r3::PowerReadingV2;
use live_graphs::wasm::{rt, spawn, Running};
use live_graphs::{buf, Built};
use rand::rngs::SmallRng;

/// The sim graph's one record. Local: no link, never on the bus.
const SIM_RECORD: &str = "sim.power";

/// Builds and starts the sim graph, and a reader on its record. The reader
/// is taken before the graph runs, so it sees the first reading too.
pub async fn start(
    interval_ms: u64,
    params: RandomWalkParams,
    rng: SmallRng,
) -> (Running, Reader<PowerReadingV2>) {
    let key = || Key::<PowerReadingV2>::new(SIM_RECORD);
    let mut b = AimDbBuilder::new().runtime(rt());
    b.configure(key(), |r| {
        buf::<WasmAdapter, _, _>(r, BufferCfg::SpmcRing { capacity: 8 }).simulate(
            SimProfile {
                interval_ms,
                params,
            },
            rng,
        );
    });
    let (db, runner) = b.build().await.expect("sim graph");
    let reader = db.subscribe(key()).expect("sim record");
    let running = spawn(Built {
        db,
        runner,
        plugs: Vec::new(),
    });
    (running, reader)
}

/// The simulated reading in whole watts, as a node sends it. The impl only
/// produces whole watts inside `u16`.
pub fn watts(v: &PowerReadingV2) -> u16 {
    u16::try_from(v.power_mw / 1000).unwrap_or(u16::MAX)
}
