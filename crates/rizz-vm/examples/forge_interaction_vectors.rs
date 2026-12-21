#![recursion_limit = "256"]

//! Replay and print the canonical paired Forge interaction vectors.
//! The JSON report is host-independent scalar, rotary, direct-visual,
//! structural and accessibility evidence; consumers still test native event
//! routing separately.
use rizz_core::{DeviceId, TrackId};
use rizz_vm::forge::{Target, vectors};
use serde_json::json;

fn main() {
    let target = Target {
        track: TrackId::new(),
        slot: DeviceId::new(),
        revision: 1,
    };
    let mut reports = Vec::new();
    for vector in vectors::scalar_vectors() {
        match vectors::validate_scalar_vector(vector, target) {
            Ok(report) => reports.push(report),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    let mut direct_reports = Vec::new();
    for vector in vectors::direct_vectors() {
        match vectors::validate_direct_vector(vector, target) {
            Ok(report) => direct_reports.push(report),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    let mut topology_reports = Vec::new();
    for vector in vectors::topology_vectors() {
        match vectors::validate_topology_vector(vector, target) {
            Ok(report) => topology_reports.push(report),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        }
    }
    let stale_apply = match vectors::validate_stale_apply_fixture(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let rotary = match vectors::validate_rotary_control_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let accessibility = match vectors::validate_accessibility_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let factory_browser = match vectors::validate_factory_browser_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let session_workflow = match vectors::validate_session_workflow(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let envelope_adsr = match vectors::validate_envelope_adsr_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let auxiliary_envelopes = match vectors::validate_auxiliary_envelope_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let filter_response = match vectors::validate_filter_response_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let oscillator_section = match vectors::validate_oscillator_section_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let lfo_section = match vectors::validate_lfo_section_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let matrix_section = match vectors::validate_matrix_section_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let matrix_inspection = match vectors::validate_matrix_inspection_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let audition_touch = match vectors::validate_audition_touch_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let keybed = match vectors::validate_keybed_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let draft_compare = match vectors::validate_draft_compare_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let patch_diff = match vectors::validate_patch_diff_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let filter_span = match vectors::validate_filter_span_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let matrix_slot = match vectors::validate_matrix_slot_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let depth_pair = match vectors::validate_depth_pair_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let velocity_routing = match vectors::validate_velocity_routing_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let voice_section = match vectors::validate_voice_section_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let macro_strip = match vectors::validate_macro_strip_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let performance_mappings = match vectors::validate_performance_mapping_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let macro_base = match vectors::validate_macro_base_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let portable_bank = match vectors::validate_portable_bank_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let peak_indicator = match vectors::validate_peak_indicator_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let replacement_confirmation = match vectors::validate_replacement_confirmation_vectors(target)
    {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "vector_count": reports.len(),
            "direct_vector_count": direct_reports.len(),
            "topology_vector_count": topology_reports.len(),
            "rotary_control_count": rotary.controls.len(),
            "accessibility_control_count": accessibility.controls.len(),
            "factory_browser_row_count": factory_browser.compact.row_count,
            "session_workflow_reopen_revision": session_workflow.reopened_revision,
            "envelope_adsr_focus_count": envelope_adsr.focus_order.len(),
            "auxiliary_envelope_target_count": auxiliary_envelopes.target_selection.targets.len(),
            "filter_response_focus_count": filter_response.focus_order.len(),
            "oscillator_section_focus_count": oscillator_section.focus_order.len(),
            "lfo_section_focus_count": lfo_section.focus_order.len(),
            "matrix_section_row_count": matrix_section.compact.row_count,
            "matrix_inspection_route_count": matrix_inspection.inspection.total_route_count,
            "matrix_inspection_removal_case_count": matrix_inspection.removal_cases.len(),
            "audition_touch_control_count": audition_touch.control_count,
            "keybed_compact_key_count": keybed.compact_white_key_count + keybed.compact_black_key_count,
            "draft_compare_restore_focus_order": draft_compare.restore_focus_order,
            "voice_section_focus_count": voice_section.focus_order.len(),
            "macro_strip_lane_count": macro_strip.compact.items.len(),
            "performance_mapping_lane_count": performance_mappings.lane_count,
            "macro_base_case_count": macro_base.case_count,
            "portable_bank_case_count": portable_bank.provenance_case_count,
            "peak_indicator_reset_focus_order": peak_indicator.reset_focus_order,
            "replacement_confirmation_case_count": replacement_confirmation.case_count,
            "reports": reports,
            "direct_reports": direct_reports,
            "topology_reports": topology_reports,
            "stale_apply": stale_apply,
            "rotary": rotary,
            "accessibility": accessibility,
            "factory_browser": factory_browser,
            "session_workflow": session_workflow,
            "envelope_adsr": envelope_adsr,
            "auxiliary_envelopes": auxiliary_envelopes,
            "filter_response": filter_response,
            "oscillator_section": oscillator_section,
            "lfo_section": lfo_section,
            "matrix_section": matrix_section,
            "matrix_inspection": matrix_inspection,
            "audition_touch": audition_touch,
            "keybed": keybed,
            "draft_compare": draft_compare,
            "patch_diff": patch_diff,
            "filter_span": filter_span,
            "matrix_slot": matrix_slot,
            "depth_pair": depth_pair,
            "velocity_routing": velocity_routing,
            "voice_section": voice_section,
            "macro_strip": macro_strip,
            "performance_mappings": performance_mappings,
            "macro_base": macro_base,
            "portable_bank": portable_bank,
            "peak_indicator": peak_indicator,
            "replacement_confirmation": replacement_confirmation,
        }))
        .expect("serialize vector reports")
    );
}
