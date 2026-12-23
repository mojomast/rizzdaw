//! E15: sustained retirement pressure at capacity 2 versus 8.
mod common;

use common::*;
use rizz_core::engine_api::EngineCommandSink;
use rizz_engine::{Engine, EngineConfig, alloc_guard};
use std::sync::{Arc, Weak};

const BLOCK: usize = 64;
const BATCHES: usize = 12;

struct Row {
    batch: usize,
    active_generation: Option<u64>,
    installed_generation: Option<u64>,
    retired_len: usize,
    held: bool,
    missed: u64,
    live: usize,
    freed: usize,
    popped_total: usize,
}

struct Scenario {
    rows: Vec<Row>,
    heap_calls: u64,
    final_live_after_drop: usize,
    final_weak_count: usize,
    popped: Vec<u64>,
}

fn submit_new(
    p: &Proj,
    handle: &mut rizz_engine::EngineHandle,
    weak: &mut Vec<(u64, Weak<rizz_engine::RenderPlan>)>,
) {
    let plan = Arc::new(p.compile(BLOCK));
    weak.push((plan.generation(), Arc::downgrade(&plan)));
    handle.submit_plan(plan).unwrap();
}

fn guarded_block(engine: &mut Engine, l: &mut [f32], r: &mut [f32]) -> u64 {
    let ((), calls) = alloc_guard::count_allocations(|| {
        let mut out: [&mut [f32]; 2] = [&mut l[..], &mut r[..]];
        engine.process_block(&mut out, BLOCK);
    });
    calls
}

fn scenario(capacity: usize) -> Scenario {
    let mut config = EngineConfig::new(SR, BLOCK);
    config.plan_queue_capacity = 64;
    config.retire_queue_capacity = capacity;
    let parts = Engine::create(config).unwrap();
    let (mut engine, mut handle, mut retired) = (parts.engine, parts.handle, parts.retired);
    let p = Proj::new();
    let mut weak = Vec::new();
    let mut rows = Vec::new();
    let mut heap_calls = 0;
    let mut popped = Vec::new();
    let (mut l, mut r) = (vec![0.; BLOCK], vec![0.; BLOCK]);

    submit_new(&p, &mut handle, &mut weak);
    heap_calls += guarded_block(&mut engine, &mut l, &mut r);
    assert!(
        engine.active_plan().is_some(),
        "initial plan did not install"
    );

    for batch in 0..BATCHES {
        // Three same-boundary candidates make two skip losers and one winner;
        // repeated batches sustain pressure without unbounded submission.
        for _ in 0..3 {
            submit_new(&p, &mut handle, &mut weak);
        }
        heap_calls += guarded_block(&mut engine, &mut l, &mut r);
        // Deliberately stall the consumer for five batches, then permit only
        // one pop per callback for seven batches. This alternating starvation
        // exercises repeated recovery rather than a single fill/drain event.
        if batch >= 5
            && let Some(plan) = retired.pop()
        {
            popped.push(plan.generation());
        }
        let live = weak.iter().filter(|(_, w)| w.strong_count() != 0).count();
        let freed = weak.len() - live;
        rows.push(Row {
            batch,
            active_generation: engine.active_plan().map(|p| p.generation()),
            installed_generation: handle.installed_generation(),
            retired_len: retired.len(),
            held: engine.has_held_plan(),
            missed: handle.status().snapshot().missed_plan_count,
            live,
            freed,
            popped_total: popped.len(),
        });
    }

    // Final controlled drain on the control side. Audio callbacks have already
    // been allocation-guarded; these pops are the permitted non-RT frees.
    while let Some(plan) = retired.pop() {
        popped.push(plan.generation());
        drop(plan);
    }
    let final_weak_count = weak.len();
    drop(handle);
    drop(engine);
    let final_live_after_drop = weak.iter().filter(|(_, w)| w.strong_count() != 0).count();
    Scenario {
        rows,
        heap_calls,
        final_live_after_drop,
        final_weak_count,
        popped,
    }
}

fn print_scenario(capacity: usize, scenario: &Scenario) {
    let max_retired = scenario.rows.iter().map(|r| r.retired_len).max().unwrap();
    let max_live = scenario.rows.iter().map(|r| r.live).max().unwrap();
    let held_rows = scenario.rows.iter().filter(|r| r.held).count();
    let final_row = scenario.rows.last().unwrap();
    eprintln!(
        "retirement_capacity capacity={capacity} batches={BATCHES} candidates={} max_retired_len={max_retired} held_rows={held_rows} max_live={max_live} final_active={:?} final_installed={:?} final_retired_len={} final_missed={} final_live={} final_freed={} popped_total={} unique_popped={} heap_calls={} final_live_after_drop={}",
        scenario.final_weak_count,
        final_row.active_generation,
        final_row.installed_generation,
        final_row.retired_len,
        final_row.missed,
        final_row.live,
        final_row.freed,
        scenario.popped.len(),
        scenario
            .popped
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        scenario.heap_calls,
        scenario.final_live_after_drop,
    );
    for row in &scenario.rows {
        eprintln!(
            "retirement_capacity_row capacity={capacity} batch={} active={:?} installed={:?} retired_len={} held={} missed={} live={} freed={} popped_total={}",
            row.batch,
            row.active_generation,
            row.installed_generation,
            row.retired_len,
            row.held,
            row.missed,
            row.live,
            row.freed,
            row.popped_total,
        );
    }
}

#[test]
fn capacity_two_and_eight_bound_retained_generations_without_callback_frees() {
    assert!(alloc_guard::is_installed());
    let two = scenario(2);
    let eight = scenario(8);
    print_scenario(2, &two);
    print_scenario(8, &eight);
    assert_eq!(
        two.heap_calls, 0,
        "capacity-2 callback allocation/free count"
    );
    assert_eq!(
        eight.heap_calls, 0,
        "capacity-8 callback allocation/free count"
    );
    assert_eq!(two.final_live_after_drop, 0);
    assert_eq!(eight.final_live_after_drop, 0);
    assert_eq!(two.rows.len(), BATCHES);
    assert_eq!(eight.rows.len(), BATCHES);
    assert!(
        two.rows.iter().any(|r| r.held),
        "capacity 2 never entered the holding slot"
    );
    assert!(
        two.rows.iter().map(|r| r.retired_len).max().unwrap() <= 2,
        "capacity-2 retire ring exceeded capacity"
    );
    assert!(
        eight.rows.iter().map(|r| r.retired_len).max().unwrap() <= 8,
        "capacity-8 retire ring exceeded capacity"
    );
    assert!(
        two.rows.iter().any(|r| r.missed > 0),
        "capacity 2 did not count retirement stalls"
    );
    let first_held = |rows: &[Row]| rows.iter().find(|r| r.held).unwrap().batch;
    assert!(
        first_held(&eight.rows) > first_held(&two.rows),
        "capacity 8 did not delay the first holding stall"
    );
    assert!(
        eight.rows.last().unwrap().active_generation > two.rows.last().unwrap().active_generation,
        "capacity 8 did not install newer generations before sustained starvation"
    );
}
