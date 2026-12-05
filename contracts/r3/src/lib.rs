#![no_std]
//! Revision 3 of `power_reading`. Keeps every shape of revision 2, byte for
//! byte: the same @1 and @2, the same migration, the same `aimdb.lock`. It
//! adds one capability, a dev-only [`Simulatable`] impl for @2 behind the
//! non-default `simulatable` feature, which the demo's simulated fleet runs
//! (DESIGN.md §5). Adding a capability does not change the wire format.
//!
//! The impl lives here, not in revision 2, because a trait impl must sit in
//! the crate that defines the type, and revision 2 is immutable.
//!
//! [`Simulatable`]: https://docs.rs/aimdb-data-contracts/latest/aimdb_data_contracts/trait.Simulatable.html
//!
//! Immutable once merged.

use aimdb_data_contracts::{migration_chain, MigrationError, MigrationStep, SchemaType};
use serde::{Deserialize, Serialize};

/// The current version.
pub type PowerReading = PowerReadingV2;

/// power_reading@1, unchanged from revision 1: whole watts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PowerReadingV1 {
    pub channel: u8,
    /// Unix seconds.
    pub sample_s: u64,
    pub seq: u32,
    /// Whole watts. Zero is a valid reading; a missing sample is no value.
    pub power_w: u16,
}
impl SchemaType for PowerReadingV1 {
    const NAME: &'static str = "power_reading";
    const VERSION: u32 = 1;
}

/// power_reading@2: milliwatts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PowerReadingV2 {
    pub channel: u8,
    /// Unix seconds.
    pub sample_s: u64,
    pub seq: u32,
    pub power_mw: u32,
}
impl SchemaType for PowerReadingV2 {
    const NAME: &'static str = "power_reading";
    const VERSION: u32 = 2;
}

pub struct PowerReadingV1ToV2;
impl MigrationStep for PowerReadingV1ToV2 {
    type Older = PowerReadingV1;
    type Newer = PowerReadingV2;
    const FROM_VERSION: u32 = 1;
    const TO_VERSION: u32 = 2;
    /// Widen, then multiply: u16::MAX W is 65 535 000 mW, inside u32.
    fn up(v: PowerReadingV1) -> Result<PowerReadingV2, MigrationError> {
        Ok(PowerReadingV2 {
            channel: v.channel,
            sample_s: v.sample_s,
            seq: v.seq,
            power_mw: u32::from(v.power_w) * 1000,
        })
    }
    /// Rounds to whole watts; refuses a value @1 cannot carry.
    fn down(v: PowerReadingV2) -> Result<PowerReadingV1, MigrationError> {
        let w = (u64::from(v.power_mw) + 500) / 1000;
        let power_w = u16::try_from(w).map_err(|_| {
            MigrationError::ConversionFailed("power out of range for power_reading@1")
        })?;
        Ok(PowerReadingV1 {
            channel: v.channel,
            sample_s: v.sample_s,
            seq: v.seq,
            power_w,
        })
    }
}

aimdb_data_contracts::catalog! { contracts: [PowerReadingV1, PowerReadingV2], helpers: [] }
migration_chain! {
    type Current = PowerReadingV2;
    steps { PowerReadingV1ToV2: PowerReadingV1 => PowerReadingV2 }
}

#[cfg(feature = "simulatable")]
mod sim {
    use super::PowerReadingV2;
    use aimdb_data_contracts::{RandomWalkParams, Simulatable};
    use rand::RngExt;

    /// A gateway's load wanders around `base` watts. Readings are whole
    /// watts (a multiple of 1000 mW), so every firmware, @1 included, can
    /// carry them unchanged.
    impl Simulatable for PowerReadingV2 {
        type Params = RandomWalkParams;

        fn simulate<R: rand::Rng>(
            p: &RandomWalkParams,
            prev: Option<&Self>,
            rng: &mut R,
            timestamp_ms: u64,
        ) -> Self {
            let last_w = prev.map_or(p.base, |v| f64::from(v.power_mw) / 1000.0);
            let step = (rng.random::<f64>() * 2.0 - 1.0) * p.variation * p.step;
            let w = (last_w + step + p.trend)
                .clamp(p.base - p.variation, p.base + p.variation)
                .clamp(0.0, f64::from(u16::MAX));
            // Round half up; `f64::round` needs std, and `w` is never negative.
            let w = (w + 0.5) as u32;
            Self {
                channel: 1,
                sample_s: timestamp_ms / 1000,
                seq: prev.map_or(0, |v| v.seq.wrapping_add(1)),
                power_mw: w * 1000,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A revision never changes a shape an earlier revision locked, and
    /// this one adds none: its lock is revision 2's, byte for byte.
    #[test]
    fn keeps_every_shape_of_r2() {
        let r2 = include_str!("../../r2/aimdb.lock");
        let r3 = include_str!("../aimdb.lock");
        for entry in r2.split("[[contract]]").skip(1) {
            assert!(
                r3.contains(entry.trim_end()),
                "r3 dropped or changed:{entry}"
            );
        }
        assert_eq!(r3, r2, "r3 adds a capability, not a shape");
    }

    /// The fleet's readings: inside `base ± variation`, whole watts, and
    /// `seq` counting up from 0.
    #[cfg(feature = "simulatable")]
    #[test]
    fn simulated_readings_are_whole_watts_in_bounds() {
        use aimdb_data_contracts::{RandomWalkParams, Simulatable};
        use rand::SeedableRng;
        let p = RandomWalkParams {
            base: 320.0,
            variation: 80.0,
            trend: 0.0,
            step: 0.2,
        };
        let mut rng = rand::rngs::SmallRng::seed_from_u64(7);
        let mut prev: Option<PowerReadingV2> = None;
        let mut seen = [u32::MAX, 0];
        for i in 0..1000u32 {
            let v = PowerReadingV2::simulate(&p, prev.as_ref(), &mut rng, 1_000 * u64::from(i));
            assert_eq!(v.power_mw % 1000, 0, "whole watts: {v:?}");
            assert!(
                (240_000..=400_000).contains(&v.power_mw),
                "in bounds: {v:?}"
            );
            assert_eq!(v.seq, i, "{v:?}");
            assert_eq!(v.sample_s, u64::from(i));
            // Every simulated reading is one @1 can carry unchanged.
            let back = PowerReadingV1ToV2::down(v.clone()).unwrap();
            assert_eq!(u32::from(back.power_w) * 1000, v.power_mw);
            seen = [seen[0].min(v.power_mw), seen[1].max(v.power_mw)];
            prev = Some(v);
        }
        assert!(seen[1] - seen[0] >= 40_000, "it wanders: {seen:?}");
    }

    fn v1(w: u16) -> PowerReadingV1 {
        PowerReadingV1 {
            channel: 1,
            sample_s: 0,
            seq: 0,
            power_w: w,
        }
    }

    fn v2(mw: u32) -> PowerReadingV2 {
        PowerReadingV2 {
            channel: 1,
            sample_s: 0,
            seq: 0,
            power_mw: mw,
        }
    }

    #[test]
    fn watts_widen_before_multiplying() {
        let up = |w| PowerReadingV1ToV2::up(v1(w)).unwrap().power_mw;
        assert_eq!(up(383), 383_000);
        assert_eq!(up(0), 0);
        assert_eq!(up(u16::MAX), 65_535_000);
    }

    #[test]
    fn milliwatts_round_to_whole_watts_or_refuse() {
        let down = |mw| PowerReadingV1ToV2::down(v2(mw)).map(|v| v.power_w).ok();
        assert_eq!(down(326_000), Some(326));
        assert_eq!(down(326_499), Some(326));
        assert_eq!(down(326_500), Some(327));
        assert!(down(65_535_500).is_none());
    }
}
