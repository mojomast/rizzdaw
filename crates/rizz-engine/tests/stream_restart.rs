//! E13: offline model of stream loss/restart with an in-flight plan.
mod common;

use common::*;
use rizz_core::{Ticks, engine_api::EngineCommandSink, engine_api::TransportCmd};
use rizz_engine::{Engine, EngineHandle, RenderPlan, alloc_guard};
use std::sync::Arc;

const BLOCK: usize = 64;

fn guarded_block(engine: &mut Engine) -> (Vec<f32>, Vec<f32>, u64) {
    let (mut l, mut r) = (vec![1.; BLOCK], vec![1.; BLOCK]);
    let ((), calls) = alloc_guard::count_allocations(|| {
        let mut out: [&mut [f32]; 2] = [&mut l, &mut r];
        engine.process_block(&mut out, BLOCK);
    });
    (l, r, calls)
}

fn submit(handle: &mut EngineHandle, plan: Arc<RenderPlan>) -> u64 {
    let generation = plan.generation();
    handle.submit_plan(plan).unwrap();
    generation
}

fn constant_project() -> Proj {
    let mut p = Proj::new();
    let media = p.mono(dc(0.5, 48_000));
    p.add_track(track(vec![clip(media, 0, 2 * BEAT)]));
    p
}

#[test]
fn loss_restart_hides_stale_acknowledgements_and_recovers_in_bounded_callbacks() {
    assert!(alloc_guard::is_installed());
    let mut heap_calls = 0;
    let p = constant_project();

    let old_parts = Engine::create(cfg(BLOCK)).unwrap();
    let (mut old_engine, mut old_handle) = (old_parts.engine, old_parts.handle);
    let new_parts = Engine::create(cfg(BLOCK)).unwrap();
    let (mut new_engine, mut new_handle) = (new_parts.engine, new_parts.handle);

    let active = submit(&mut old_handle, Arc::new(p.compile(BLOCK)));
    old_handle.transport(TransportCmd::Play).unwrap();
    let (l, r, calls) = guarded_block(&mut old_engine);
    heap_calls += calls;
    assert_eq!(old_handle.installed_generation(), Some(active));
    assert_eq!(old_engine.position_samples(), BLOCK as i64);
    assert!(l.iter().chain(&r).any(|&x| x != 0.));

    // A replacement candidate is in flight in the retired stream's plan queue.
    // The host retains the Arc, as the application does with its current plan,
    // but no callback consumes it before loss.
    let in_flight = Arc::new(p.compile(BLOCK));
    let replacement_generation = in_flight.generation();
    old_handle.submit_plan(Arc::clone(&in_flight)).unwrap();
    assert_eq!(old_handle.installed_generation(), Some(active));

    let seek = Ticks(BEAT);
    old_handle.transport(TransportCmd::Seek(seek)).unwrap();
    let before_loss_position = old_engine.position_samples();
    let (cursor, resume) = old_engine.into_rate_change_transport(&mut new_engine);
    assert_eq!(before_loss_position, BLOCK as i64);
    assert_eq!(cursor, seek);
    assert!(resume, "a normal rate replacement would resume");

    // Dropping the retired consumer abandons the old producer. Even though the
    // old receipt acknowledged `active`, reading the stale handle must now fail
    // closed rather than attribute that generation to the fresh stream.
    assert_eq!(old_handle.installed_generation(), None);
    assert_eq!(new_handle.installed_generation(), None);

    // Loss policy is deliberately conservative: restore the musical cursor but
    // do not resume. Before any plan exists the seek is deferred, and this
    // first fresh callback is exactly silent.
    new_handle.transport(TransportCmd::Seek(cursor)).unwrap();
    new_handle.transport(TransportCmd::Stop).unwrap();
    let (l, r, calls) = guarded_block(&mut new_engine);
    heap_calls += calls;
    assert_eq!(new_handle.installed_generation(), None);
    assert_eq!(new_engine.position_samples(), 0);
    assert!(l.iter().chain(&r).all(|&x| x == 0.));

    // Re-submitting the in-flight plan must not acknowledge it until a
    // completed callback. Installation and the deferred seek complete in one
    // bounded callback while the fresh stream remains stopped and silent.
    submit(&mut new_handle, Arc::clone(&in_flight));
    assert_eq!(new_handle.installed_generation(), None);
    let (l, r, calls) = guarded_block(&mut new_engine);
    heap_calls += calls;
    assert_eq!(
        new_handle.installed_generation(),
        Some(replacement_generation)
    );
    assert_eq!(new_engine.position_samples(), 24_000);
    assert!(!new_engine.is_playing());
    assert!(l.iter().chain(&r).all(|&x| x == 0.));

    // Only the deliberate restart makes sound. One callback advances exactly
    // one block from the restored musical cursor.
    new_handle.transport(TransportCmd::Play).unwrap();
    let (l, r, calls) = guarded_block(&mut new_engine);
    heap_calls += calls;
    assert!(new_engine.is_playing());
    assert_eq!(new_engine.position_samples(), 24_000 + BLOCK as i64);
    assert!(l.iter().chain(&r).any(|&x| x != 0.));

    assert_eq!(heap_calls, 0);
    eprintln!(
        "stream_restart active={active} replacement={replacement_generation} cursor_ticks={} cursor_samples=24000 resume={resume} install_callbacks=1 restart_callbacks=1 pre_restart_peak=0 post_restart_peak={} heap_calls={heap_calls}",
        cursor.0,
        l.iter().chain(&r).fold(0f32, |a, &b| a.max(b.abs())),
    );
}
