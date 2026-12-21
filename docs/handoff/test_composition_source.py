"""Focused static-helper fixtures for check_composition_source.py (Python 3.10+)."""

import importlib.util
from pathlib import Path
import sys

MODULE_PATH = Path(__file__).resolve().parent / "check_composition_source.py"
spec = importlib.util.spec_from_file_location("check_composition_source", MODULE_PATH)
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


def expect(name, condition):
    if not condition:
        raise AssertionError(name)
    print(f"PASS {name}")


def main():
    cases = [
        ("direct-offer-checkpoint-open", "s.request(Transition::Open(offer.checkpoint.clone()), tx);", True),
        ("assigned-offer-checkpoint-open", "let path = offer.checkpoint.clone(); s.request(Transition::Open(path.clone()), tx);", True),
        ("candidate-open", "let selected = recent_candidate(&paths)?; s.request(Transition::Open(selected), tx);", True),
        ("if-let-candidate-open", "if let Some(path) = recent_candidate(&paths) { s.request(Transition::Open(path), tx); }", True),
        ("multiline-candidate-open", "let path = recent_candidate(\n    &paths,\n)?;\ns.request(Transition::Open(path.clone()), tx);", True),
        ("first-offer-checkpoint-open", "if let Some(offer) = offers.first() { s.request(Transition::Open(offer.checkpoint.clone()), tx); }", True),
        ("mapped-first-offer-open", "if let Some(path) = offers.first().map(|offer| offer.checkpoint.clone()) { s.request(Transition::Open(path.clone()), tx); }", True),
        ("stored-candidate-unwrap-open", "let selected = recent_candidate(&paths); if let Some(path) = selected { s.request(Transition::Open(path), tx); }", True),
        ("same-name-candidate-unwrap-open", "let selected = recent_candidate(&paths); if let Some(selected) = selected { s.request(Transition::Open(selected), tx); }", True),
        ("stored-candidate-clone-open", "let selected = recent_candidate(&paths); let path = selected.clone(); s.request(Transition::Open(path), tx);", True),
        ("unused-discovery-reference", "let offers = recent_offers(&paths); s.request(Transition::Open(path.clone()), tx);", False),
        ("offer-source-open", "let offers = recent_offers(&paths); s.request(Transition::Open(offer.source.clone()), tx);", False),
        ("unrelated-selected-name", "let offers = recent_offers(&paths); s.request(Transition::Open(selected_original), tx);", False),
        ("offer-object-open", "if let Some(offer) = offers.first() { s.request(Transition::Open(offer.source.clone()), tx); }", False),
        ("existence-check-open", "let has_recovery = !recent_offers(&paths).is_empty(); s.request(Transition::Open(has_recovery), tx);", False),
        ("unrelated-unwrap-open", "let selected_original = original_project(); if let Some(path) = selected_original { s.request(Transition::Open(path), tx); }", False),
        ("shadowed-checkpoint-open", "let path = original_project(); if let Some(path) = recent_candidate(&paths) { log(path); } s.request(Transition::Open(path), tx);", False),
        ("shadowed-checkpoint-open-inside", "let path = original_project(); if let Some(path) = recent_candidate(&paths) { s.request(Transition::Open(path), tx); }", True),
        ("tainted-shared-source-alias", "let source = original_project(); let selected = source.clone(); if let Some(source) = recent_candidate(&paths) { log(source); } s.request(Transition::Open(selected), tx);", False),
        ("transformed-checkpoint-open", "let selected = recent_candidate(&paths); let path = selected.with_file_name(\"other.rizz\"); s.request(Transition::Open(path), tx);", False),
        ("module-qualified-candidate-open", "if let Some(path) = recovery::recent_candidate(&paths) { s.request(Transition::Open(path), tx); }", True),
        ("char-literal-before-candidate-open", 'let quote = \'\\"\'; if let Some(path) = recent_candidate(&paths) { s.request(Transition::Open(path), tx); }', True),
        ("grouped-checkpoint-open", "s.request(Transition::Open((offer.checkpoint).clone()), tx);", True),
        ("mapped-away-candidate-open", "let path = recovery::recent_candidate(&paths).map(|_| original_project()); s.request(Transition::Open(path), tx);", False),
    ]
    for name, source, expected in cases:
        expect(name, module.opens_selected_checkpoint(source) is expected)

    portable = 'fn documents_dir() -> Option<PathBuf> { directories::UserDirs::new().and_then(|dirs| dirs.document_dir().map(PathBuf::from)) }'
    phantom = 'fn documents_dir() -> Option<PathBuf> { directories::UserDirs::new().and_then(|dirs| dirs.document_dir().map(PathBuf::from)).or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Documents"))) }'
    expect("portable-documents-shape-accepted", module.portable_documents_shape(portable))
    expect("phantom-userprofile-fallback-rejected", not module.portable_documents_shape(phantom))
    expect("missing-platform-documents-rejected", not module.portable_documents_shape('fn documents_dir() -> Option<PathBuf> { None }'))

    preparation = """fn prepare_project_home(home: &Path) -> Result<(), String> {
        std::fs::create_dir_all(home).map_err(|e| format!("New project: cannot create the project home {}: {e} — free the path or fix its permissions, then try again", home.display()))
    }
    pub fn save_dialog(s: &mut Studio, tx: &mut Tx, new: bool) {
        if new && let Err(msg) = prepare_project_home(&crate::projects_dir()) {
            s.notice = msg;
            return;
        }
    }
    #[cfg(test)]
    mod tests {}
    """
    expect("successor-preparation-shape-accepted", module.successor_preparation_shape(preparation))
    expect("successor-missing-retry-guidance-rejected", not module.successor_preparation_shape(preparation.replace(" — free the path or fix its permissions, then try again", "")))
    expect("bounded-welcome-notice-shape", module.bounded_welcome_notice_shape('fn wrap_notice(){} el().key("welcome-notice")'))
    expect("unbounded-welcome-notice-rejected", not module.bounded_welcome_notice_shape('el().key("welcome-notice")'))
    corrected_device_memory = """fn resolve(&mut self) {
        self.absent = None;
        if self.sel_id.is_none() && let Some(name) = self.sel_name.clone()
            && let Some(d) = self.devices.iter().find(|d| d.name == name)
        {
            self.sel_id = Some(d.id.clone());
        }
        let Some(id) = self.sel_id.clone() else { return; };
    }
    fn retry(s: &mut Studio) {
        let request = if remembered { Some(memory) } else { Some(AudioSettings::default()) };
        s.song.ctl.configure_output(request);
    }
    fn apply(s: &mut Studio) {
        let plain_default = req.device_id.is_none() && req.device_name.is_none() && req.sample_rate.is_none() && req.buffer_size.is_none();
    }
    """
    expect("corrected-device-memory-semantics-accepted", module.device_memory_semantics_shape(corrected_device_memory))
    c598_like_retry = corrected_device_memory.replace(
        "        let request = if remembered { Some(memory) } else { Some(AudioSettings::default()) };\n        s.song.ctl.configure_output(request);\n",
        "        let request = remembered.then(|| memory);\n        s.song.ctl.configure_output(request);\n",
    )
    expect("no-memory-retry-silent-rejected", not module.device_memory_semantics_shape(c598_like_retry))
    helper_default_retry = corrected_device_memory.replace("Some(AudioSettings::default())", "Some(system_default_request())")
    expect("helper-default-retry-shape-not-overconstrained", module.device_memory_semantics_shape(helper_default_retry))
    expect("nameless-plain-default-rejected", not module.device_memory_semantics_shape(corrected_device_memory.replace('req.device_name.is_none() && ', '')))
    name_after_guard = corrected_device_memory.replace('        if self.sel_id.is_none() && let Some(name) = self.sel_name.clone()\n            && let Some(d) = self.devices.iter().find(|d| d.name == name)\n        {\n            self.sel_id = Some(d.id.clone());\n        }\n', '')
    expect("name-only-memory-early-return-rejected", not module.device_memory_semantics_shape(name_after_guard))
    corrected_union_layout = """fn recovery_layout(count: usize, u: f32) -> (f32, f32) {
        let y_card = 133. * u;
        (56. * u, 1.)
    }
    pub fn view() {
        let region_bottom = strip_y - 18. * u - 8. * u;
        root.child(band.absolute(margin, 95.5 * u));
        band.size(band_w, 31. * u);
    }
    """
    expect("non-overlapping-welcome-union-accepted", module.welcome_union_layout_shape(corrected_union_layout))
    overlapping = corrected_union_layout.replace('let y_card = 133. * u;', 'let y_card = 96. * u;')
    expect("fixed-notice-recovery-overlap-rejected", not module.welcome_union_layout_shape(overlapping))
    forced_bottom = corrected_union_layout.replace('let region_bottom = strip_y - 18. * u - 8. * u;', 'let region_bottom = (strip_y - 18. * u - 8. * u).max(top + 120. * u);')
    expect("forced-bottom-overlap-rejected", not module.welcome_union_layout_shape(forced_bottom))
    unbounded_recovery_strip = """fn recovery_layout(count: usize, y_card: f32, u: f32) -> (f32, f32) {
        let card = if count == 1 { 56. * u } else { 30. * u + (count.min(4) as f32) * 30. * u + 10. * u };
        let shift = (y_card + card + 14. * u - 128. * u).max(0.);
        (card, shift)
    }
    pub fn view() {
        let mut card = el().key(\"welcome-recovery\").size(card_w, recovery_card_h);
    }
    """
    expect("unbounded-recovery-strip-shape-rejected", not module.welcome_recovery_strip_shape(unbounded_recovery_strip))
    bounded_recovery_strip = unbounded_recovery_strip.replace(
        "fn recovery_layout(count: usize, y_card: f32, u: f32)",
        "fn recovery_layout(count: usize, y_card: f32, h: f32, u: f32)",
    )
    expect("bounded-recovery-strip-shape-accepted", module.welcome_recovery_strip_shape(bounded_recovery_strip))

    expect("clean-welcome-test-hygiene-accepted", module.welcome_test_hygiene_shape(bounded_recovery_strip))
    expect("throwaway-zoom-probe-rejected", not module.welcome_test_hygiene_shape(bounded_recovery_strip + '\nfn zz_zoom_probe_throwaway() { eprintln!("PROBE zoom-input"); }'))

    zero_cap_shape = 'fn recovery_layout(count: usize, y_card: f32, u: f32, h: f32) -> (f32, f32) { let cap = (h - 250. * u - 18. * u - 8. * u - y_card).max(0.); (0., 0.) } pub fn view() { card = card.child(interior.absolute(0., 0.)); card = card.child(el().key("welcome-recovery-dismiss")); }'
    expect("zero-cap-fixed-dismiss-surface-rejected", not module.welcome_recovery_usable_surface_shape(zero_cap_shape))
    expect("redesigned-recovery-surface-not-overconstrained", module.welcome_recovery_usable_surface_shape('fn recovery_layout(count: usize, y_card: f32, u: f32, h: f32) -> (f32, f32) { let cap = (h - 250. * u - 18. * u - 8. * u - y_card).max(0.); (0., 0.) } pub fn view() { card = card.child(el().key("welcome-recovery-modal")); }'))
    helperless_modal = 'pub fn render_welcome() { card = card.child(el().key("welcome-recovery-modal").child(el().key("welcome-recovery-dismiss"))); }'
    expect("helperless-modal-usable-surface-admitted-for-runtime", module.welcome_recovery_usable_surface_shape(helperless_modal))
    expect("helperless-modal-strip-shape-admitted-for-runtime", module.welcome_recovery_strip_shape(helperless_modal))
    expect("helperless-modal-union-shape-admitted-for-runtime", module.welcome_union_layout_shape(helperless_modal))
    renamed_cap = zero_cap_shape.replace('fn recovery_layout', 'fn recovery_metrics')
    expect("renamed-zero-cap-shape-still-rejected", not module.welcome_recovery_usable_surface_shape(renamed_cap))

    modal_welcome = 'pub fn view() { root.child(el().key("welcome-recovery")); }'
    capture_with_offers_guard = 'pub(crate) fn studio_key_capture() { if s.prompt || s.welcome.as_ref().is_some_and(|w| !w.offers().is_empty()) { return false; } }'
    capture_with_raw_guard = 'pub(crate) fn studio_key_capture() { if s.prompt || s.welcome.as_ref().is_some_and(|w| !w.recovery.is_empty() && !w.recovery_dismissed) { return false; } }'
    capture_without_guard = 'pub(crate) fn studio_key_capture() { if s.prompt { return false; } }'
    capture_without_dismissal_guard = 'pub(crate) fn studio_key_capture() { if s.welcome.as_ref().is_some_and(|w| !w.recovery.is_empty()) { return false; } }'
    expect("offers-space-capture-guard-accepted", module.welcome_recovery_space_capture_shape(capture_with_offers_guard, modal_welcome))
    expect("raw-space-capture-guard-accepted", module.welcome_recovery_space_capture_shape(capture_with_raw_guard, modal_welcome))
    expect("missing-space-capture-guard-rejected", not module.welcome_recovery_space_capture_shape(capture_without_guard, modal_welcome))
    expect("dismissal-unaware-space-capture-guard-rejected", not module.welcome_recovery_space_capture_shape(capture_without_dismissal_guard, modal_welcome))
    early_test_import = '#[cfg(test)]\nuse super::*;\n' + capture_with_raw_guard
    expect("early-cfg-test-does-not-hide-capture-guard", module.welcome_recovery_space_capture_shape(early_test_import, modal_welcome))
    print("composition-source helper fixtures: 55 passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
