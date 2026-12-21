#![recursion_limit = "1024"]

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
    let lfo_boundary_range = match vectors::validate_lfo_boundary_range_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let filter_key_track = match vectors::validate_filter_key_track_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let matrix_route_diff = match vectors::validate_matrix_route_diff_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let filter_match = match vectors::validate_filter_match_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let bend = match vectors::validate_bend_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let voice_count = match vectors::validate_voice_count_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let macro_multi = match vectors::validate_macro_multi_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let matrix_search = match vectors::validate_matrix_search_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let envelope_axis = match vectors::validate_envelope_axis_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let patch_origin = match vectors::validate_patch_origin_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let measure_precision = match vectors::validate_measure_precision_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let pinned_performance = match vectors::validate_pinned_performance_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let lfo_cycle_count = match vectors::validate_lfo_cycle_count_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let label_elision = match vectors::validate_label_elision_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let empty_browser = match vectors::validate_empty_browser_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let envelope_endpoint = match vectors::validate_envelope_endpoint_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let oscillator_position = match vectors::validate_oscillator_position_vectors(target) {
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
    let preset_dirty = match vectors::validate_preset_dirty_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let glide_readout = match vectors::validate_glide_readout_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let drive_pair = match vectors::validate_drive_pair_readout_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let unison = match vectors::validate_unison_vectors(target) {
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
    let cascade = match vectors::validate_cascade_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let vowel = match vectors::validate_vowel_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let keybed_span = vectors::validate_keybed_span_vectors();
    let query_wrap = match vectors::validate_query_wrap_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let warp_pair = match vectors::validate_warp_pair_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let spread_pair = match vectors::validate_spread_pair_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let envelope_curve = match vectors::validate_envelope_curve_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let lfo_timing = match vectors::validate_lfo_timing_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let macro_pair = match vectors::validate_macro_pair_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let bend_range = match vectors::validate_bend_range_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let key_routing = match vectors::validate_key_routing_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let random_routing = match vectors::validate_random_routing_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let pattern_count = match vectors::validate_pattern_count_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let drive_path = match vectors::validate_drive_path_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let meta_search = match vectors::validate_meta_search_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let retrig_text = match vectors::validate_retrig_text_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let osc_mix = match vectors::validate_osc_mix_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let env_time_sum = match vectors::validate_env_time_sum_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let filter_route = match vectors::validate_filter_route_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let voice_mode = match vectors::validate_voice_mode_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let lfo_shape = match vectors::validate_lfo_shape_vectors(target) {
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
    let preset_tag = match vectors::validate_preset_tag_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let macro_slots = match vectors::validate_macro_slots_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let drive_mix = match vectors::validate_drive_mix_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let env_velocity = match vectors::validate_env_velocity_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let browser_count = match vectors::validate_browser_count_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let gain_pair = match vectors::validate_gain_pair_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let glide_trigger = match vectors::validate_glide_trigger_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let polyphony = match vectors::validate_polyphony_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let lfo_origin = match vectors::validate_lfo_origin_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let lfo_bipolar_out = match vectors::validate_lfo_bipolar_out_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let osc_random = match vectors::validate_osc_random_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let res_pair = match vectors::validate_res_pair_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let key_range = match vectors::validate_key_range_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let matrix_via = match vectors::validate_matrix_via_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let env_sustain = match vectors::validate_env_sustain_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let bank_partition = match vectors::validate_bank_partition_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let stealing = match vectors::validate_stealing_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let cursor_stable = match vectors::validate_cursor_stable_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let pwm = match vectors::validate_pwm_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let env_display = match vectors::validate_env_display_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let matrix_src = match vectors::validate_matrix_src_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let drive_sat = match vectors::validate_drive_sat_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let lfo_freq = match vectors::validate_lfo_freq_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let preset_color = match vectors::validate_preset_color_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let macro_cur = match vectors::validate_macro_cur_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let cascade_slope = match vectors::validate_cascade_slope_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let voice_total = match vectors::validate_voice_total_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let browser_reset = match vectors::validate_browser_reset_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let tag_search = match vectors::validate_tag_search_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let pitch_bend = match vectors::validate_pitch_bend_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let warp_mode = match vectors::validate_warp_mode_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let env_assign = match vectors::validate_env_assign_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let glide_mode = match vectors::validate_glide_mode_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let unison_detune = match vectors::validate_unison_detune_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let step_edit = match vectors::validate_step_edit_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let preset_genre = match vectors::validate_preset_genre_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let output_level = match vectors::validate_output_level_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let key_follow = match vectors::validate_key_follow_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let matrix_clear = match vectors::validate_matrix_clear_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let env_velocity2 = match vectors::validate_env_velocity2_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let retrig_choice = match vectors::validate_retrig_choice_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let cutoff_couple = match vectors::validate_cutoff_couple_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let preset_morph = match vectors::validate_preset_morph_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let bipolar_depth = match vectors::validate_bipolar_depth_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let lfo_step_shape = match vectors::validate_lfo_step_shape_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let curve_amount = match vectors::validate_curve_amount_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let delay_fade = match vectors::validate_delay_fade_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let legato_phase = match vectors::validate_legato_phase_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let choice_label = match vectors::validate_choice_label_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let attack_curve = match vectors::validate_attack_curve_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let mod_wheel = match vectors::validate_mod_wheel_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let browser_count2 = match vectors::validate_browser_count2_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let preset_tags = match vectors::validate_preset_tags_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let table_scan = match vectors::validate_table_scan_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let res_pole = match vectors::validate_res_pole_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let non_finite = match vectors::validate_non_finite_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let undo_entry = match vectors::validate_undo_entry_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let noise_core = match vectors::validate_noise_core_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let step_glide = match vectors::validate_step_glide_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let phase_offset = match vectors::validate_phase_offset_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let osc_spread = match vectors::validate_osc_spread_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let env2_roles = match vectors::validate_env2_roles_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let preset_dirt = match vectors::validate_preset_dirt_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let hz_entry = match vectors::validate_hz_entry_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let matrix_sort = match vectors::validate_matrix_sort_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let lfo_count = match vectors::validate_lfo_count_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let pan = match vectors::validate_pan_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let env_loop = match vectors::validate_env_loop_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let macro_map = match vectors::validate_macro_map_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let velocity_curve = match vectors::validate_velocity_curve_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let grid_snap = match vectors::validate_grid_snap_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let preset_bank_nav = match vectors::validate_preset_bank_nav_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let sync_origin = match vectors::validate_sync_origin_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let filter_mix = match vectors::validate_filter_mix_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let midi_cc = match vectors::validate_midi_cc_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let aftertouch = match vectors::validate_aftertouch_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let preset_morph_honesty = match vectors::validate_preset_morph_honesty_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let glide_poly = match vectors::validate_glide_poly_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let step_values = match vectors::validate_step_values_vectors(target) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let voice_steal = match vectors::validate_voice_steal_vectors() {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            std::process::exit(1);
        }
    };
    let tuning = match vectors::validate_tuning_vectors(target) {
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
    let automation_lane = match vectors::validate_automation_lane_vectors() {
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
    let focus_traversal = match vectors::validate_focus_traversal_vectors(target) {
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
            "automation_lane_edit_case_count": automation_lane.edit_case_count,
            "peak_indicator_reset_focus_order": peak_indicator.reset_focus_order,
            "replacement_confirmation_case_count": replacement_confirmation.case_count,
            "focus_traversal_case_count": focus_traversal.traversal_cases.len(),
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
            "lfo_boundary_range": lfo_boundary_range,
            "filter_key_track": filter_key_track,
            "matrix_route_diff": matrix_route_diff,
            "filter_match": filter_match,
            "bend": bend,
            "voice_count": voice_count,
            "macro_multi": macro_multi,
            "matrix_search": matrix_search,
            "envelope_axis": envelope_axis,
            "patch_origin": patch_origin,
            "measure_precision": measure_precision,
            "pinned_performance": pinned_performance,
            "lfo_cycle_count": lfo_cycle_count,
            "label_elision": label_elision,
            "empty_browser": empty_browser,
            "envelope_endpoint": envelope_endpoint,
            "oscillator_position": oscillator_position,
            "matrix_slot": matrix_slot,
            "preset_dirty": preset_dirty,
            "glide_readout": glide_readout,
            "drive_pair": drive_pair,
            "unison": unison,
            "velocity_routing": velocity_routing,
            "cascade": cascade,
            "vowel": vowel,
            "keybed_span": keybed_span,
            "query_wrap": query_wrap,
            "warp_pair": warp_pair,
            "spread_pair": spread_pair,
            "envelope_curve": envelope_curve,
            "lfo_timing": lfo_timing,
            "macro_pair": macro_pair,
            "bend_range": bend_range,
            "key_routing": key_routing,
            "random_routing": random_routing,
            "pattern_count": pattern_count,
            "drive_path": drive_path,
            "meta_search": meta_search,
            "retrig_text": retrig_text,
            "osc_mix": osc_mix,
            "env_time_sum": env_time_sum,
            "filter_route": filter_route,
            "voice_mode": voice_mode,
            "lfo_shape": lfo_shape,
            "depth_pair": depth_pair,
            "preset_tag": preset_tag,
            "macro_slots": macro_slots,
            "drive_mix": drive_mix,
            "env_velocity": env_velocity,
            "browser_count": browser_count,
            "gain_pair": gain_pair,
            "glide_trigger": glide_trigger,
            "polyphony": polyphony,
            "lfo_origin": lfo_origin,
            "lfo_bipolar_out": lfo_bipolar_out,
            "osc_random": osc_random,
            "res_pair": res_pair,
            "key_range": key_range,
            "matrix_via": matrix_via,
            "env_sustain": env_sustain,
            "bank_partition": bank_partition,
            "stealing": stealing,
            "cursor_stable": cursor_stable,
            "pwm": pwm,
            "env_display": env_display,
            "matrix_src": matrix_src,
            "drive_sat": drive_sat,
            "lfo_freq": lfo_freq,
            "preset_color": preset_color,
            "macro_cur": macro_cur,
            "cascade_slope": cascade_slope,
            "voice_total": voice_total,
            "browser_reset": browser_reset,
            "tag_search": tag_search,
            "pitch_bend": pitch_bend,
            "warp_mode": warp_mode,
            "env_assign": env_assign,
            "glide_mode": glide_mode,
            "unison_detune": unison_detune,
            "step_edit": step_edit,
            "preset_genre": preset_genre,
            "output_level": output_level,
            "key_follow": key_follow,
            "matrix_clear": matrix_clear,
            "env_velocity2": env_velocity2,
            "retrig_choice": retrig_choice,
            "cutoff_couple": cutoff_couple,
            "preset_morph": preset_morph,
            "bipolar_depth": bipolar_depth,
            "lfo_step_shape": lfo_step_shape,
            "curve_amount": curve_amount,
            "delay_fade": delay_fade,
            "legato_phase": legato_phase,
            "choice_label": choice_label,
            "attack_curve": attack_curve,
            "mod_wheel": mod_wheel,
            "browser_count2": browser_count2,
            "preset_tags": preset_tags,
            "table_scan": table_scan,
            "res_pole": res_pole,
            "non_finite": non_finite,
            "undo_entry": undo_entry,
            "noise_core": noise_core,
            "step_glide": step_glide,
            "phase_offset": phase_offset,
            "osc_spread": osc_spread,
            "env2_roles": env2_roles,
            "preset_dirt": preset_dirt,
            "hz_entry": hz_entry,
            "matrix_sort": matrix_sort,
            "lfo_count": lfo_count,
            "pan": pan,
            "env_loop": env_loop,
            "macro_map": macro_map,
            "velocity_curve": velocity_curve,
            "grid_snap": grid_snap,
            "preset_bank_nav": preset_bank_nav,
            "sync_origin": sync_origin,
            "filter_mix": filter_mix,
            "midi_cc": midi_cc,
            "aftertouch": aftertouch,
            "preset_morph_honesty": preset_morph_honesty,
            "glide_poly": glide_poly,
            "step_values": step_values,
            "voice_steal": voice_steal,
            "tuning": tuning,
            "voice_section": voice_section,
            "macro_strip": macro_strip,
            "performance_mappings": performance_mappings,
            "macro_base": macro_base,
            "portable_bank": portable_bank,
            "automation_lane": automation_lane,
            "peak_indicator": peak_indicator,
            "replacement_confirmation": replacement_confirmation,
            "focus_traversal": focus_traversal,
        }))
        .expect("serialize vector reports")
    );
}
