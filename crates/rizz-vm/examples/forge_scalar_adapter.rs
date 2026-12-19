//! Practical host-adapter exercise for the shared Forge scalar contract.
//!
//! The transaction API is deliberately host-independent:
//!
//! - Windows/native document host: `begin` when a focused control gesture
//!   starts; apply each `change` for live draft preview without creating an
//!   undo entry; on `commit`, publish/apply one undoable edit only when
//!   `changed` is true; on `cancel`, restore and repaint without publishing a
//!   new edit solely for the cancellation.
//! - Plugin host: map `begin`/`change`/`commit` to the host parameter gesture
//!   lifecycle (`beginEdit`, repeated `performEdit`, then `endEdit`) using the
//!   consumer-owned stable parameter ID and `control().normalized()` as the
//!   host-normalized value. Plugin gesture APIs generally have no cancel
//!   callback, so `cancel` means perform the restored value before `endEdit`.
//!
//! Checked-in host integration, stable host parameter IDs, undo ownership and
//! renderer event routing remain with each consumer.

use rizz_core::{DeviceId, TrackId};
use rizz_vm::forge::control::{Gesture, ScalarControl, ScalarGestureEnd, ScalarTransaction};
use rizz_vm::forge::{Draft, Target};
use serde_json::json;

const CONTROLS: [(&str, &str); 3] = [
    ("filter1.cutoff", "Cutoff"),
    ("osc1.pos", "Position"),
    ("filter1.mode", "Mode"),
];

fn main() -> Result<(), String> {
    let target = Target {
        track: TrackId::new(),
        slot: DeviceId::new(),
        revision: 1,
    };
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;

    println!("Forge scalar adapter exercise");
    for (key, caption) in CONTROLS {
        let mut tx = ScalarTransaction::begin(&draft, key)
            .ok_or_else(|| format!("Missing Forge control: {key}"))?;
        println!(
            "begin {key}: caption={caption:?} role={:?} value={:?} normalized={:.6} step={:.6}",
            tx.control().role(),
            tx.control().readout(),
            tx.control().normalized(),
            tx.control().normalized_step()
        );

        let displayed = tx.control().readout();
        let text_changed = tx.change(&mut draft, Gesture::Type(displayed))?;
        println!("change {key}: displayed-text no-op mutated={text_changed}");

        let step_changed = tx.change(&mut draft, Gesture::Step(1.))?;
        println!(
            "change {key}: canonical keyboard/accessibility step mutated={step_changed} value={:?} normalized={:.6}",
            tx.control().readout(),
            tx.control().normalized()
        );
        match tx.commit(&mut draft)? {
            ScalarGestureEnd::Commit { changed } => {
                println!("commit {key}: changed={changed}");
            }
            ScalarGestureEnd::Cancel { .. } => unreachable!(),
        }

        let before_cancel = draft
            .value(key)
            .ok_or_else(|| format!("Missing Forge value: {key}"))?;
        let mut tx = ScalarTransaction::begin(&draft, key)
            .ok_or_else(|| format!("Missing Forge control: {key}"))?;
        tx.change(&mut draft, Gesture::Step(1.))?;
        match tx.cancel(&mut draft)? {
            ScalarGestureEnd::Cancel { restored } => {
                let restored_value = draft
                    .value(key)
                    .ok_or_else(|| format!("Missing Forge value: {key}"))?;
                println!(
                    "cancel {key}: restored={restored} baseline_restored={} value={:?}",
                    restored_value == before_cancel,
                    control_readout(&draft, key)
                );
            }
            ScalarGestureEnd::Commit { .. } => unreachable!(),
        }
    }

    println!(
        "host mapping: Windows=native undo/apply owns commit; Plugin=consumer-owned stable parameter ID plus beginEdit/performEdit/endEdit"
    );
    Ok(())
}

fn control_readout(draft: &Draft, key: &str) -> String {
    ScalarControl::bind(draft, key)
        .map(|control| control.readout())
        .unwrap_or_else(|| "<missing>".into())
}
