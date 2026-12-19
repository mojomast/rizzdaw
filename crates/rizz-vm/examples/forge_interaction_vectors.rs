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
    let voice_section = match vectors::validate_voice_section_vectors(target) {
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
            "filter_response_focus_count": filter_response.focus_order.len(),
            "oscillator_section_focus_count": oscillator_section.focus_order.len(),
            "lfo_section_focus_count": lfo_section.focus_order.len(),
            "matrix_section_row_count": matrix_section.compact.row_count,
            "voice_section_focus_count": voice_section.focus_order.len(),
            "peak_indicator_reset_focus_order": peak_indicator.reset_focus_order,
            "reports": reports,
            "direct_reports": direct_reports,
            "topology_reports": topology_reports,
            "stale_apply": stale_apply,
            "rotary": rotary,
            "accessibility": accessibility,
            "factory_browser": factory_browser,
            "session_workflow": session_workflow,
            "envelope_adsr": envelope_adsr,
            "filter_response": filter_response,
            "oscillator_section": oscillator_section,
            "lfo_section": lfo_section,
            "matrix_section": matrix_section,
            "voice_section": voice_section,
            "peak_indicator": peak_indicator,
        }))
        .expect("serialize vector reports")
    );
}
