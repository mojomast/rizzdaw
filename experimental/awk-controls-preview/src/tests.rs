//! End-to-end headless Rune runtime tests for the AWK01 plugin knob panel.
//!
//! Every test drives the real view through `rune::Runtime` using pointer and
//! keyboard events and asserts on the recorded host [`Intent`] stream as well
//! as visible UI state and geometry.

use rune::{Env, Key, KeyEvent, Mods, PhysicalInput, PointerButton, Runtime};

use crate::awk_controls::inspector::InspectorHost;
use crate::awk_controls::interaction::{
    Address, ContextMenuState, MenuAction, StepKey, knob_key, parse_typed_value,
};
use crate::awk_controls::{EffectStatus, Intent, ParamSnapshot};
use crate::mock_host::{EffectId, kicknull_ids};
use crate::{MIN_ARRANGE_H, Preview, view};

fn runtime_sized(w: f32, h: f32) -> Runtime<Preview> {
    let mut rt = Runtime::new(Preview::default(), view, (w, h), Env::new(true, 1.0));
    rt.frame(0.016);
    rt.settle_all();
    rt.frame(0.016);
    rt
}

fn runtime() -> Runtime<Preview> {
    runtime_sized(1280.0, 820.0)
}

fn tap_key(rt: &mut Runtime<Preview>, key: Key, mods: Mods) {
    let ev = KeyEvent { key, mods };
    rt.key(ev.clone());
    rt.key_up(ev);
    rt.frame(0.016);
}

fn type_text(rt: &mut Runtime<Preview>, text: &str) {
    for ch in text.chars() {
        tap_key(rt, Key::Text(ch.to_string()), Mods::default());
    }
}

fn set_mods(rt: &mut Runtime<Preview>, mods: Mods) {
    rt.physical_input(PhysicalInput::Modifiers(mods));
}

fn find_el(rt: &Runtime<Preview>, key: &str) -> rune::ElementInfo {
    rt.elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
        .unwrap_or_else(|| panic!("expected element with key `{key}`"))
}

fn text_of(rt: &Runtime<Preview>, key: &str) -> String {
    let el = find_el(rt, key);
    el.text
        .or(el.label)
        .unwrap_or_else(|| panic!("element `{key}` had no text or label"))
}

fn kicknull_addr(rt: &Runtime<Preview>, param: u32) -> Address {
    rt.state
        .host
        .snapshot()
        .expect("KickNull snapshot present")
        .address(param)
}

fn assert_set_intent(intent: &Intent, expected_addr: Address, expected_val: f64, tol: f64) {
    match intent {
        Intent::Set { at, normalized } => {
            assert_eq!(*at, expected_addr, "Set address mismatch");
            assert!(
                (*normalized - expected_val).abs() < tol,
                "expected Set {expected_val}, got {normalized}"
            );
        }
        other => panic!("expected Intent::Set, got {other:?}"),
    }
}

fn assert_cancel_intent(intent: &Intent, expected_addr: Address, expected_restore: f64) {
    match intent {
        Intent::Cancel { at, restore } => {
            assert_eq!(*at, expected_addr, "Cancel address mismatch");
            assert!(
                (*restore - expected_restore).abs() < 1e-6,
                "expected Cancel restore {expected_restore}, got {restore}"
            );
        }
        other => panic!("expected Intent::Cancel, got {other:?}"),
    }
}

#[test]
fn search_filters_by_name_module_and_parameter_id() {
    let mut rt = runtime();

    // All 6 KickNull parameters start visible.
    assert!(rt.find(&knob_key(kicknull_ids::AMOUNT)).is_some());
    assert!(rt.find(&knob_key(kicknull_ids::LOOKAHEAD)).is_some());
    assert!(rt.find(&knob_key(kicknull_ids::BYPASS)).is_some());

    // Search by parameter name.
    rt.click("awk-search");
    type_text(&mut rt, "Lookahead");
    rt.frame(0.016);
    assert!(rt.find(&knob_key(kicknull_ids::LOOKAHEAD)).is_some());
    assert!(rt.find(&knob_key(kicknull_ids::AMOUNT)).is_none());
    assert!(rt.find(&knob_key(kicknull_ids::BYPASS)).is_none());

    // Clear and search by module ("Duck").
    rt.click("awk-search-clear");
    rt.click("awk-search");
    type_text(&mut rt, "duck");
    rt.frame(0.016);
    assert!(rt.find(&knob_key(kicknull_ids::AMOUNT)).is_some());
    assert!(rt.find(&knob_key(kicknull_ids::MODE_SHAPE)).is_some());
    assert!(rt.find(&knob_key(kicknull_ids::MODE_CURVE)).is_some());
    assert!(rt.find(&knob_key(kicknull_ids::LOOKAHEAD)).is_none());

    // Clear and search by numeric parameter ID.
    rt.click("awk-search-clear");
    rt.click("awk-search");
    type_text(&mut rt, "3327647");
    rt.frame(0.016);
    assert!(rt.find(&knob_key(kicknull_ids::LOOKAHEAD)).is_some());
    assert!(rt.find(&knob_key(kicknull_ids::AMOUNT)).is_none());

    // Search never emits host parameter intents.
    assert!(rt.state.host.recorded_intents().is_empty());
}

#[test]
fn pin_unpin_reorders_first_and_persists_per_instance() {
    let mut rt = runtime();
    assert!(rt.find("awk-sec-pinned").is_none());

    // Right-click Lookahead and pin it.
    let (lx, ly) = rt.find(&knob_key(kicknull_ids::LOOKAHEAD)).unwrap();
    rt.secondary_down(lx, ly);
    rt.secondary_up(lx, ly);
    rt.frame(0.016);
    rt.click("awk-ctx-pin");
    rt.frame(0.016);

    assert!(
        rt.find("awk-sec-pinned").is_some(),
        "Pinned section mounted"
    );
    let pinned_sec = find_el(&rt, "awk-sec-pinned");
    let duck_sec = find_el(&rt, "awk-sec-mod-0");
    assert!(
        pinned_sec.rect[1] < duck_sec.rect[1],
        "Pinned section must appear before module sections"
    );
    let lookahead = find_el(&rt, &knob_key(kicknull_ids::LOOKAHEAD));
    let amount = find_el(&rt, &knob_key(kicknull_ids::AMOUNT));
    assert!(
        lookahead.rect[1] < amount.rect[1],
        "Pinned Lookahead knob must appear above unpinned Amount"
    );

    // Switch to Long list: KickNull's pin must not leak onto another instance.
    rt.click(EffectId::LongList.button_key());
    rt.frame(0.016);
    assert!(
        rt.find("awk-sec-pinned").is_none(),
        "Pins belong to a specific plugin instance"
    );

    // Switch back to KickNull: pin is still present.
    rt.click(EffectId::KickNull.button_key());
    rt.frame(0.016);
    assert!(
        rt.find("awk-sec-pinned").is_some(),
        "Pins persist when returning to the same plugin instance"
    );

    // Unpin via context menu.
    let (lx2, ly2) = rt.find(&knob_key(kicknull_ids::LOOKAHEAD)).unwrap();
    rt.secondary_down(lx2, ly2);
    rt.secondary_up(lx2, ly2);
    rt.frame(0.016);
    assert_eq!(text_of(&rt, "awk-ctx-pin"), "Unpin");
    rt.click("awk-ctx-pin");
    rt.frame(0.016);
    assert!(rt.find("awk-sec-pinned").is_none());

    // Pinning is local UI state and emits no host intents.
    assert!(rt.state.host.recorded_intents().is_empty());
}

#[test]
fn vertical_drag_raises_up_lowers_down_with_ctrl_ten_times_finer_and_no_mid_drag_jump() {
    let mut rt = runtime();
    let addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
    let (x, y) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();

    // Drag down 80 px from 0.8 -> 0.4 (200 px = full range).
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x, y + 80.0);
    rt.frame(0.016);
    rt.pointer_up(x, y + 80.0);
    rt.frame(0.016);

    let val_after_down = rt
        .state
        .host
        .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
        .unwrap();
    assert!(
        (val_after_down - 0.4).abs() < 1e-6,
        "dragging down lowers value from 0.8 to 0.4, got {val_after_down}"
    );
    let intents = rt.state.host.recorded_intents();
    assert!(matches!(intents.first(), Some(Intent::Begin { at, .. }) if *at == addr));
    assert!(matches!(intents.last(), Some(Intent::Commit { at }) if *at == addr));

    // Now start from 0.4, drag up 40 px coarse (+0.20 -> 0.60), hold Ctrl mid-drag
    // and drag up 40 px fine (+0.02 -> 0.62, 10x finer with ZERO jump), release
    // Ctrl mid-drag and drag up 20 px coarse (+0.10 -> 0.72, ZERO jump).
    rt.state.host.clear_recorded_intents();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);

    rt.pointer_move(x, y - 40.0);
    rt.frame(0.016);
    let v1 = rt
        .state
        .host
        .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
        .unwrap();
    assert!((v1 - 0.60).abs() < 1e-6, "coarse +40px => 0.60, got {v1}");

    set_mods(
        &mut rt,
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    rt.pointer_move(x, y - 80.0);
    rt.frame(0.016);
    let v2 = rt
        .state
        .host
        .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
        .unwrap();
    assert!(
        (v2 - 0.62).abs() < 1e-6,
        "Ctrl mid-drag +40px => +0.02 (10x finer, no jump), got {v2}"
    );

    set_mods(&mut rt, Mods::default());
    rt.pointer_move(x, y - 100.0);
    rt.frame(0.016);
    let v3 = rt
        .state
        .host
        .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
        .unwrap();
    assert!(
        (v3 - 0.72).abs() < 1e-6,
        "releasing Ctrl mid-drag +20px => +0.10 (no jump), got {v3}"
    );

    rt.pointer_up(x, y - 100.0);
    rt.frame(0.016);

    let recorded = rt.state.host.recorded_intents();
    assert_eq!(recorded.len(), 5, "Begin + 3 Sets + Commit: {recorded:?}");
    assert!(matches!(recorded[0], Intent::Begin { at, .. } if at == addr));
    assert_set_intent(&recorded[1], addr, 0.60, 1e-6);
    assert_set_intent(&recorded[2], addr, 0.62, 1e-6);
    assert_set_intent(&recorded[3], addr, 0.72, 1e-6);
    assert!(matches!(recorded[4], Intent::Commit { at } if at == addr));
}

#[test]
fn drag_rests_briefly_at_default_and_shift_skips_detent() {
    let mut rt = runtime();
    // Long list param 10_000 is continuous, starts at 0.4, default 0.5.
    rt.click(EffectId::LongList.button_key());
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();

    let pid = 10_000_u32;
    let (x, y) = rt.find(&knob_key(pid)).unwrap();

    // Drag up 20 px (+0.10 -> reaches 0.50 default), then 6 px more (< 12 px detent escape):
    // must rest at 0.50.
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x, y - 20.0);
    rt.frame(0.016);
    assert!((rt.state.host.param_value(EffectId::LongList, pid).unwrap() - 0.50).abs() < 1e-6);

    let count_at_default = rt.state.host.recorded_intents().len();
    rt.pointer_move(x, y - 26.0);
    rt.frame(0.016);
    assert!(
        (rt.state.host.param_value(EffectId::LongList, pid).unwrap() - 0.50).abs() < 1e-6,
        "drag must rest at default within detent travel"
    );
    assert_eq!(
        rt.state.host.recorded_intents().len(),
        count_at_default,
        "resting in detent must not emit redundant Set intents"
    );

    // Drag another 12 px up (18 px past default -> breaks out of 12 px detent).
    rt.pointer_move(x, y - 38.0);
    rt.frame(0.016);
    let broken_out = rt.state.host.param_value(EffectId::LongList, pid).unwrap();
    assert!(
        broken_out > 0.51,
        "continued drag must break past default detent, got {broken_out}"
    );
    rt.pointer_up(x, y - 38.0);
    rt.frame(0.016);

    // Now set back to 0.4 and drag up 26 px with Shift held: detent is disabled,
    // so it passes straight through 0.50 to 0.53.
    rt.update(|s, _| s.apply_outside_change(pid, 0.4));
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();

    set_mods(
        &mut rt,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x, y - 26.0);
    rt.frame(0.016);
    rt.pointer_up(x, y - 26.0);
    set_mods(&mut rt, Mods::default());
    rt.frame(0.016);

    let with_shift = rt.state.host.param_value(EffectId::LongList, pid).unwrap();
    assert!(
        (with_shift - 0.53).abs() < 1e-6,
        "Shift must disable default detent (expected 0.53, got {with_shift})"
    );
}

#[test]
fn alt_left_click_and_middle_click_reset_to_default_in_one_undo_step() {
    let mut rt = runtime();
    let addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
    let (x, y) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();

    // KickNull Amount starts at 0.8 with default 1.0. Alt+left-click resets in one undo step.
    set_mods(
        &mut rt,
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    set_mods(&mut rt, Mods::default());
    rt.frame(0.016);

    assert_eq!(
        rt.state
            .host
            .param_value(EffectId::KickNull, kicknull_ids::AMOUNT),
        Some(1.0)
    );
    let intents = rt.state.host.recorded_intents();
    assert_eq!(
        intents.len(),
        3,
        "Alt+click resets in Begin/Set/Commit: {intents:?}"
    );
    assert!(matches!(intents[0], Intent::Begin { at, .. } if at == addr));
    assert_set_intent(&intents[1], addr, 1.0, 1e-9);
    assert!(matches!(intents[2], Intent::Commit { at } if at == addr));

    // Change Amount to 0.35 from outside, then middle-click to reset to 1.0.
    rt.update(|s, _| s.apply_outside_change(kicknull_ids::AMOUNT, 0.35));
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();

    rt.pointer_move(x, y);
    rt.button_down(x, y, PointerButton::Middle);
    rt.button_up(x, y, PointerButton::Middle);
    rt.frame(0.016);

    assert_eq!(
        rt.state
            .host
            .param_value(EffectId::KickNull, kicknull_ids::AMOUNT),
        Some(1.0)
    );
    let mid_intents = rt.state.host.recorded_intents();
    assert_eq!(
        mid_intents.len(),
        3,
        "Middle-click resets in Begin/Set/Commit: {mid_intents:?}"
    );
    assert!(matches!(mid_intents[0], Intent::Begin { at, .. } if at == addr));
    assert_set_intent(&mid_intents[1], addr, 1.0, 1e-9);
    assert!(matches!(mid_intents[2], Intent::Commit { at } if at == addr));
}

#[test]
fn context_menu_opens_from_right_click_and_keyboard_and_copy_paste_works() {
    let mut rt = runtime();
    let (ax, ay) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();

    // Right-click Amount -> open menu with all 5 items and copy its value (0.8).
    rt.secondary_down(ax, ay);
    rt.secondary_up(ax, ay);
    rt.frame(0.016);
    assert!(rt.find("awk-ctx-menu").is_some());
    assert!(rt.find("awk-ctx-type").is_some());
    assert!(rt.find("awk-ctx-reset").is_some());
    assert!(rt.find("awk-ctx-copy").is_some());
    assert!(rt.find("awk-ctx-paste").is_some());
    assert!(rt.find("awk-ctx-pin").is_some());

    rt.click("awk-ctx-copy");
    rt.frame(0.016);
    assert!(rt.find("awk-ctx-menu").is_none());
    assert!(rt.state.host.recorded_intents().is_empty());

    // Focus Lookahead and open the menu from the keyboard (ContextMenu key), then Paste.
    let lookahead_key = knob_key(kicknull_ids::LOOKAHEAD);
    rt.update(move |_s, tx| tx.focus(lookahead_key.clone(), true));
    rt.frame(0.016);
    tap_key(&mut rt, Key::ContextMenu, Mods::default());
    assert!(
        rt.find("awk-ctx-menu").is_some(),
        "ContextMenu key must open the parameter menu"
    );

    let lookahead_addr = kicknull_addr(&rt, kicknull_ids::LOOKAHEAD);
    rt.click("awk-ctx-paste");
    rt.frame(0.016);

    assert!(
        (rt.state
            .host
            .param_value(EffectId::KickNull, kicknull_ids::LOOKAHEAD)
            .unwrap()
            - 0.8)
            .abs()
            < 1e-6
    );
    let intents = rt.state.host.recorded_intents();
    assert_eq!(
        intents.len(),
        3,
        "Paste emits Begin/Set/Commit: {intents:?}"
    );
    assert!(matches!(intents[0], Intent::Begin { at, .. } if at == lookahead_addr));
    assert_set_intent(&intents[1], lookahead_addr, 0.8, 1e-6);
    assert!(matches!(intents[2], Intent::Commit { at } if at == lookahead_addr));
}

#[test]
fn type_in_value_accepts_percent_and_unit_interval_and_refuses_units() {
    let mut rt = runtime();
    let addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
    let key = knob_key(kicknull_ids::AMOUNT);

    // Open via Enter key on focused knob, enter "50%", submit.
    rt.update(move |_s, tx| tx.focus(key.clone(), true));
    rt.frame(0.016);
    tap_key(&mut rt, Key::Enter, Mods::default());
    assert!(rt.find("awk-type-input").is_some());
    type_text(&mut rt, "50%");
    tap_key(&mut rt, Key::Enter, Mods::default());

    assert!(rt.find("awk-type-dialog").is_none());
    assert!(
        (rt.state
            .host
            .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
            .unwrap()
            - 0.5)
            .abs()
            < 1e-6
    );
    let intents = rt.state.host.recorded_intents();
    assert_eq!(intents.len(), 3);
    assert!(matches!(intents[0], Intent::Begin { at, .. } if at == addr));
    assert_set_intent(&intents[1], addr, 0.5, 1e-6);
    assert!(matches!(intents[2], Intent::Commit { at } if at == addr));

    // Open via menu, enter "0.25", submit.
    rt.state.host.clear_recorded_intents();
    let (ax, ay) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();
    rt.secondary_down(ax, ay);
    rt.secondary_up(ax, ay);
    rt.frame(0.016);
    rt.click("awk-ctx-type");
    rt.frame(0.016);
    type_text(&mut rt, "0.25");
    tap_key(&mut rt, Key::Enter, Mods::default());

    assert!(
        (rt.state
            .host
            .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
            .unwrap()
            - 0.25)
            .abs()
            < 1e-6
    );
    assert_eq!(rt.state.host.recorded_intents().len(), 3);

    // Open again, enter "-6 dB" (unit not supported by host yet): refused with clear
    // error message and ZERO intents emitted.
    rt.state.host.clear_recorded_intents();
    tap_key(&mut rt, Key::Enter, Mods::default());
    type_text(&mut rt, "-6 dB");
    tap_key(&mut rt, Key::Enter, Mods::default());

    assert!(
        rt.find("awk-type-dialog").is_some(),
        "dialog stays open on refusal"
    );
    let err_msg = text_of(&rt, "awk-type-error");
    assert!(
        err_msg.contains("-6 dB") && err_msg.to_ascii_lowercase().contains("unit"),
        "clear refusal message expected, got: {err_msg}"
    );
    assert!(
        rt.state.host.recorded_intents().is_empty(),
        "refused typed value must emit zero intents"
    );

    // Escape closes dialog without emitting anything.
    tap_key(&mut rt, Key::Escape, Mods::default());
    assert!(rt.find("awk-type-dialog").is_none());
    assert!(rt.state.host.recorded_intents().is_empty());
}

#[test]
fn escape_during_drag_and_keyboard_hold_cancels_and_restores_starting_value() {
    let mut rt = runtime();
    let addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
    let (x, y) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();

    // Pointer drag down from 0.8 -> 0.5, then Escape cancels and restores 0.8.
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x, y + 60.0);
    rt.frame(0.016);
    assert!(
        (rt.state
            .host
            .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
            .unwrap()
            - 0.5)
            .abs()
            < 1e-6
    );
    tap_key(&mut rt, Key::Escape, Mods::default());
    rt.pointer_up(x, y + 60.0);
    rt.frame(0.016);

    assert!(
        (rt.state
            .host
            .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
            .unwrap()
            - 0.8)
            .abs()
            < 1e-6,
        "Escape restores starting value"
    );
    let intents = rt.state.host.recorded_intents();
    assert_cancel_intent(intents.last().unwrap(), addr, 0.8);
    assert!(
        !intents.iter().any(|i| matches!(i, Intent::Commit { .. })),
        "cancelled drag must never emit Commit"
    );

    // Held keyboard gesture cancelled by Escape also restores starting value.
    rt.state.host.clear_recorded_intents();
    let key = knob_key(kicknull_ids::AMOUNT);
    rt.update(move |_s, tx| tx.focus(key.clone(), true));
    rt.frame(0.016);
    let down_ev = KeyEvent::from(Key::Down);
    rt.key(down_ev.clone());
    rt.frame(0.016);
    rt.key(down_ev.clone());
    rt.frame(0.016);
    tap_key(&mut rt, Key::Escape, Mods::default());
    rt.key_up(down_ev);
    rt.frame(0.016);

    assert!(
        (rt.state
            .host
            .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
            .unwrap()
            - 0.8)
            .abs()
            < 1e-6
    );
    let k_intents = rt.state.host.recorded_intents();
    assert_cancel_intent(k_intents.last().unwrap(), addr, 0.8);
    assert!(!k_intents.iter().any(|i| matches!(i, Intent::Commit { .. })));
}

#[test]
fn switching_instance_mid_drag_emits_single_cancel_then_zero_stale_writes() {
    let mut rt = runtime();
    let old_addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
    let (x, y) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();

    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x, y + 40.0);
    rt.frame(0.016);

    let before_switch = rt.state.host.recorded_intents().len();
    assert!(before_switch >= 2);

    // Switch effect while the pointer is still held down.
    rt.update(|s, _| s.select_effect(EffectId::LongList));
    rt.frame(0.016);

    // Keep dragging and then release the pointer after the switch.
    rt.pointer_move(x, y + 90.0);
    rt.frame(0.016);
    rt.pointer_up(x, y + 90.0);
    rt.frame(0.016);

    let after = &rt.state.host.recorded_intents()[before_switch..];
    assert_eq!(
        after.len(),
        1,
        "must emit exactly one Cancel and nothing more after switching instance: {after:?}"
    );
    assert!(matches!(
        after[0],
        Intent::Cancel { at, restore } if at == old_addr && (restore - 0.8).abs() < 1e-6
    ));
}

#[test]
fn removing_instance_mid_drag_emits_single_cancel_then_zero_stale_writes() {
    let mut rt = runtime();
    let old_addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
    let (x, y) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();

    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x, y + 40.0);
    rt.frame(0.016);

    let before_remove = rt.state.host.recorded_intents().len();

    // Remove the currently inspected effect while the press is still held.
    rt.update(|s, _| s.remove_current_effect());
    rt.frame(0.016);

    // Continue moving and releasing the pointer.
    rt.pointer_move(x, y + 100.0);
    rt.frame(0.016);
    rt.pointer_up(x, y + 100.0);
    rt.frame(0.016);

    let after = &rt.state.host.recorded_intents()[before_remove..];
    assert_eq!(
        after.len(),
        1,
        "must emit exactly one Cancel and nothing more after removing instance: {after:?}"
    );
    assert!(matches!(
        after[0],
        Intent::Cancel { at, restore } if at == old_addr && (restore - 0.8).abs() < 1e-6
    ));
    assert!(rt.find("awk-no-effect").is_some());
}

#[test]
fn losing_liveness_or_param_becoming_read_only_mid_drag_emits_single_cancel() {
    // Effect bypassed mid-drag -> single Cancel, zero stale writes.
    let mut rt = runtime();
    let old_addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
    let (x, y) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();

    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x, y + 30.0);
    rt.frame(0.016);
    let before = rt.state.host.recorded_intents().len();

    rt.update(|s, _| {
        s.host.set_current_status(EffectStatus::Bypassed);
        s.reconcile_and_drain();
    });
    rt.frame(0.016);
    rt.pointer_move(x, y + 70.0);
    rt.frame(0.016);
    rt.pointer_up(x, y + 70.0);
    rt.frame(0.016);

    let after = &rt.state.host.recorded_intents()[before..];
    assert_eq!(
        after.len(),
        1,
        "bypass mid-drag => one Cancel only: {after:?}"
    );
    assert!(matches!(after[0], Intent::Cancel { at, .. } if at == old_addr));

    // Parameter turns read-only mid-drag -> single Cancel, zero stale writes.
    let mut rt2 = runtime();
    let old_addr2 = kicknull_addr(&rt2, kicknull_ids::AMOUNT);
    let (x2, y2) = rt2.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();
    rt2.pointer_move(x2, y2);
    rt2.pointer_down(x2, y2);
    rt2.frame(0.016);
    rt2.pointer_move(x2, y2 + 30.0);
    rt2.frame(0.016);
    let before2 = rt2.state.host.recorded_intents().len();

    rt2.update(|s, _| {
        s.host.set_param_read_only(kicknull_ids::AMOUNT, true);
        s.reconcile_and_drain();
    });
    rt2.frame(0.016);
    rt2.pointer_move(x2, y2 + 70.0);
    rt2.frame(0.016);
    rt2.pointer_up(x2, y2 + 70.0);
    rt2.frame(0.016);

    let after2 = &rt2.state.host.recorded_intents()[before2..];
    assert_eq!(
        after2.len(),
        1,
        "read-only mid-drag => one Cancel only: {after2:?}"
    );
    assert!(matches!(after2[0], Intent::Cancel { at, .. } if at == old_addr2));

    // Parameter disappears mid-drag -> single Cancel, zero stale writes.
    let mut rt3 = runtime();
    let old_addr3 = kicknull_addr(&rt3, kicknull_ids::AMOUNT);
    let (x3, y3) = rt3.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();
    rt3.pointer_move(x3, y3);
    rt3.pointer_down(x3, y3);
    rt3.frame(0.016);
    rt3.pointer_move(x3, y3 + 30.0);
    rt3.frame(0.016);
    let before3 = rt3.state.host.recorded_intents().len();

    rt3.update(|s, _| {
        s.host.remove_param(kicknull_ids::AMOUNT);
        s.reconcile_and_drain();
    });
    rt3.frame(0.016);
    rt3.pointer_move(x3, y3 + 70.0);
    rt3.frame(0.016);
    rt3.pointer_up(x3, y3 + 70.0);
    rt3.frame(0.016);

    let after3 = &rt3.state.host.recorded_intents()[before3..];
    assert_eq!(
        after3.len(),
        1,
        "removed param mid-drag => one Cancel only: {after3:?}"
    );
    assert!(matches!(after3[0], Intent::Cancel { at, .. } if at == old_addr3));
}

#[test]
fn outside_change_updates_display_without_intents_and_does_not_overwrite_active_drag() {
    let mut rt = runtime();

    // Outside change while idle updates readout and emits nothing.
    rt.update(|s, _| s.apply_outside_change(kicknull_ids::AMOUNT, 0.35));
    rt.frame(0.016);
    assert_eq!(text_of(&rt, "awk-val-733630552"), "35.0%");
    assert!(rt.state.host.recorded_intents().is_empty());

    // Start dragging Amount up from 0.35 -> 0.60 (+50 px).
    let (x, y) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x, y - 50.0);
    rt.frame(0.016);
    let intents_before_outside = rt.state.host.recorded_intents().len();

    // While STILL holding the drag, an outside change writes 0.15 to Amount.
    rt.update(|s, _| s.apply_outside_change(kicknull_ids::AMOUNT, 0.15));
    rt.frame(0.016);

    // No new intent emitted, and the user's 60% value stays on screen.
    assert_eq!(
        rt.state.host.recorded_intents().len(),
        intents_before_outside
    );
    let shown_text = text_of(&rt, "awk-val-733630552");
    assert!(
        shown_text.contains("60.0%"),
        "user's in-flight drag value must stay on screen during outside write, got {shown_text}"
    );

    rt.pointer_up(x, y - 50.0);
    rt.frame(0.016);
}

#[test]
fn read_only_and_offline_and_empty_effects_emit_nothing() {
    let mut rt = runtime();

    // Read-only parameter on Long list (id 10_019: idx 19 % 20 == 19).
    rt.click(EffectId::LongList.button_key());
    rt.frame(0.016);
    rt.click("awk-search");
    type_text(&mut rt, "10019");
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();

    assert!(
        rt.find("awk-ro-10019").is_some(),
        "read-only param must be marked"
    );
    let (rx, ry) = rt.find(&knob_key(10_019)).unwrap();
    rt.pointer_move(rx, ry);
    rt.pointer_down(rx, ry);
    rt.pointer_move(rx, ry - 40.0);
    rt.pointer_up(rx, ry - 40.0);
    rt.button_down(rx, ry, PointerButton::Middle);
    rt.button_up(rx, ry, PointerButton::Middle);
    tap_key(&mut rt, Key::Up, Mods::default());
    tap_key(&mut rt, Key::Enter, Mods::default());
    rt.frame(0.016);
    assert!(
        rt.state.host.recorded_intents().is_empty(),
        "read-only parameter must emit nothing"
    );

    // Clear search and test Offline effect.
    rt.click("awk-search-clear");
    rt.click(EffectId::Offline.button_key());
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();

    let banner = find_el(&rt, "awk-offline-banner");
    assert!(banner.rect[3] > 0.0, "offline banner must be visible");
    let banner_msg = text_of(&rt, "awk-offline-banner");
    assert!(
        banner_msg.contains("not activated"),
        "offline banner must show reason, got: {banner_msg}"
    );
    let (ox, oy) = rt.find(&knob_key(50_001)).unwrap();
    rt.pointer_move(ox, oy);
    rt.pointer_down(ox, oy);
    rt.pointer_move(ox, oy - 50.0);
    rt.pointer_up(ox, oy - 50.0);
    rt.button_down(ox, oy, PointerButton::Middle);
    rt.button_up(ox, oy, PointerButton::Middle);
    tap_key(&mut rt, Key::Up, Mods::default());
    rt.frame(0.016);
    assert!(
        rt.state.host.recorded_intents().is_empty(),
        "offline effect must emit nothing"
    );

    // Empty effect shows clear message.
    rt.click(EffectId::Empty.button_key());
    rt.frame(0.016);
    assert!(rt.find("awk-empty-state").is_some());
    assert!(rt.state.host.recorded_intents().is_empty());
}

#[test]
fn duplicate_parameter_names_have_distinct_screen_and_accessible_names() {
    let rt = runtime();
    let mode_shape = find_el(&rt, &knob_key(kicknull_ids::MODE_SHAPE));
    let mode_curve = find_el(&rt, &knob_key(kicknull_ids::MODE_CURVE));

    let name_a = mode_shape
        .accessible_name
        .as_deref()
        .expect("accessible name on Mode 1");
    let name_b = mode_curve
        .accessible_name
        .as_deref()
        .expect("accessible name on Mode 2");

    assert_ne!(
        name_a, name_b,
        "same-name parameters in same module must have different accessible names"
    );
    assert!(name_a.contains("95709191"), "expected ID in `{name_a}`");
    assert!(name_b.contains("3357091"), "expected ID in `{name_b}`");
}

#[test]
fn stepped_parameter_moves_in_whole_steps_and_two_step_is_toggle() {
    let mut rt = runtime();

    // 5-step Mode (Phase, Volume, Compress, Ringmod, Shape) -> 0.0, 0.25, 0.5, 0.75, 1.0.
    let shape_key = knob_key(kicknull_ids::MODE_SHAPE);
    let shape_el = find_el(&rt, &shape_key);
    assert_eq!(shape_el.role, "slider");
    rt.update(move |_s, tx| tx.focus(shape_key.clone(), true));
    rt.frame(0.016);

    tap_key(&mut rt, Key::Up, Mods::default());
    assert_eq!(text_of(&rt, "awk-val-95709191"), "Volume");
    tap_key(&mut rt, Key::Up, Mods::default());
    assert_eq!(text_of(&rt, "awk-val-95709191"), "Compress");

    for intent in rt.state.host.recorded_intents() {
        if let Intent::Set { normalized, .. } = intent {
            let scaled = normalized * 4.0;
            assert!(
                (scaled - scaled.round()).abs() < 1e-9,
                "5-step parameter emitted non-step value {normalized}"
            );
        }
    }

    // 2-step Mode (Follow, Curve) is rendered as a toggle switch.
    rt.state.host.clear_recorded_intents();
    let curve_key = knob_key(kicknull_ids::MODE_CURVE);
    let curve_el = find_el(&rt, &curve_key);
    assert_eq!(curve_el.role, "switch");
    assert_eq!(text_of(&rt, "awk-val-3357091"), "Follow");

    let curve_addr = kicknull_addr(&rt, kicknull_ids::MODE_CURVE);
    rt.click(&curve_key);
    rt.frame(0.016);
    assert_eq!(text_of(&rt, "awk-val-3357091"), "Curve");
    let intents = rt.state.host.recorded_intents();
    assert_eq!(intents.len(), 3);
    assert_set_intent(&intents[1], curve_addr, 1.0, 1e-9);

    rt.click(&curve_key);
    rt.frame(0.016);
    assert_eq!(text_of(&rt, "awk-val-3357091"), "Follow");
}

#[test]
fn keyboard_steps_one_percent_ctrl_tenth_percent_page_ten_percent_and_commits_on_release() {
    let mut rt = runtime();
    let addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
    let key = knob_key(kicknull_ids::AMOUNT);
    rt.update(move |_s, tx| tx.focus(key.clone(), true));
    rt.frame(0.016);

    // Holding Up for 2 presses then releasing must produce ONE Begin, two Sets, ONE Commit.
    let up = KeyEvent::from(Key::Up);
    rt.key(up.clone());
    rt.frame(0.016);
    rt.key(up.clone());
    rt.frame(0.016);
    assert!(
        !rt.state
            .host
            .recorded_intents()
            .iter()
            .any(|i| matches!(i, Intent::Commit { .. })),
        "held key must not commit until release"
    );
    rt.key_up(up);
    rt.frame(0.016);

    let intents = rt.state.host.recorded_intents();
    assert_eq!(intents.len(), 4, "Begin + 2 Sets + Commit: {intents:?}");
    assert!(matches!(intents[0], Intent::Begin { at, .. } if at == addr));
    assert_set_intent(&intents[1], addr, 0.81, 1e-6);
    assert_set_intent(&intents[2], addr, 0.82, 1e-6);
    assert!(matches!(intents[3], Intent::Commit { at } if at == addr));

    // Ctrl+Up moves 0.1% (0.001).
    rt.state.host.clear_recorded_intents();
    tap_key(
        &mut rt,
        Key::Up,
        Mods {
            ctrl: true,
            ..Mods::default()
        },
    );
    let after_fine = rt
        .state
        .host
        .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
        .unwrap();
    assert!(
        (after_fine - 0.821).abs() < 1e-6,
        "Ctrl+Up => +0.001, got {after_fine}"
    );

    // PageDown moves -10% (-0.10).
    tap_key(&mut rt, Key::PageDown, Mods::default());
    let after_page = rt
        .state
        .host
        .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
        .unwrap();
    assert!(
        (after_page - 0.721).abs() < 1e-6,
        "PageDown => -0.10, got {after_page}"
    );
}

#[test]
fn mouse_wheel_scrolls_list_and_never_changes_parameter() {
    let mut rt = runtime();
    rt.click(EffectId::LongList.button_key());
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();

    let (x, y) = rt.find(&knob_key(10_000)).unwrap();
    let before = rt
        .scroll_offset_f64("awk-param-scroll")
        .unwrap_or((0.0, 0.0))
        .1;
    rt.wheel(x, y, -240.0);
    rt.frame(0.016);
    rt.settle_all();
    rt.frame(0.016);

    let after = rt
        .scroll_offset_f64("awk-param-scroll")
        .unwrap_or((0.0, 0.0))
        .1;
    assert!(
        after > before + 10.0,
        "mouse wheel over a knob must scroll the list (before={before}, after={after})"
    );
    assert!(
        rt.state.host.recorded_intents().is_empty(),
        "mouse wheel must never change a parameter value"
    );
}

#[test]
fn hint_line_tracks_hovered_and_dragged_control_and_last_tweaked_pins() {
    let mut rt = runtime();

    // Hovering Lookahead updates the header hint line.
    let (lx, ly) = rt.find(&knob_key(kicknull_ids::LOOKAHEAD)).unwrap();
    rt.pointer_move(lx, ly);
    rt.frame(0.016);
    let hint = text_of(&rt, "awk-hint-line");
    assert!(
        hint.contains("Lookahead") && hint.contains("10.0 ms"),
        "hint line should show hovered control and value, got: {hint}"
    );

    // Dragging Amount keeps Amount in the hint line even when pointer moves away.
    let (ax, ay) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();
    rt.pointer_move(ax, ay);
    rt.pointer_down(ax, ay);
    rt.frame(0.016);
    rt.pointer_move(ax + 150.0, ay + 60.0);
    rt.frame(0.016);
    let drag_hint = text_of(&rt, "awk-hint-line");
    assert!(
        drag_hint.contains("Amount") && drag_hint.contains("50.0%"),
        "hint line should show dragged control and live value, got: {drag_hint}"
    );
    rt.pointer_up(ax + 150.0, ay + 60.0);
    rt.frame(0.016);

    // Last tweaked in header shows Amount and its pin button pins it.
    let last_text = text_of(&rt, "awk-last-tweaked-text");
    assert!(
        last_text.contains("Amount"),
        "last tweaked text: {last_text}"
    );
    rt.click("awk-last-tweaked-pin");
    rt.frame(0.016);
    assert!(rt.find("awk-sec-pinned").is_some());
}

#[test]
fn long_list_virtualizes_rows_and_keyboard_reaches_last_parameter() {
    let mut rt = runtime();
    rt.click(EffectId::LongList.button_key());
    rt.frame(0.016);
    rt.settle_all();
    rt.frame(0.016);

    // Count mounted parameter elements: must be far fewer than 1,500.
    let mounted_params: usize = rt
        .elements()
        .iter()
        .filter(|e| {
            !e.exiting
                && e.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("awk-param-"))
        })
        .count();
    assert!(
        (1..200).contains(&mounted_params),
        "only visible + small overscan rows should exist for 1,500 params, got {mounted_params}"
    );

    // Param 10_000 has no host value text -> displays normalized percentage marked as such.
    let fallback_text = text_of(&rt, "awk-val-10000");
    assert!(
        fallback_text.contains("40.0%") && fallback_text.contains("norm"),
        "missing value text must show normalized pct, got: {fallback_text}"
    );

    // Tab reaches adjacent knobs sequentially.
    let first_key = knob_key(10_000);
    rt.update(move |_s, tx| tx.focus(first_key.clone(), true));
    rt.frame(0.016);
    tap_key(&mut rt, Key::Tab, Mods::default());
    rt.frame(0.016);
    assert!(
        find_el(&rt, &knob_key(10_001)).focused,
        "Tab must advance to the next knob"
    );

    // Keyboard End jumps across the 1,500-parameter virtual list to the very last parameter.
    tap_key(&mut rt, Key::End, Mods::default());
    rt.settle_all();
    rt.frame(0.016);
    rt.frame(0.016);
    let last_el = find_el(&rt, &knob_key(11_499));
    assert!(
        last_el.focused,
        "keyboard must reach and focus the 1,500th parameter (11499)"
    );
}

#[test]
fn responsive_layout_at_380px_and_1600px_keeps_header_inside_panel_and_arrangement_minimum() {
    for (w, h) in [(380.0_f32, 620.0_f32), (1600.0_f32, 820.0_f32)] {
        let mut rt = runtime_sized(w, h);

        // MOCK HOST badge is visibly rendered.
        let badge = find_el(&rt, "mock-host-badge");
        assert!(badge.rect[2] > 0.0 && badge.rect[3] > 0.0);

        let arrange = find_el(&rt, "awk-arrangement");
        let panel = find_el(&rt, "awk-inspector");
        let header = find_el(&rt, "awk-header");

        assert!(
            arrange.rect[3] >= MIN_ARRANGE_H - 0.5,
            "at {w}x{h} arrangement kept minimum height: {}",
            arrange.rect[3]
        );
        assert!(
            header.rect[1] >= panel.rect[1] - 0.5
                && header.rect[1] + header.rect[3] <= panel.rect[1] + panel.rect[3] + 0.5
                && header.rect[3] > 40.0,
            "at {w}x{h} header visible inside panel: header={:?}, panel={:?}",
            header.rect,
            panel.rect
        );

        // No live element inside the inspector overflows horizontally outside the panel.
        for el in rt.elements() {
            if el.exiting || !el.path.contains("awk-inspector") || el.rect[2] <= 0.0 {
                continue;
            }
            assert!(
                el.rect[0] >= panel.rect[0] - 1.5
                    && el.rect[0] + el.rect[2] <= panel.rect[0] + panel.rect[2] + 1.5,
                "at {w}x{h} element `{}` ({:?}) overflowed panel {:?}",
                el.path,
                el.rect,
                panel.rect
            );
        }

        // Drag the divider far upward: arrangement MUST keep its minimum height.
        let (dx, dy) = rt.find("awk-divider").unwrap();
        rt.pointer_move(dx, dy);
        rt.pointer_down(dx, dy);
        rt.frame(0.016);
        rt.pointer_move(dx, dy - 600.0);
        rt.frame(0.016);
        rt.pointer_up(dx, dy - 600.0);
        rt.frame(0.016);

        let arrange_after = find_el(&rt, "awk-arrangement");
        assert!(
            arrange_after.rect[3] >= MIN_ARRANGE_H - 0.5,
            "at {w}x{h} divider drag cannot shrink arrangement below {MIN_ARRANGE_H}, got {}",
            arrange_after.rect[3]
        );
    }

    // Short pane: scrolling the list keeps the header fixed in place.
    let mut short_rt = runtime_sized(380.0, 420.0);
    short_rt.click(EffectId::LongList.button_key());
    short_rt.frame(0.016);
    short_rt.settle_all();
    short_rt.frame(0.016);

    let header_before = find_el(&short_rt, "awk-header").rect;
    let (kx, ky) = short_rt.find(&knob_key(10_000)).unwrap();
    short_rt.wheel(kx, ky, -260.0);
    short_rt.frame(0.016);
    short_rt.settle_all();
    short_rt.frame(0.016);

    let header_after = find_el(&short_rt, "awk-header").rect;
    assert_eq!(header_before, header_after, "header must never scroll away");
    let scroll_y = short_rt
        .scroll_offset_f64("awk-param-scroll")
        .unwrap_or((0.0, 0.0))
        .1;
    assert!(
        scroll_y > 10.0,
        "short pane list must scroll, got {scroll_y}"
    );
}

#[test]
fn plugin_window_button_exists_only_when_supported_and_emits_open_editor() {
    let mut rt = runtime();

    // KickNull supports a plugin window (editor: Some(false)).
    assert!(rt.find("awk-open-editor").is_some());
    let snap = rt.state.host.snapshot().unwrap().clone();
    rt.click("awk-open-editor");
    rt.frame(0.016);

    let intents = rt.state.host.recorded_intents();
    assert_eq!(
        intents,
        &[Intent::OpenEditor {
            target: snap.target,
            instance: snap.instance,
            generation: snap.generation,
            open: true,
        }]
    );
    assert_eq!(
        rt.state.host.snapshot().unwrap().editor,
        Some(true),
        "host applied OpenEditor"
    );

    // Effects without native editors must not show the button.
    for id in [EffectId::LongList, EffectId::Empty, EffectId::Offline] {
        rt.click(id.button_key());
        rt.frame(0.016);
        assert!(
            rt.find("awk-open-editor").is_none(),
            "{id:?} has editor: None and must not show the plugin-window button"
        );
    }
}

#[test]
fn nested_gestures_and_dialogs_cannot_interleave_or_return_dangling_focus() {
    let mut rt = runtime();
    let addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
    let key = knob_key(kicknull_ids::AMOUNT);

    // Seed clipboard with 0.25 from Lookahead (after setting it) so Paste would be enabled.
    rt.update(|s, _| s.apply_outside_change(kicknull_ids::LOOKAHEAD, 0.25));
    rt.frame(0.016);
    let (lx, ly) = rt.find(&knob_key(kicknull_ids::LOOKAHEAD)).unwrap();
    rt.secondary_down(lx, ly);
    rt.secondary_up(lx, ly);
    rt.frame(0.016);
    rt.click("awk-ctx-copy");
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();

    // Hold Key::Up on Amount to start an active keyboard gesture.
    let focus_key = key.clone();
    rt.update(move |_s, tx| tx.focus(focus_key, true));
    rt.frame(0.016);
    let up_ev = KeyEvent::from(Key::Up);
    rt.key(up_ev.clone());
    rt.frame(0.016);
    assert_eq!(rt.state.host.recorded_intents().len(), 2);

    // Mid-gesture: right-click, ContextMenu key, and Enter must NOT open menu or dialog.
    let (ax, ay) = rt.find(&key).unwrap();
    rt.secondary_down(ax, ay);
    rt.secondary_up(ax, ay);
    rt.frame(0.016);
    assert!(rt.find("awk-ctx-menu").is_none());

    tap_key(&mut rt, Key::ContextMenu, Mods::default());
    assert!(rt.find("awk-ctx-menu").is_none());

    tap_key(&mut rt, Key::Enter, Mods::default());
    assert!(rt.find("awk-type-dialog").is_none());
    assert!(rt.find("awk-type-input").is_none());

    // Even if a context menu state existed mid-gesture, mutating items are disabled,
    // Paste emits zero nested intents, and TypeInValue never returns a dangling focus key.
    rt.update(|s, _| {
        let (ui, snap) = s.inspector_parts_mut();
        ui.context_menu = Some(ContextMenuState {
            at: addr,
            anchor: [20.0, 20.0],
            cursor: 0,
            return_focus: knob_key(kicknull_ids::AMOUNT),
        });
        let items = ui.context_menu_items(snap);
        for action in [
            MenuAction::TypeInValue,
            MenuAction::ResetToDefault,
            MenuAction::PasteValue,
        ] {
            assert!(
                items.iter().any(|i| i.action == action && !i.enabled),
                "{action:?} must be disabled while a gesture is active"
            );
        }
        assert_eq!(ui.execute_menu_action(snap, MenuAction::PasteValue), None);
        let focus = ui.execute_menu_action(snap, MenuAction::TypeInValue);
        assert_ne!(focus.as_deref(), Some("awk-type-input"));
        ui.context_menu = None;
        s.on_inspector_intents();
    });
    rt.frame(0.016);
    assert_eq!(
        rt.state.host.recorded_intents().len(),
        2,
        "no nested Begin/Set/Commit may interleave inside an active gesture"
    );

    // Releasing Up commits the single clean gesture: Begin, Set, Commit.
    rt.key_up(up_ev);
    rt.frame(0.016);
    let intents = rt.state.host.recorded_intents();
    assert_eq!(intents.len(), 3, "expected single gesture: {intents:?}");
    assert!(matches!(intents[0], Intent::Begin { at, .. } if at == addr));
    assert_set_intent(&intents[1], addr, 0.81, 1e-6);
    assert!(matches!(intents[2], Intent::Commit { at } if at == addr));

    // While Type in value dialog is open, direct gesture/menu entry points are blocked.
    rt.state.host.clear_recorded_intents();
    tap_key(&mut rt, Key::Enter, Mods::default());
    assert!(rt.find("awk-type-dialog").is_some());
    rt.update(|s, _| {
        let pid = kicknull_ids::AMOUNT;
        let (ui, snap) = s.inspector_parts_mut();
        ui.pointer_down(snap, pid, false);
        ui.key_step_down(snap, pid, StepKey::Up, false);
        ui.toggle_param(snap, kicknull_ids::BYPASS);
        ui.reset_to_default(snap, pid);
        assert!(!ui.open_context_menu(snap, pid, [0.0, 0.0]));
        s.on_inspector_intents();
    });
    rt.frame(0.016);
    assert!(rt.find("awk-type-dialog").is_some());
    assert!(rt.state.host.recorded_intents().is_empty());
    tap_key(&mut rt, Key::Escape, Mods::default());
    assert!(rt.find("awk-type-dialog").is_none());
}

#[test]
fn stale_cancel_never_mutates_non_live_mock_effect_and_stale_dialog_hides_without_reconcile() {
    let mut rt = runtime();
    let old_addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
    let (x, y) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();

    // Drag Amount from 0.8 -> 0.5, then bypass KickNull mid-drag.
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x, y + 60.0);
    rt.frame(0.016);
    assert!(
        (rt.state
            .host
            .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
            .unwrap()
            - 0.5)
            .abs()
            < 1e-6
    );
    let before = rt.state.host.recorded_intents().len();

    rt.update(|s, _| {
        s.host.set_current_status(EffectStatus::Bypassed);
        s.reconcile_and_drain();
    });
    rt.frame(0.016);
    rt.pointer_up(x, y + 60.0);
    rt.frame(0.016);

    let after = &rt.state.host.recorded_intents()[before..];
    assert_eq!(after.len(), 1);
    assert_cancel_intent(&after[0], old_addr, 0.8);
    // Mock host must NOT mutate a Bypassed / stale-generation effect on Cancel.
    assert!(
        (rt.state
            .host
            .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
            .unwrap()
            - 0.5)
            .abs()
            < 1e-6,
        "stale Cancel must not mutate a non-live mock effect"
    );

    // Return to Live, open Type in value dialog, then flip effect to Offline WITHOUT
    // calling reconcile_and_drain: overlay must not render the stale dialog.
    rt.update(|s, _| {
        s.host.set_current_status(EffectStatus::Live);
        s.reconcile_and_drain();
    });
    rt.frame(0.016);
    let key = knob_key(kicknull_ids::AMOUNT);
    rt.update(move |_s, tx| tx.focus(key.clone(), true));
    rt.frame(0.016);
    tap_key(&mut rt, Key::Enter, Mods::default());
    assert!(rt.find("awk-type-dialog").is_some());

    rt.update(|s, _| {
        s.host
            .set_current_status(EffectStatus::Offline("Disconnected".to_owned()));
    });
    rt.frame(0.016);
    assert!(
        rt.find("awk-type-dialog").is_none(),
        "overlay must hide stale type-entry dialog even before reconcile runs"
    );
}

#[test]
fn same_generation_param_removal_and_reorder_cancel_gesture_and_invalidate_virtual_rows() {
    let mut rt = runtime();
    let old_addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
    let (x, y) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();

    // Drag Amount, then remove it WITHOUT incrementing generation.
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_move(x, y + 40.0);
    rt.frame(0.016);
    let before = rt.state.host.recorded_intents().len();

    rt.update(|s, _| {
        s.host
            .remove_param_without_generation_bump(kicknull_ids::AMOUNT);
        s.reconcile_and_drain();
    });
    rt.frame(0.016);
    rt.pointer_move(x, y + 80.0);
    rt.frame(0.016);
    rt.pointer_up(x, y + 80.0);
    rt.frame(0.016);

    let after = &rt.state.host.recorded_intents()[before..];
    assert_eq!(after.len(), 1, "expected single Cancel: {after:?}");
    assert_cancel_intent(&after[0], old_addr, 0.8);
    assert!(rt.find(&knob_key(kicknull_ids::AMOUNT)).is_none());

    // Replace params across two modules WITHOUT bumping generation while keeping the
    // exact same row count (4 rows), swapping which module comes first.
    let make_param = |id: u32, name: &str, module: &str| ParamSnapshot {
        id,
        name: name.to_owned(),
        module: module.to_owned(),
        normalized: Some(0.5),
        default: Some(0.5),
        value_text: None,
        step_count: None,
        read_only: false,
        automated: false,
    };

    rt.update(|s, _| {
        s.host.set_selected_params_from_snapshots(
            vec![
                make_param(201, "Alpha One", "Alpha"),
                make_param(202, "Alpha Two", "Alpha"),
                make_param(203, "Beta One", "Beta"),
                make_param(204, "Beta Two", "Beta"),
            ],
            false,
        );
    });
    rt.frame(0.016);
    let gen_before = rt.state.host.snapshot().unwrap().generation;
    let a1_before = find_el(&rt, &knob_key(201));
    let b2_before = find_el(&rt, &knob_key(204));
    assert!(a1_before.rect[1] < b2_before.rect[1]);

    // Reorder modules with SAME generation and SAME total row count (4 rows):
    // Beta (1 param) first, then Alpha (3 params).
    rt.update(|s, _| {
        s.host.set_selected_params_from_snapshots(
            vec![
                make_param(204, "Beta Two", "Beta"),
                make_param(201, "Alpha One", "Alpha"),
                make_param(202, "Alpha Two", "Alpha"),
                make_param(203, "Alpha Three", "Alpha"),
            ],
            false,
        );
    });
    rt.frame(0.016);
    assert_eq!(rt.state.host.snapshot().unwrap().generation, gen_before);
    let b2_after = find_el(&rt, &knob_key(204));
    let a1_after = find_el(&rt, &knob_key(201));
    assert!(
        b2_after.rect[1] < a1_after.rect[1],
        "virtual rows must refresh on same-generation reorder (b2={:?}, a1={:?})",
        b2_after.rect,
        a1_after.rect
    );
}

#[test]
fn duplicate_param_ids_are_deduplicated_and_tab_navigation_never_loops() {
    let mut rt = runtime();
    let make = |id: u32, name: &str| ParamSnapshot {
        id,
        name: name.to_owned(),
        module: "Core".to_owned(),
        normalized: Some(0.5),
        default: Some(0.5),
        value_text: None,
        step_count: None,
        read_only: false,
        automated: false,
    };

    rt.update(|s, _| {
        s.host.set_selected_params_from_snapshots(
            vec![
                make(301, "Gain"),
                make(301, "Gain"),
                make(302, "Tone"),
                make(303, "Mix"),
            ],
            true,
        );
    });
    rt.frame(0.016);

    let gain_nodes: Vec<_> = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting && e.key.as_deref() == Some("awk-param-301"))
        .collect();
    assert_eq!(
        gain_nodes.len(),
        1,
        "duplicate param ID must mount only once"
    );
    assert_eq!(
        gain_nodes[0].accessible_name.as_deref(),
        Some("Gain"),
        "deduplicated unique param must not be falsely disambiguated"
    );

    // Tab forward 301 -> 302 -> 303 -> past end (must not loop back to 301/302).
    rt.update(|_s, tx| tx.focus(knob_key(301), true));
    rt.frame(0.016);
    tap_key(&mut rt, Key::Tab, Mods::default());
    assert!(find_el(&rt, &knob_key(302)).focused);
    tap_key(&mut rt, Key::Tab, Mods::default());
    assert!(find_el(&rt, &knob_key(303)).focused);
    tap_key(&mut rt, Key::Tab, Mods::default());
    assert!(
        !find_el(&rt, &knob_key(301)).focused && !find_el(&rt, &knob_key(302)).focused,
        "Tab past last parameter must leave the list rather than loop"
    );

    // Shift+Tab backward 303 -> 302 -> 301, plus Home and End.
    rt.update(|_s, tx| tx.focus(knob_key(303), true));
    rt.frame(0.016);
    tap_key(
        &mut rt,
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert!(find_el(&rt, &knob_key(302)).focused);
    tap_key(
        &mut rt,
        Key::Tab,
        Mods {
            shift: true,
            ..Mods::default()
        },
    );
    assert!(find_el(&rt, &knob_key(301)).focused);

    tap_key(&mut rt, Key::End, Mods::default());
    assert!(find_el(&rt, &knob_key(303)).focused);
    tap_key(&mut rt, Key::Home, Mods::default());
    assert!(find_el(&rt, &knob_key(301)).focused);
}

#[test]
fn empty_and_general_modules_share_group_and_disambiguate_same_name_params() {
    let mut rt = runtime();
    let make = |id: u32, name: &str, module: &str| ParamSnapshot {
        id,
        name: name.to_owned(),
        module: module.to_owned(),
        normalized: Some(0.5),
        default: Some(0.5),
        value_text: None,
        step_count: None,
        read_only: false,
        automated: false,
    };

    rt.update(|s, _| {
        s.host.set_selected_params_from_snapshots(
            vec![
                make(7001, "Mode", ""),
                make(7002, "Mode", "General"),
                make(7003, "Égaliseur", "   "),
            ],
            true,
        );
    });
    rt.frame(0.016);

    // All three collapse into one "General" section.
    assert!(rt.find("awk-sec-mod-0").is_some());
    assert!(
        rt.find("awk-sec-mod-1").is_none(),
        "empty, whitespace, and General modules must share one section"
    );

    let mode_empty = find_el(&rt, &knob_key(7001));
    let mode_general = find_el(&rt, &knob_key(7002));
    let name_a = mode_empty.accessible_name.as_deref().unwrap();
    let name_b = mode_general.accessible_name.as_deref().unwrap();
    assert_ne!(
        name_a, name_b,
        "empty-module and General-module same-name params must not collide"
    );
    assert!(name_a.contains("7001"), "got `{name_a}`");
    assert!(name_b.contains("7002"), "got `{name_b}`");

    // Searching "general" matches empty-module params grouped under General.
    rt.click("awk-search");
    type_text(&mut rt, "general");
    rt.frame(0.016);
    assert!(rt.find(&knob_key(7001)).is_some());
    assert!(rt.find(&knob_key(7002)).is_some());
    assert!(rt.find(&knob_key(7003)).is_some());

    // Unicode case-insensitive search matches "Égaliseur" with lowercase "égaliseur".
    rt.click("awk-search-clear");
    rt.click("awk-search");
    type_text(&mut rt, "égaliseur");
    rt.frame(0.016);
    assert!(rt.find(&knob_key(7003)).is_some());
    assert!(rt.find(&knob_key(7001)).is_none());
}

#[test]
fn escape_cancels_active_gesture_when_focus_is_elsewhere_and_focus_loss_commits() {
    let mut rt = runtime();
    let addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);

    // Part A: moving focus away from a knob during a held keyboard gesture commits it.
    rt.update(|_s, tx| tx.focus(knob_key(kicknull_ids::AMOUNT), true));
    rt.frame(0.016);
    rt.key(KeyEvent::from(Key::Up));
    rt.frame(0.016);
    assert!(rt.state.inspector.active_gesture().is_some());
    assert!(
        !rt.state
            .host
            .recorded_intents()
            .iter()
            .any(|i| matches!(i, Intent::Commit { .. }))
    );

    rt.update(|_s, tx| tx.focus(knob_key(kicknull_ids::LOOKAHEAD), true));
    rt.frame(0.016);
    assert!(rt.state.inspector.active_gesture().is_none());
    assert!(matches!(
        rt.state.host.recorded_intents().last(),
        Some(Intent::Commit { at }) if *at == addr
    ));

    // Part B: Escape cancels an active gesture even when focus is on another control
    // inside the inspector (awk-open-editor) or outside the inspector (arrangement).
    for focus_target in ["awk-open-editor", "mock-outside-change"] {
        rt.update(|s, _| s.apply_outside_change(kicknull_ids::AMOUNT, 0.8));
        rt.frame(0.016);
        rt.state.host.clear_recorded_intents();

        rt.update(move |s, tx| {
            tx.focus(focus_target, true);
            let pid = kicknull_ids::AMOUNT;
            let (ui, snap) = s.inspector_parts_mut();
            ui.key_step_down(snap, pid, StepKey::Down, false);
            s.on_inspector_intents();
        });
        rt.frame(0.016);
        assert!(rt.state.inspector.active_gesture().is_some());

        tap_key(&mut rt, Key::Escape, Mods::default());
        assert!(
            rt.state.inspector.active_gesture().is_none(),
            "Escape with focus on `{focus_target}` must cancel active gesture"
        );
        rt.update(|s, _| {
            let (ui, snap) = s.inspector_parts_mut();
            assert!(!ui.key_step_up(snap, StepKey::Down));
        });
        let last = rt.state.host.recorded_intents().last().unwrap();
        assert_cancel_intent(last, addr, 0.8);
        assert!(
            (rt.state
                .host
                .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
                .unwrap()
                - 0.8)
                .abs()
                < 1e-6
        );
    }

    // Part C: pointer drag on LongList where the row virtualizes away mid-drag still
    // cancels and restores on Escape.
    rt.click(EffectId::LongList.button_key());
    rt.frame(0.016);
    rt.settle_all();
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();
    let long_addr = rt.state.host.snapshot().unwrap().address(10_000);
    let (lx, ly) = rt.find(&knob_key(10_000)).unwrap();
    rt.pointer_move(lx, ly);
    rt.pointer_down(lx, ly);
    rt.frame(0.016);
    rt.pointer_move(lx, ly + 20.0);
    rt.frame(0.016);
    rt.update(|_s, tx| tx.scroll_to_instant("awk-param-scroll", 0.0, 2000.0));
    rt.frame(0.016);
    assert!(rt.find(&knob_key(10_000)).is_none());

    tap_key(&mut rt, Key::Escape, Mods::default());
    rt.pointer_up(lx, ly + 20.0);
    rt.frame(0.016);
    assert_cancel_intent(
        rt.state.host.recorded_intents().last().unwrap(),
        long_addr,
        0.4,
    );
    let restored = rt
        .state
        .host
        .param_value(EffectId::LongList, 10_000)
        .unwrap();
    assert!((restored - 0.4).abs() < 1e-6);
}

#[test]
fn negative_zero_typed_and_snapshot_values_normalize_to_positive_zero_and_invalid_inputs_refuse() {
    for raw in ["-0", "-0.0", "-0%", "-0.0%"] {
        let parsed = parse_typed_value(raw).unwrap_or_else(|e| panic!("failed on {raw}: {e}"));
        assert_eq!(parsed, 0.0);
        assert!(
            parsed.is_sign_positive(),
            "parse_typed_value({raw:?}) returned negative zero"
        );
    }
    for bad in ["", "   ", "150%", "-5%", "1.5", "-0.1"] {
        assert!(
            parse_typed_value(bad).is_err(),
            "parse_typed_value({bad:?}) must be rejected"
        );
    }
    for bad in ["NaN", "inf", "-inf", "NaN%"] {
        assert!(
            parse_typed_value(bad).is_err(),
            "parse_typed_value({bad:?}) must be rejected"
        );
    }

    // Type "-0%" on a parameter without host value_text (LongList 10_000): emits +0.0
    // and displays "0.0% (norm)", never "-0.0% (norm)".
    let mut rt = runtime();
    rt.click(EffectId::LongList.button_key());
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();
    let long_addr = rt.state.host.snapshot().unwrap().address(10_000);
    rt.update(|_s, tx| tx.focus(knob_key(10_000), true));
    rt.frame(0.016);

    // First submit an invalid input ("NaN") and an empty input ("") -> both refused, 0 intents.
    tap_key(&mut rt, Key::Enter, Mods::default());
    tap_key(&mut rt, Key::Enter, Mods::default());
    assert!(rt.find("awk-type-error").is_some());
    assert!(rt.state.host.recorded_intents().is_empty());

    type_text(&mut rt, "NaN");
    tap_key(&mut rt, Key::Enter, Mods::default());
    assert!(rt.find("awk-type-error").is_some());
    assert!(rt.state.host.recorded_intents().is_empty());

    // Close and reopen cleanly, then submit "-0%".
    tap_key(&mut rt, Key::Escape, Mods::default());
    tap_key(&mut rt, Key::Enter, Mods::default());
    type_text(&mut rt, "-0%");
    tap_key(&mut rt, Key::Enter, Mods::default());

    assert!(rt.find("awk-type-dialog").is_none());
    let intents = rt.state.host.recorded_intents();
    assert_eq!(intents.len(), 3);
    match intents[1] {
        Intent::Set { at, normalized } => {
            assert_eq!(at, long_addr);
            assert_eq!(normalized, 0.0);
            assert!(normalized.is_sign_positive(), "Set must emit +0.0");
        }
        ref other => panic!("expected Set, got {other:?}"),
    }
    assert_eq!(text_of(&rt, "awk-val-10000"), "0.0% (norm)");

    // Host snapshot carrying raw -0.0 with no value_text still formats as "0.0% (norm)".
    rt.update(|s, _| {
        s.host.set_selected_params_from_snapshots(
            vec![ParamSnapshot {
                id: 9001,
                name: "NegZero".to_owned(),
                module: String::new(),
                normalized: Some(-0.0),
                default: Some(0.0),
                value_text: None,
                step_count: None,
                read_only: false,
                automated: false,
            }],
            true,
        );
    });
    rt.frame(0.016);
    assert_eq!(text_of(&rt, "awk-val-9001"), "0.0% (norm)");
}

#[test]
fn context_menu_keyboard_navigation_skips_disabled_items_and_activates_with_enter_and_space() {
    let mut rt = runtime();
    let menu_cursor =
        |rt: &Runtime<Preview>| rt.state.inspector.context_menu.as_ref().unwrap().cursor;

    // Empty clipboard => Paste (index 3) is disabled.
    // Down x3 from index 0 (Type) -> 1 (Reset) -> 2 (Copy) -> 4 (Pin, skipping 3).
    rt.update(|_s, tx| tx.focus(knob_key(kicknull_ids::AMOUNT), true));
    rt.frame(0.016);
    tap_key(&mut rt, Key::ContextMenu, Mods::default());
    assert!(rt.find("awk-ctx-menu").is_some());
    assert_eq!(menu_cursor(&rt), 0);

    tap_key(&mut rt, Key::Down, Mods::default());
    tap_key(&mut rt, Key::Down, Mods::default());
    tap_key(&mut rt, Key::Down, Mods::default());
    assert_eq!(menu_cursor(&rt), 4, "Down must skip disabled Paste value");
    tap_key(&mut rt, Key::Text(" ".to_owned()), Mods::default());
    assert!(rt.find("awk-ctx-menu").is_none());
    assert!(rt.find("awk-sec-pinned").is_some());

    // Open again, move Down twice to Copy (index 2), press Enter to copy.
    tap_key(&mut rt, Key::ContextMenu, Mods::default());
    tap_key(&mut rt, Key::Down, Mods::default());
    tap_key(&mut rt, Key::Down, Mods::default());
    tap_key(&mut rt, Key::Enter, Mods::default());
    assert!(rt.find("awk-ctx-menu").is_none());
    assert!(rt.state.inspector.copied_value().is_some());

    // On a read-only parameter (LongList 10_019), Type/Reset/Paste are disabled:
    // cursor must open on Copy (index 2) and wrap only between Copy (2) and Pin (4).
    rt.click(EffectId::LongList.button_key());
    rt.frame(0.016);
    rt.click("awk-search");
    type_text(&mut rt, "10019");
    rt.frame(0.016);
    rt.update(|_s, tx| tx.focus(knob_key(10_019), true));
    rt.frame(0.016);

    tap_key(&mut rt, Key::ContextMenu, Mods::default());
    assert_eq!(
        menu_cursor(&rt),
        2,
        "menu must open on first enabled item (Copy value) for read-only param"
    );
    tap_key(&mut rt, Key::Down, Mods::default());
    assert_eq!(menu_cursor(&rt), 4);
    tap_key(&mut rt, Key::Down, Mods::default());
    assert_eq!(menu_cursor(&rt), 2);
    tap_key(&mut rt, Key::Up, Mods::default());
    assert_eq!(menu_cursor(&rt), 4);
    tap_key(&mut rt, Key::Escape, Mods::default());
    assert!(rt.find("awk-ctx-menu").is_none());
    assert!(rt.state.host.recorded_intents().is_empty());
}

#[test]
fn idle_non_live_states_editor_close_stepped_drag_alt_drag_and_empty_search_behave_honestly() {
    let mut rt = runtime();

    // Close plugin window (true -> false) emits OpenEditor { open: false }.
    rt.click("awk-open-editor");
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();
    let snap = rt.state.host.snapshot().unwrap().clone();
    assert_eq!(snap.editor, Some(true));
    rt.click("awk-open-editor");
    rt.frame(0.016);
    assert_eq!(
        rt.state.host.recorded_intents(),
        &[Intent::OpenEditor {
            target: snap.target,
            instance: snap.instance,
            generation: snap.generation,
            open: false,
        }]
    );
    assert_eq!(rt.state.host.snapshot().unwrap().editor, Some(false));

    // Offline effect with editor: Some(false) marks button disabled and emits zero intents.
    rt.update(|s, _| {
        s.host
            .set_current_status(EffectStatus::Offline("Missing".to_owned()));
        s.host.set_current_editor(Some(false));
        s.reconcile_and_drain();
    });
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();
    assert!(find_el(&rt, "awk-open-editor").disabled);
    rt.click("awk-open-editor");
    rt.frame(0.016);
    assert!(rt.state.host.recorded_intents().is_empty());

    // Idle Bypassed and Restarting states emit zero intents for drag, reset, and keys.
    for status in [EffectStatus::Bypassed, EffectStatus::Restarting] {
        rt.update(|s, _| {
            s.host.set_current_status(status.clone());
            s.reconcile_and_drain();
        });
        rt.frame(0.016);
        rt.state.host.clear_recorded_intents();

        let (ax, ay) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();
        rt.pointer_move(ax, ay);
        rt.pointer_down(ax, ay);
        rt.pointer_move(ax, ay - 50.0);
        rt.pointer_up(ax, ay - 50.0);
        rt.button_down(ax, ay, PointerButton::Middle);
        rt.button_up(ax, ay, PointerButton::Middle);
        rt.update(|_s, tx| tx.focus(knob_key(kicknull_ids::AMOUNT), true));
        rt.frame(0.016);
        tap_key(&mut rt, Key::Up, Mods::default());
        rt.click(&knob_key(kicknull_ids::BYPASS));
        rt.frame(0.016);
        assert!(
            rt.state.host.recorded_intents().is_empty(),
            "{status:?} idle effect must emit zero intents"
        );
    }

    // Back to Live: dragging 5-step MODE_SHAPE emits only exact 0.25 step values.
    rt.update(|s, _| {
        s.host.set_current_status(EffectStatus::Live);
        s.reconcile_and_drain();
    });
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();
    let (mx, my) = rt.find(&knob_key(kicknull_ids::MODE_SHAPE)).unwrap();
    rt.pointer_move(mx, my);
    rt.pointer_down(mx, my);
    rt.frame(0.016);
    rt.pointer_move(mx, my - 55.0);
    rt.frame(0.016);
    rt.pointer_move(mx, my - 115.0);
    rt.frame(0.016);
    rt.pointer_up(mx, my - 115.0);
    rt.frame(0.016);
    let stepped_sets: Vec<f64> = rt
        .state
        .host
        .recorded_intents()
        .iter()
        .filter_map(|i| match i {
            Intent::Set { normalized, .. } => Some(*normalized),
            _ => None,
        })
        .collect();
    assert!(!stepped_sets.is_empty());
    for v in stepped_sets {
        let scaled = v * 4.0;
        assert!(
            (scaled - scaled.round()).abs() < 1e-9,
            "drag on 5-step knob emitted non-step value {v}"
        );
    }

    // Alt+left-click followed by pointer drag emits ONLY the 3 reset intents.
    rt.update(|s, _| s.apply_outside_change(kicknull_ids::AMOUNT, 0.3));
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();
    let amount_addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
    let (ax, ay) = rt.find(&knob_key(kicknull_ids::AMOUNT)).unwrap();
    set_mods(
        &mut rt,
        Mods {
            alt: true,
            ..Mods::default()
        },
    );
    rt.pointer_move(ax, ay);
    rt.pointer_down(ax, ay);
    rt.frame(0.016);
    rt.pointer_move(ax, ay + 80.0);
    rt.frame(0.016);
    rt.pointer_up(ax, ay + 80.0);
    set_mods(&mut rt, Mods::default());
    rt.frame(0.016);
    let alt_intents = rt.state.host.recorded_intents();
    assert_eq!(
        alt_intents.len(),
        3,
        "Alt+click followed by drag must emit only Begin/Set/Commit reset: {alt_intents:?}"
    );
    assert_set_intent(&alt_intents[1], amount_addr, 1.0, 1e-9);

    // Empty search state displays clear message and emits nothing.
    rt.state.host.clear_recorded_intents();
    rt.click("awk-search");
    type_text(&mut rt, "zzz-no-match");
    rt.frame(0.016);
    assert!(rt.find("awk-search-empty").is_some());
    assert!(rt.state.host.recorded_intents().is_empty());
}

#[test]
fn held_key_repeats_stay_silent_after_cancel_until_released() {
    // Escape, and reselecting an instance that has the same parameter ids, both cancel
    // a held-key gesture. The key is still down, so its auto-repeats keep arriving.
    for switch_instance in [false, true] {
        let mut rt = runtime();
        let old_addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
        let start = rt
            .state
            .host
            .param_value(EffectId::KickNull, kicknull_ids::AMOUNT)
            .unwrap();
        rt.update(|_s, tx| tx.focus(knob_key(kicknull_ids::AMOUNT), true));
        rt.frame(0.016);
        rt.state.host.clear_recorded_intents();

        let down = KeyEvent::from(Key::Down);
        rt.key(down.clone());
        rt.frame(0.016);
        assert!(rt.state.inspector.active_gesture().is_some());

        if switch_instance {
            rt.update(|s, _| s.host.select(EffectId::KickNull));
            rt.frame(0.016);
            assert_ne!(kicknull_addr(&rt, kicknull_ids::AMOUNT), old_addr);
        } else {
            tap_key(&mut rt, Key::Escape, Mods::default());
        }
        for _ in 0..5 {
            rt.key(down.clone());
            rt.frame(0.016);
        }
        assert!(rt.state.inspector.active_gesture().is_none());
        let intents = rt.state.host.recorded_intents();
        let cancels = intents
            .iter()
            .filter(|i| matches!(i, Intent::Cancel { .. }))
            .count();
        assert_eq!(cancels, 1, "switch={switch_instance}: {intents:?}");
        assert_cancel_intent(intents.last().unwrap(), old_addr, start);

        // Releasing the key emits nothing, and the next press works normally.
        rt.key_up(down.clone());
        rt.frame(0.016);
        rt.state.host.clear_recorded_intents();
        rt.update(|_s, tx| tx.focus(knob_key(kicknull_ids::AMOUNT), true));
        rt.frame(0.016);
        tap_key(&mut rt, Key::Down, Mods::default());
        let new_addr = kicknull_addr(&rt, kicknull_ids::AMOUNT);
        let intents = rt.state.host.recorded_intents();
        assert_eq!(intents.len(), 3, "switch={switch_instance}: {intents:?}");
        assert!(matches!(intents[0], Intent::Begin { at, .. } if at == new_addr));
        assert!(matches!(intents[1], Intent::Set { at, .. } if at == new_addr));
        assert!(matches!(intents[2], Intent::Commit { at } if at == new_addr));
    }
}

#[test]
fn key_released_outside_the_inspector_does_not_block_the_next_press() {
    let mut rt = runtime();
    rt.update(|_s, tx| tx.focus(knob_key(kicknull_ids::AMOUNT), true));
    rt.frame(0.016);
    let down = KeyEvent::from(Key::Down);
    rt.key(down.clone());
    rt.frame(0.016);
    tap_key(&mut rt, Key::Escape, Mods::default());

    // Focus leaves the inspector before the key comes up.
    rt.update(|_s, tx| tx.focus("mock-outside-change", true));
    rt.frame(0.016);
    rt.key_up(down.clone());
    rt.frame(0.016);

    rt.update(|_s, tx| tx.focus(knob_key(kicknull_ids::AMOUNT), true));
    rt.frame(0.016);
    rt.state.host.clear_recorded_intents();
    tap_key(&mut rt, Key::Down, Mods::default());
    let intents = rt.state.host.recorded_intents();
    assert_eq!(intents.len(), 3, "{intents:?}");
    assert!(matches!(intents[2], Intent::Commit { .. }));
}

#[test]
fn cancelling_a_second_held_key_keeps_the_first_one_silent() {
    let mut rt = runtime();
    rt.update(|_s, tx| tx.focus(knob_key(kicknull_ids::AMOUNT), true));
    rt.frame(0.016);
    for key in [Key::Up, Key::Down] {
        rt.key(KeyEvent::from(key));
        rt.frame(0.016);
        assert!(rt.state.inspector.active_gesture().is_some());
        tap_key(&mut rt, Key::Escape, Mods::default());
    }
    rt.state.host.clear_recorded_intents();
    for key in [Key::Up, Key::Down, Key::Up] {
        rt.key(KeyEvent::from(key));
        rt.frame(0.016);
    }
    assert!(rt.state.host.recorded_intents().is_empty());
}
