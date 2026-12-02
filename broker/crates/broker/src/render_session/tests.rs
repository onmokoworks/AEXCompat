use super::protocol::{
    DiagnosticWorldLayout, FrameDone, FrameDoneOutput, FrameReturnMessage,
    PluginDataEffectSelector, SessionOpenRequest, append_plugin_data_selector_args,
    session_command,
};
use super::session::RenderSession;
use super::shared_memory::{SECTION_HARD_CAP_BYTES, SLOT_ALIGNMENT, SessionGeometry, depth_code};
use super::validation::{
    CloseReportInvariant, MAX_RESIZE_DIMENSION, admissible_return_message, final_report_clean,
    is_fatal_session_error, propagate_world_reclamation, valid_dependency_basename,
    validate_abandoned_smart_untouched_close, validate_close_report, validate_final_report,
};
use super::{FinalReportValidation, discovery};
use crate::image_render::{MAX_DIMENSION, RenderGpuBackend, RenderPixelFormat};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

#[test]
fn route_mismatch_requires_smart_error_and_non_smart_flags() {
    let report = json!({"v": 1, "type": "frame_done", "frame_index": 0,
        "status": "error", "render_error": -49,
        "route_mismatch": {"reason": "smart_render_not_advertised", "advertised_out_flags2": 8}});
    let done: FrameDone = serde_json::from_value(report.clone()).unwrap();
    assert!(!done.malformed_route_mismatch(true));
    assert!(done.malformed_route_mismatch(false));
    for (key, value) in [
        ("status", json!("ok")),
        ("render_error", json!(-40)),
        ("smart_output_untouched", json!(true)),
        ("missing_dependency", json!("runtime.dll")),
        (
            "route_mismatch",
            json!({"reason": "smart_render_not_advertised", "advertised_out_flags2": 1024}),
        ),
        (
            "route_mismatch",
            json!({"reason": "unknown", "advertised_out_flags2": 8}),
        ),
    ] {
        let mut bad = report.clone();
        bad[key] = value;
        let done: FrameDone = serde_json::from_value(bad).unwrap();
        assert!(done.malformed_route_mismatch(true));
    }
    for flags in [json!(-1), json!(4294967296u64), json!("8"), Value::Null] {
        let mut bad = report.clone();
        bad["route_mismatch"]["advertised_out_flags2"] = flags;
        assert!(serde_json::from_value::<FrameDone>(bad).is_err());
    }
}

#[test]
fn diagnostic_world_layout_is_bounded_before_worker_launch() {
    let layout = DiagnosticWorldLayout {
        input_row_padding: 16,
        input_padding_byte: None,
        input_pixel_format: None,
        output_row_padding: 8,
        input_origin_x: -3,
        input_origin_y: 4,
        request_rect: Some([2, 1, 7, 5]),
        extent_hint: Some([1, 0, 8, 6]),
    };
    assert_eq!(
        layout
            .encoded(9, 7, RenderPixelFormat::Argb8, true)
            .unwrap(),
        "v1|16|8|-3|4|2|1|7|5|1|0|8|6"
    );
    assert_eq!(
        DiagnosticWorldLayout {
            input_padding_byte: Some(0),
            ..layout
        }
        .encoded(9, 7, RenderPixelFormat::Argb8, true)
        .unwrap(),
        "v2|16|8|-3|4|2|1|7|5|1|0|8|6|0"
    );
    assert_eq!(
        DiagnosticWorldLayout {
            input_pixel_format: Some(RenderPixelFormat::Argb16),
            ..layout
        }
        .encoded(9, 7, RenderPixelFormat::Argb8, true)
        .unwrap(),
        "v3|16|8|-3|4|2|1|7|5|1|0|8|6|90|8"
    );
    assert!(
        layout
            .encoded(9, 7, RenderPixelFormat::Argb8, false)
            .is_err()
    );
    assert!(
        layout
            .encoded(6, 7, RenderPixelFormat::Argb8, true)
            .is_err()
    );
    let padded = DiagnosticWorldLayout {
        input_row_padding: 2,
        ..layout
    };
    assert!(
        padded
            .encoded(9, 7, RenderPixelFormat::Argb8, true)
            .is_err()
    );
    let excessive = DiagnosticWorldLayout {
        output_row_padding: 260,
        ..layout
    };
    assert!(
        excessive
            .encoded(9, 7, RenderPixelFormat::Argb8, true)
            .is_err()
    );
}

#[test]
fn plugin_data_effect_selector_is_exact_and_bounded() {
    let selector = PluginDataEffectSelector {
        index: 63,
        match_name_hex: "5365636f6e64".to_lowercase(),
    };
    assert_eq!(
        selector.encoded().unwrap(),
        "v1|63|5365636f6e64".to_lowercase()
    );
    let mut args = vec!["worker-prefix".to_owned()];
    append_plugin_data_selector_args(&mut args, Some(&selector)).unwrap();
    assert_eq!(
        args,
        [
            "worker-prefix",
            "--plugin-data-selector-v1",
            "v1|63|5365636f6e64"
        ]
        .map(str::to_lowercase)
    );
    let request: serde_json::Value = serde_json::from_str(
        &discovery::inspect_plugin_request_json(4, 9, Some(&selector)).unwrap(),
    )
    .unwrap();
    assert_eq!(
        request,
        serde_json::json!({
            "v": 1,
            "type": "inspect_plugin",
            "plugin_index": 4,
            "request_index": 9,
            "effect_index": 63,
            "effect_match_name_hex": "5365636f6e64".to_lowercase(),
        })
    );
    let default_request: serde_json::Value =
        serde_json::from_str(&discovery::inspect_plugin_request_json(4, 9, None).unwrap()).unwrap();
    assert_eq!(default_request.as_object().unwrap().len(), 4);
    let matching_report = serde_json::json!({
        "plugin_data": {
            "selected_index": 63,
            "registrations": (0..64).map(|index| serde_json::json!({
                "index": index,
                "match_name_hex": if index == 63 {
                    "5365636f6e64".to_lowercase()
                } else {
                    format!("{index:02x}")
                }
            })).collect::<Vec<_>>()
        }
    });
    assert!(discovery::report_matches_plugin_data_selector(
        &matching_report,
        Some(&selector)
    ));
    for mismatched in [
        serde_json::json!({"plugin_data": null}),
        serde_json::json!({"plugin_data": {"selected_index": 62, "registrations": []}}),
        serde_json::json!({"plugin_data": {"selected_index": 63, "registrations": []}}),
    ] {
        assert!(!discovery::report_matches_plugin_data_selector(
            &mismatched,
            Some(&selector)
        ));
    }
    for selector in [
        PluginDataEffectSelector {
            index: 64,
            match_name_hex: "61".into(),
        },
        PluginDataEffectSelector {
            index: 1,
            match_name_hex: String::new(),
        },
        PluginDataEffectSelector {
            index: 1,
            match_name_hex: "A1".into(),
        },
        PluginDataEffectSelector {
            index: 1,
            match_name_hex: "00".into(),
        },
    ] {
        assert!(selector.encoded().is_err());
    }
}

#[test]
fn session_geometry_slot_layout_matches_the_protocol() {
    let geometry = SessionGeometry {
        width: 33,
        height: 17,
        output_capacity_width: 33,
        output_capacity_height: 17,
        pixel_format: RenderPixelFormat::Argb16,
        layer_slot_count: 0,
        native_input: false,
    };
    assert_eq!(geometry.input_slot_bytes(), 33 * 17 * 4); // 2244
    assert_eq!(geometry.output_slot_bytes(), 33 * 17 * 8); // 4488
    // Slots are 4096-aligned after the one-page header (protocol §6).
    assert_eq!(geometry.output_slot_offset() % SLOT_ALIGNMENT, 0);
    assert_eq!(geometry.output_slot_offset(), 4096 + 4096);
    // The section holds only header + input + output (#268); layers travel
    // as inherited file handles, so layer_slot_count no longer sizes it.
    assert_eq!(geometry.section_bytes(), 4096 + 4096 + 8192);
    let native = SessionGeometry {
        native_input: true,
        ..geometry
    };
    assert_eq!(native.input_slot_bytes(), 33 * 17 * 8);
    assert_eq!(native.output_slot_offset(), 4096 + 8192);
    assert_eq!(native.header_version(), 4);
    assert_eq!(geometry.header_version(), 3);
}

#[test]
fn section_bytes_ignore_layer_count() {
    // Layer pixels left the section (#268), so a section with many layers is
    // byte-for-byte the same size as one with none: header + input + output.
    let base = SessionGeometry {
        width: 8,
        height: 8,
        output_capacity_width: 8,
        output_capacity_height: 8,
        pixel_format: RenderPixelFormat::Argb8,
        layer_slot_count: 0,
        native_input: false,
    };
    let with_layers = SessionGeometry {
        layer_slot_count: 64,
        ..base
    };
    assert_eq!(base.section_bytes(), with_layers.section_bytes());
    // header(4096) + align(8*8*4=256 -> 4096) + align(8*8*4=256 -> 4096).
    assert_eq!(base.section_bytes(), 4096 + 4096 + 4096);
}

#[test]
fn worst_case_expanded_section_stays_under_the_cap() {
    // The largest representable section is a max-dimension 32-bit-float
    // render whose output expands to the resize bound: header + input
    // (4096*4096*4 = 64 MiB) + output (4096*4096*16 = 256 MiB) ~= 320 MiB,
    // far under the 1 GiB hard cap, for any layer count (#268).
    let geometry = SessionGeometry {
        width: MAX_DIMENSION,
        height: MAX_DIMENSION,
        output_capacity_width: MAX_RESIZE_DIMENSION,
        output_capacity_height: MAX_RESIZE_DIMENSION,
        pixel_format: RenderPixelFormat::Argb32f,
        layer_slot_count: 64,
        native_input: false,
    };
    assert!(geometry.section_bytes() as u64 <= SECTION_HARD_CAP_BYTES);
}

#[test]
fn frame_done_parsing_is_strict_about_unknown_fields() {
    let ok: Result<FrameDone, _> = serde_json::from_str(
        r#"{"v":1,"type":"frame_done","frame_index":0,"status":"ok",
                "output":{"width":1,"height":1,"rowbytes":4,"pixel_format":"argb8",
                          "packed_bytes":4,"guards_intact":true},
                "render_error":0,"generation":1}"#,
    );
    assert!(ok.is_ok());
    assert!(ok.unwrap().performance.is_none());
    let measured: FrameDone = serde_json::from_str(
        r#"{"v":1,"type":"frame_done","frame_index":0,"status":"ok",
            "render_error":0,"generation":1,
            "performance":{"worker_setup_ns":120,"worker_render_ns":900,
                "render_selector_ns":500,"worker_finalize_ns":80}}"#,
    )
    .unwrap();
    assert_eq!(
        measured.performance.as_ref().unwrap().render_selector_ns,
        Some(500)
    );
    let unavailable: FrameDone = serde_json::from_str(
        r#"{"v":1,"type":"frame_done","frame_index":0,"status":"ok",
            "render_error":0,"generation":1,
            "performance":{"worker_setup_ns":null,"worker_render_ns":null,
                "render_selector_ns":null,"worker_finalize_ns":null}}"#,
    )
    .unwrap();
    assert!(
        unavailable
            .performance
            .unwrap()
            .render_selector_ns
            .is_none()
    );
    let invalid_performance: Result<FrameDone, _> = serde_json::from_str(
        r#"{"v":1,"type":"frame_done","frame_index":0,"status":"ok",
            "render_error":0,"generation":1,
            "performance":{"worker_setup_ns":1,"worker_render_ns":2,
                "render_selector_ns":1,"worker_finalize_ns":1,"surprise":true}}"#,
    );
    assert!(invalid_performance.is_err());
    let unknown: Result<FrameDone, _> = serde_json::from_str(
        r#"{"v":1,"type":"frame_done","frame_index":0,"status":"ok",
                "render_error":0,"generation":1,"surprise":true}"#,
    );
    assert!(unknown.is_err());
    let error_shape: FrameDone = serde_json::from_str(
        r#"{"v":1,"type":"frame_done","frame_index":3,"status":"error","render_error":-40}"#,
    )
    .unwrap();
    assert!(error_shape.output.is_none());
    assert!(error_shape.generation.is_none());
    assert_eq!(error_shape.render_error, -40);
    assert!(error_shape.missing_dependency.is_none());
    let dependency_error: FrameDone = serde_json::from_str(
        r#"{"v":1,"type":"frame_done","frame_index":4,"status":"error",
                "render_error":-47,"missing_dependency":"fixture_delay.dll"}"#,
    )
    .unwrap();
    assert!(valid_dependency_basename(
        dependency_error.missing_dependency.as_deref().unwrap()
    ));
    assert!(!valid_dependency_basename("..\\escape.dll"));
}

#[test]
fn rendered_frame_depth_provenance_distinguishes_fallback_and_rejects_malformed_capture() {
    let mut output: FrameDoneOutput = serde_json::from_value(serde_json::json!({
        "width": 1, "height": 1, "rowbytes": 8, "pixel_format": "argb16",
        "packed_bytes": 8, "guards_intact": true,
        "advertised_out_flags": 0, "advertised_out_flags2": 0,
        "advertised_depth_supported": false,
        "planned_dispatch_pixel_bytes": 4, "dispatch_pixel_bytes": 4
    }))
    .unwrap();
    let fallback = output.depth_provenance(8, false).unwrap().unwrap();
    assert!(!fallback.advertised_depth_supported);
    assert_eq!(fallback.planned_dispatch_pixel_bytes, Some(4));
    assert_eq!(fallback.dispatch_pixel_bytes, Some(4));

    output.dispatch_pixel_bytes = Some(16);
    assert_eq!(
        output
            .depth_provenance(8, false)
            .unwrap()
            .unwrap()
            .dispatch_pixel_bytes,
        Some(16)
    );
    output.dispatch_pixel_bytes = Some(12);
    assert!(output.depth_provenance(8, false).is_err());
    output.dispatch_pixel_bytes = None;
    assert!(output.depth_provenance(8, false).is_err());
    output.dispatch_pixel_bytes = Some(4);
    output.advertised_depth_supported = Some(true);
    assert!(output.depth_provenance(8, false).is_err());
    output.advertised_depth_supported = Some(false);
    output.planned_dispatch_pixel_bytes = Some(8);
    output.dispatch_pixel_bytes = Some(8);
    assert!(output.depth_provenance(8, false).is_err());
}

#[test]
fn rendered_frame_depth_provenance_narrows_smart_float_on_classic_path() {
    const DEEP: u32 = 1 << 25;
    const SMART: u32 = 1 << 10;
    const FLOAT: u32 = 1 << 12;

    let make = |flags: u32,
                flags2: u32,
                requested: u32,
                planned: u32,
                advertised_supported: bool|
     -> FrameDoneOutput {
        let format = match requested {
            4 => "argb8",
            8 => "argb16",
            _ => "argb32f",
        };
        serde_json::from_value(serde_json::json!({
            "width": 1, "height": 1, "rowbytes": requested, "pixel_format": format,
            "packed_bytes": requested, "guards_intact": true,
            "advertised_out_flags": flags, "advertised_out_flags2": flags2,
            "advertised_depth_supported": advertised_supported,
            "planned_dispatch_pixel_bytes": planned, "dispatch_pixel_bytes": planned
        }))
        .unwrap()
    };

    // SmartFX plug-in (DEEP + SMART + FLOAT) on classic argb32f narrows to 16-bit (#1840),
    // while smart argb32f dispatches at native float32.
    let classic32_deep = make(DEEP, SMART | FLOAT, 16, 8, false);
    assert_eq!(
        classic32_deep
            .depth_provenance(16, false)
            .unwrap()
            .unwrap()
            .planned_dispatch_pixel_bytes,
        Some(8)
    );
    assert!(classic32_deep.depth_provenance(16, true).is_err());

    let smart32_deep = make(DEEP, SMART | FLOAT, 16, 16, true);
    assert_eq!(
        smart32_deep
            .depth_provenance(16, true)
            .unwrap()
            .unwrap()
            .planned_dispatch_pixel_bytes,
        Some(16)
    );
    assert!(smart32_deep.depth_provenance(16, false).is_err());

    // SmartFX float-only plug-in (SMART + FLOAT, no DEEP) on classic argb32f / argb16
    // narrows to 8-bit, while smart argb16 promotes to float32.
    let classic32_float_only = make(0, SMART | FLOAT, 16, 4, false);
    assert_eq!(
        classic32_float_only
            .depth_provenance(16, false)
            .unwrap()
            .unwrap()
            .planned_dispatch_pixel_bytes,
        Some(4)
    );
    let classic16_float_only = make(0, SMART | FLOAT, 8, 4, false);
    assert_eq!(
        classic16_float_only
            .depth_provenance(8, false)
            .unwrap()
            .unwrap()
            .planned_dispatch_pixel_bytes,
        Some(4)
    );
    assert!(classic16_float_only.depth_provenance(8, true).is_err());

    let smart16_float_only = make(0, SMART | FLOAT, 8, 16, false);
    assert_eq!(
        smart16_float_only
            .depth_provenance(8, true)
            .unwrap()
            .unwrap()
            .planned_dispatch_pixel_bytes,
        Some(16)
    );
    assert!(smart16_float_only.depth_provenance(8, false).is_err());

    // Classic-only probe (FLOAT without SMART) keeps dispatching at float32 on classic.
    let classic_probe_float = make(0, FLOAT, 16, 16, true);
    assert_eq!(
        classic_probe_float
            .depth_provenance(16, false)
            .unwrap()
            .unwrap()
            .planned_dispatch_pixel_bytes,
        Some(16)
    );
}

#[test]
fn frame_done_carries_the_selector_return_message() {
    // The plug-in's own account of the failure travels with the frame error, so
    // "Couldn't load suite." reaches the caller instead of only the number
    // (issue #707).
    let reported: FrameDone = serde_json::from_str(
        r#"{"v":1,"type":"frame_done","frame_index":2,"status":"error",
                "render_error":512,
                "return_message":{"selector":"SMART_RENDER","text":"Couldn't load suite.",
                                  "error":512,"display_requested":true}}"#,
    )
    .unwrap();
    let message = reported.return_message.expect("the message is parsed");
    assert_eq!(message.selector, "SMART_RENDER");
    assert_eq!(message.text, "Couldn't load suite.");
    assert_eq!(message.error, 512);
    assert!(message.display_requested);

    // Absent is the ordinary case and must stay absent rather than become empty.
    let silent: FrameDone = serde_json::from_str(
        r#"{"v":1,"type":"frame_done","frame_index":3,"status":"error","render_error":4}"#,
    )
    .unwrap();
    assert!(silent.return_message.is_none());

    // The message object is as strict as the frame response around it.
    let unknown_field: Result<FrameDone, _> = serde_json::from_str(
        r#"{"v":1,"type":"frame_done","frame_index":4,"status":"error","render_error":512,
                "return_message":{"selector":"RENDER","text":"x","error":512,
                                  "display_requested":false,"surprise":true}}"#,
    );
    assert!(unknown_field.is_err());
}

#[test]
fn a_return_message_is_re_validated_where_it_crosses_into_the_broker() {
    let message = |selector: &str, text: &str| FrameReturnMessage {
        selector: selector.to_string(),
        text: text.to_string(),
        error: 512,
        display_requested: true,
    };
    // What the SDK's own suite helper writes.
    assert!(admissible_return_message(&message(
        "SMART_RENDER",
        "Couldn't load suite."
    )));
    // A path is what this rule exists to keep out of a report, in either slash.
    assert!(!admissible_return_message(&message(
        "RENDER",
        r"could not read C:\Users\someone\secret.aep"
    )));
    assert!(!admissible_return_message(&message(
        "RENDER",
        "could not read /home/someone/secret.aep"
    )));
    // Control bytes and newlines would break the line the log prints.
    assert!(!admissible_return_message(&message("RENDER", "one\ntwo")));
    assert!(!admissible_return_message(&message("RENDER", "bell\u{7}")));
    // Bounded by the SDK buffer, and never empty.
    assert!(admissible_return_message(&message(
        "RENDER",
        &"x".repeat(255)
    )));
    assert!(!admissible_return_message(&message(
        "RENDER",
        &"x".repeat(256)
    )));
    assert!(!admissible_return_message(&message("RENDER", "")));
    // The selector is a host literal, so anything that does not look like one
    // came from somewhere else.
    assert!(!admissible_return_message(&message("render", "fine")));
    assert!(!admissible_return_message(&message("", "fine")));
    assert!(admissible_return_message(&message(
        "GPU_DEVICE_SETUP",
        "fine"
    )));
}

#[test]
fn final_report_clean_fails_closed_on_missing_or_dirty_fields() {
    let clean = serde_json::json!({
        "status": "render_completed",
        "render_error": 0,
        "global_setdown_error": 0,
        "persistent_sequence_setup_error": 0,
        "persistent_sequence_setdown_error": 0,
        "guard_bytes_intact": true,
        "suite_leases_balanced": true,
        "suite_lease_warning": false,
        "suite_fault_observed": false,
        "suite_acquires": 2,
        "suite_releases": 2,
        "live_suite_lease_count": 0,
        "live_suite_leases": "",
        "handle_lifetimes_balanced": true,
        "world_lifetimes_balanced": true,
        "param_checkouts_balanced": true,
    });
    assert!(final_report_clean(&clean, false));
    let mut redundant = clean.clone();
    redundant["redundant_param_checkins"] = serde_json::json!(7);
    assert!(final_report_clean(&redundant, false));
    redundant["param_checkouts_balanced"] = serde_json::json!(false);
    assert!(!final_report_clean(&redundant, false));

    for (key, dirty) in [
        // A protocol-violation or invariant-failure session loop ends
        // render_failed with render_error -1 even when the ledgers
        // balance; both fields must gate the clean verdict.
        ("status", serde_json::json!("render_failed")),
        ("render_error", serde_json::json!(-1)),
        // The worker's own exit gate does not include GLOBAL_SETDOWN, so
        // a teardown failure can hide behind exit 0; the broker gate must
        // catch it.
        ("global_setdown_error", serde_json::json!(25)),
        ("persistent_sequence_setup_error", serde_json::json!(25)),
        ("persistent_sequence_setdown_error", serde_json::json!(-1)),
        ("guard_bytes_intact", serde_json::json!(false)),
        ("suite_leases_balanced", serde_json::json!(false)),
        ("handle_lifetimes_balanced", serde_json::json!(false)),
        ("world_lifetimes_balanced", serde_json::json!(false)),
        ("param_checkouts_balanced", serde_json::json!(false)),
    ] {
        let mut report = clean.clone();
        report[key] = dirty;
        assert!(
            !final_report_clean(&report, false),
            "{key} must fail closed"
        );
        let mut missing = clean.clone();
        missing.as_object_mut().unwrap().remove(key);
        assert!(
            !final_report_clean(&missing, false),
            "missing {key} must fail closed"
        );
    }
    // A parseable but unrelated report (an older worker) is not clean.
    assert!(!final_report_clean(
        &serde_json::json!({"status": "ok"}),
        false
    ));
}

#[test]
fn smart_final_report_clean_requires_the_session_fields() {
    let clean = serde_json::json!({
        "status": "render_completed",
        "global_setdown_error": 0,
        "guard_bytes_intact": true,
        "suite_leases_balanced": true,
        "suite_lease_warning": false,
        "suite_fault_observed": false,
        "suite_acquires": 2,
        "suite_releases": 2,
        "live_suite_lease_count": 0,
        "live_suite_leases": "",
        "handle_lifetimes_balanced": true,
        "world_lifetimes_balanced": true,
        "param_checkouts_balanced": true,
        "session_mode": true,
        "session_render_error": 0,
        "session_sequence_setup_error": 0,
        "session_sequence_setdown_error": 0,
    });
    assert!(final_report_clean(&clean, true));
    // The classic gate must not accept a smart report and vice versa:
    // each worker's session mechanics live under different keys, and a
    // missing key fails closed.
    assert!(!final_report_clean(&clean, false));
    for (key, dirty) in [
        ("session_mode", serde_json::json!(false)),
        // A clean close after frame-local errors keeps
        // session_render_error 0; -1 means the session mechanics broke.
        ("session_render_error", serde_json::json!(-1)),
        ("session_sequence_setup_error", serde_json::json!(25)),
        ("session_sequence_setdown_error", serde_json::json!(-1)),
        // The last rendered frame's selector errors do not gate a clean
        // close, but the shared host-state keys still do.
        ("guard_bytes_intact", serde_json::json!(false)),
    ] {
        let mut report = clean.clone();
        report[key] = dirty;
        assert!(!final_report_clean(&report, true), "{key} must fail closed");
        let mut missing = clean.clone();
        missing.as_object_mut().unwrap().remove(key);
        assert!(
            !final_report_clean(&missing, true),
            "missing {key} must fail closed"
        );
    }
}

#[test]
fn final_report_accepts_only_explicit_nonfaulting_suite_lease_warning() {
    let mut warned = serde_json::json!({
        "status": "render_completed",
        "global_setdown_error": 0,
        "guard_bytes_intact": true,
        "suite_leases_balanced": false,
        "suite_lease_warning": true,
        "suite_fault_observed": false,
        "suite_acquires": 33,
        "suite_releases": 24,
        "live_suite_lease_count": 1,
        "live_suite_reference_count": 9,
        "live_suite_leases": "PF World Suite@2=9",
        "handle_lifetimes_balanced": true,
        "world_lifetimes_balanced": true,
        "param_checkouts_balanced": true,
        "render_error": 0,
        "persistent_sequence_setup_error": 0,
        "persistent_sequence_setdown_error": 0,
    });
    assert_eq!(
        validate_final_report(&warned, false),
        Ok(FinalReportValidation::CleanWithSuiteLeaseWarning {
            suite_acquires: 33,
            suite_releases: 24,
            live_suite_lease_count: 1,
        })
    );

    let mut smart_warned = warned.clone();
    smart_warned.as_object_mut().unwrap().remove("render_error");
    smart_warned
        .as_object_mut()
        .unwrap()
        .remove("persistent_sequence_setup_error");
    smart_warned
        .as_object_mut()
        .unwrap()
        .remove("persistent_sequence_setdown_error");
    smart_warned["session_mode"] = serde_json::json!(true);
    smart_warned["session_render_error"] = serde_json::json!(0);
    smart_warned["session_sequence_setup_error"] = serde_json::json!(0);
    smart_warned["session_sequence_setdown_error"] = serde_json::json!(0);
    assert_eq!(
        validate_final_report(&smart_warned, true),
        Ok(FinalReportValidation::CleanWithSuiteLeaseWarning {
            suite_acquires: 33,
            suite_releases: 24,
            live_suite_lease_count: 1,
        })
    );

    for (key, value) in [
        ("suite_lease_warning", serde_json::json!(false)),
        ("suite_fault_observed", serde_json::json!(true)),
        ("suite_acquires", serde_json::json!(24)),
        ("live_suite_reference_count", serde_json::json!(0)),
        ("live_suite_lease_count", serde_json::json!(0)),
        ("live_suite_leases", serde_json::json!("")),
    ] {
        warned[key] = value;
        assert!(
            !final_report_clean(&warned, false),
            "{key} must fail closed"
        );
        warned[key] = match key {
            "suite_lease_warning" => serde_json::json!(true),
            "suite_fault_observed" => serde_json::json!(false),
            "suite_acquires" => serde_json::json!(33),
            "live_suite_reference_count" => serde_json::json!(9),
            "live_suite_lease_count" => serde_json::json!(1),
            "live_suite_leases" => serde_json::json!("PF World Suite@2=9"),
            _ => unreachable!(),
        };
    }
}

#[test]
fn classic_suite_warning_requires_canonical_lease_summary_and_exact_counters() {
    let valid = serde_json::json!({
        "status": "render_completed",
        "render_error": 0,
        "global_setdown_error": 0,
        "persistent_sequence_setup_error": 0,
        "persistent_sequence_setdown_error": 0,
        "guard_bytes_intact": true,
        "suite_leases_balanced": false,
        "suite_lease_warning": true,
        "suite_fault_observed": false,
        "suite_acquires": 10,
        "suite_releases": 7,
        "live_suite_lease_count": 2,
        "live_suite_reference_count": 3,
        "live_suite_leases": "PF Handle Suite@2=1;PF World Suite@2=2",
        "handle_lifetimes_balanced": true,
        "world_lifetimes_balanced": true,
        "param_checkouts_balanced": true,
    });
    assert!(matches!(
        validate_final_report(&valid, false),
        Ok(FinalReportValidation::CleanWithSuiteLeaseWarning {
            suite_acquires: 10,
            suite_releases: 7,
            live_suite_lease_count: 2,
        })
    ));

    let mut missing_fault = valid.clone();
    missing_fault
        .as_object_mut()
        .unwrap()
        .remove("suite_fault_observed");
    assert_eq!(
        validate_final_report(&missing_fault, false),
        Err(CloseReportInvariant::MissingSuiteFaultEvidence)
    );
    let mut null_fault = valid.clone();
    null_fault["suite_fault_observed"] = serde_json::json!(null);
    assert_eq!(
        validate_final_report(&null_fault, false),
        Err(CloseReportInvariant::MissingSuiteFaultEvidence)
    );
    let mut observed_fault = valid.clone();
    observed_fault["suite_fault_observed"] = serde_json::json!(true);
    assert_eq!(
        validate_final_report(&observed_fault, false),
        Err(CloseReportInvariant::SuiteFaultObserved)
    );

    for malformed in [
        "PF Handle Suite@2=1;",
        "PF Handle Suite@2=0",
        "PF Handle Suite@02=1",
        "PF Handle Suite@2=01",
        "PF Handle Suite@2=-1",
        " PF Handle Suite@2=1",
        "PF  Handle Suite@2=1",
        "PF Handle Suite@2=1;pf handle suite@2=2",
        "PF H\u{00e4}ndle Suite@2=1",
        "PF Handle Suite@2=18446744073709551616",
    ] {
        let mut rejected = valid.clone();
        rejected["live_suite_leases"] = serde_json::json!(malformed);
        assert_eq!(
            validate_final_report(&rejected, false),
            Err(CloseReportInvariant::SuiteLeaseList),
            "{malformed:?} must not be accepted"
        );
    }
    let mut entry_count_mismatch = valid.clone();
    entry_count_mismatch["live_suite_lease_count"] = serde_json::json!(1);
    assert_eq!(
        validate_final_report(&entry_count_mismatch, false),
        Err(CloseReportInvariant::SuiteLeaseCounts)
    );
    let mut reference_sum_mismatch = valid.clone();
    reference_sum_mismatch["live_suite_reference_count"] = serde_json::json!(4);
    assert_eq!(
        validate_final_report(&reference_sum_mismatch, false),
        Err(CloseReportInvariant::SuiteLeaseCounts)
    );
    let mut residual_mismatch = valid.clone();
    residual_mismatch["suite_acquires"] = serde_json::json!(11);
    assert_eq!(
        validate_final_report(&residual_mismatch, false),
        Err(CloseReportInvariant::SuiteLeaseCounts)
    );
    let mut reference_overflow = valid;
    reference_overflow["live_suite_lease_count"] = serde_json::json!(2);
    reference_overflow["live_suite_reference_count"] = serde_json::json!(0);
    reference_overflow["suite_acquires"] = serde_json::json!(1);
    reference_overflow["suite_releases"] = serde_json::json!(0);
    reference_overflow["live_suite_leases"] =
        serde_json::json!("PF Handle Suite@2=18446744073709551615;PF World Suite@2=1");
    assert_eq!(
        validate_final_report(&reference_overflow, false),
        Err(CloseReportInvariant::SuiteLeaseCounts)
    );
}

#[test]
fn close_report_validation_is_typed_and_rejects_unexpected_or_incomplete_leases() {
    let clean = serde_json::json!({
        "status": "render_completed",
        "render_error": 0,
        "global_setdown_error": 0,
        "persistent_sequence_setup_error": 0,
        "persistent_sequence_setdown_error": 0,
        "guard_bytes_intact": true,
        "suite_leases_balanced": false,
        "suite_lease_warning": true,
        "suite_fault_observed": false,
        "suite_acquires": 8,
        "suite_releases": 7,
        "live_suite_lease_count": 1,
        "live_suite_reference_count": 1,
        "live_suite_leases": "PF Handle Suite@2=1",
        "handle_lifetimes_balanced": true,
        "world_lifetimes_balanced": true,
        "param_checkouts_balanced": true,
    });
    let close = serde_json::json!({
        "invalidated": false,
        "worker": {"classification": "ok"},
        "final_report": clean,
        // Deliberately stale: consumers must use the shared final-report
        // verdict rather than this convenience field.
        "session_clean": false,
    });
    assert!(matches!(
        validate_close_report(&close, false),
        Ok(FinalReportValidation::CleanWithSuiteLeaseWarning { .. })
    ));
    let cases = [
        (
            "suite_fault_observed",
            serde_json::json!(true),
            CloseReportInvariant::SuiteFaultObserved,
        ),
        (
            "live_suite_lease_count",
            serde_json::json!(0),
            CloseReportInvariant::SuiteLeaseCounts,
        ),
        (
            "live_suite_leases",
            serde_json::json!(""),
            CloseReportInvariant::SuiteLeaseList,
        ),
        (
            "handle_lifetimes_balanced",
            serde_json::json!(false),
            CloseReportInvariant::HandleLifetimes,
        ),
        (
            "world_lifetimes_balanced",
            serde_json::json!(false),
            CloseReportInvariant::WorldLifetimes,
        ),
        (
            "param_checkouts_balanced",
            serde_json::json!(false),
            CloseReportInvariant::ParameterCheckouts,
        ),
    ];
    for (key, value, expected) in cases {
        let mut rejected = close.clone();
        rejected["final_report"][key] = value;
        assert_eq!(validate_close_report(&rejected, false), Err(expected));
    }

    let mut missing_warning_metadata = close.clone();
    missing_warning_metadata["final_report"]
        .as_object_mut()
        .unwrap()
        .remove("suite_lease_warning");
    assert_eq!(
        validate_close_report(&missing_warning_metadata, false),
        Err(CloseReportInvariant::SuiteLeaseWarningMetadata)
    );
    let mut missing_fault_evidence = close.clone();
    missing_fault_evidence["final_report"]
        .as_object_mut()
        .unwrap()
        .remove("suite_fault_observed");
    assert_eq!(
        validate_close_report(&missing_fault_evidence, false),
        Err(CloseReportInvariant::MissingSuiteFaultEvidence)
    );
    let mut missing_count_metadata = close.clone();
    missing_count_metadata["final_report"]
        .as_object_mut()
        .unwrap()
        .remove("suite_acquires");
    assert_eq!(
        validate_close_report(&missing_count_metadata, false),
        Err(CloseReportInvariant::SuiteLeaseWarningMetadata)
    );

    let mut unexpected_live_lease = close.clone();
    unexpected_live_lease["final_report"]["suite_leases_balanced"] = serde_json::json!(true);
    unexpected_live_lease["final_report"]["suite_lease_warning"] = serde_json::json!(false);
    unexpected_live_lease["final_report"]["suite_acquires"] = serde_json::json!(8);
    unexpected_live_lease["final_report"]["suite_releases"] = serde_json::json!(8);
    assert_eq!(
        validate_close_report(&unexpected_live_lease, false),
        Err(CloseReportInvariant::UnexpectedLiveSuiteLease)
    );
}

#[test]
fn close_report_validation_rejects_crash_and_missing_report() {
    let crashed = serde_json::json!({
        "invalidated": true,
        "worker": {"classification": "crashed"},
        "final_report": null,
    });
    assert_eq!(
        validate_close_report(&crashed, false),
        Err(CloseReportInvariant::CloseInvalidated)
    );
    let no_report = serde_json::json!({
        "invalidated": false,
        "worker": {"classification": "ok"},
        "final_report": null,
    });
    assert_eq!(
        validate_close_report(&no_report, false),
        Err(CloseReportInvariant::FinalReportMissing)
    );
}

#[test]
fn open_rejects_timing_the_worker_could_never_render() {
    // Timing is validated before any file or transport work, so fake
    // paths never get touched when the timing is invalid.
    for (time_step, total_time, time_scale) in [
        (0, 300, 30),
        // total_time == 0 is now valid (the zero-duration t=0 render, #272);
        // only a negative total_time is rejected.
        (1, -1, 30),
        (1, 300, 0),
        // The worker parses per-frame scales as signed 32-bit.
        (1, 300, i32::MAX as u32 + 1),
    ] {
        let result = RenderSession::open(SessionOpenRequest {
            repository: Path::new("missing-repository"),
            plugin_path: Path::new("missing-plugin.aex"),
            plugin_sha256: &"0".repeat(64),
            parameters: None,
            payload_override: None,
            parameter_animation: None,
            aux_manifest: None,
            world_dump_dir: None,
            output_checksum_detail: false,
            mask_trailer: None,
            spatial_trailer: None,
            camera_trailer: None,
            render_environment_trailer: None,
            audio_trailer: None,
            alpha_as_coverage_params: &[],
            conformance_render_settings: None,
            layers: &[],
            dependencies: Vec::new(),
            companions: Vec::new(),
            dependency_search_dirs: Vec::new(),
            width: 8,
            height: 4,
            pixel_format: RenderPixelFormat::Argb8,
            time_step,
            total_time,
            time_scale,
            frame_deadline: Duration::from_secs(1),
            smart: false,
            gpu_backend: RenderGpuBackend::Cpu,
            gpu_runtime_policy: None,
            launch_environment: Default::default(),
        });
        let Err(error) = result else {
            panic!("invalid timing must be rejected before launch");
        };
        assert_eq!(error.to_string(), "render session timing is invalid");
    }
}

#[test]
fn open_rejects_in_place_search_dirs_combined_with_staged_dependencies() {
    // Both closure owners on one open is a caller bug; rejected before any
    // file or transport work, so the fake paths are never touched.
    let result = RenderSession::open(SessionOpenRequest {
        repository: Path::new("missing-repository"),
        plugin_path: Path::new("missing-plugin.aex"),
        plugin_sha256: &"0".repeat(64),
        parameters: None,
        payload_override: None,
        parameter_animation: None,
        aux_manifest: None,
        world_dump_dir: None,
        output_checksum_detail: false,
        mask_trailer: None,
        spatial_trailer: None,
        camera_trailer: None,
        render_environment_trailer: None,
        audio_trailer: None,
        alpha_as_coverage_params: &[],
        conformance_render_settings: None,
        layers: &[],
        dependencies: vec![crate::secure_image_dispatch::ApprovedImageArtifact {
            path: std::path::PathBuf::from("missing-dependency.dll"),
            expected_sha256: [0; 32],
            expected_size: 1,
        }],
        companions: Vec::new(),
        dependency_search_dirs: vec![std::path::PathBuf::from(r"C:\missing-search-dir")],
        width: 8,
        height: 4,
        pixel_format: RenderPixelFormat::Argb8,
        time_step: 1,
        total_time: 300,
        time_scale: 30,
        frame_deadline: Duration::from_secs(1),
        smart: false,
        gpu_backend: RenderGpuBackend::Cpu,
        gpu_runtime_policy: None,
        launch_environment: Default::default(),
    });
    let Err(error) = result else {
        panic!("in-place search dirs combined with staged dependencies must be rejected");
    };
    assert_eq!(
        error.to_string(),
        "an in-place session resolves dependencies by search directory, not by staged artifact"
    );
}

#[test]
fn fatal_session_error_codes_match_the_worker_contract() {
    // kSessionGenerationMismatch .. kSessionOutputValidationError, plus
    // the deferred-setup failure (-47).
    for code in [-41, -42, -43, -44, -45, -47] {
        assert!(is_fatal_session_error(code), "{code} is session-fatal");
    }
    // Time-scale (-40), time-range (-46) and the audio-passthrough ui_action
    // refusal (-48, issue #1048) are frame-local, as are ordinary positive
    // selector errors. -48 is listed so a later widening of the fatal range
    // cannot silently convert the deliberate frame-local refusal into a
    // session invalidation.
    for code in [-40, -46, -48, 516, 25, -1] {
        assert!(!is_fatal_session_error(code), "{code} stays frame-local");
    }
}

#[test]
fn depth_codes_and_commands_are_depth_explicit() {
    assert_eq!(depth_code(RenderPixelFormat::Argb8), 8);
    assert_eq!(depth_code(RenderPixelFormat::Argb16), 16);
    assert_eq!(depth_code(RenderPixelFormat::Argb32f), 32);
    for (pixel_format, expected) in [
        (RenderPixelFormat::Argb8, "--render-session-v1"),
        (RenderPixelFormat::Argb16, "--render-session16-v1"),
        (RenderPixelFormat::Argb32f, "--render-session32-v1"),
    ] {
        assert_eq!(
            session_command(pixel_format, false, RenderGpuBackend::Cpu).unwrap(),
            expected
        );
        assert_eq!(
            session_command(pixel_format, false, RenderGpuBackend::Auto).unwrap(),
            expected
        );
    }
}

#[test]
fn smart_session_commands_carry_the_gpu_backend() {
    for (backend, expected) in [
        (RenderGpuBackend::Auto, "--smart-session32-v1"),
        (RenderGpuBackend::Cuda, "--smart-session32-v1"),
        (RenderGpuBackend::OpenCl, "--smart-session32-opencl-v1"),
        (RenderGpuBackend::DirectX, "--smart-session32-directx-v1"),
        (RenderGpuBackend::Cpu, "--smart-session32-cpu-v1"),
    ] {
        assert_eq!(
            session_command(RenderPixelFormat::Argb32f, true, backend).unwrap(),
            expected
        );
    }
    assert_eq!(
        session_command(RenderPixelFormat::Argb8, true, RenderGpuBackend::Auto).unwrap(),
        "--smart-session-v1"
    );
    assert_eq!(
        session_command(RenderPixelFormat::Argb16, true, RenderGpuBackend::Cpu).unwrap(),
        "--smart-session16-v1"
    );
    // Explicit GPU backends exist only for SmartFX ARGB32f; every other
    // combination fails closed instead of silently degrading.
    for (pixel_format, smart) in [
        (RenderPixelFormat::Argb8, true),
        (RenderPixelFormat::Argb16, true),
        (RenderPixelFormat::Argb32f, false),
    ] {
        for backend in [
            RenderGpuBackend::Cuda,
            RenderGpuBackend::OpenCl,
            RenderGpuBackend::DirectX,
        ] {
            assert!(session_command(pixel_format, smart, backend).is_err());
        }
    }
}

#[test]
fn reclaimed_worlds_are_warnings_on_classic_smart_and_close_routes() {
    let base = serde_json::json!({
        "status":"render_completed", "render_error":0, "global_setdown_error":0,
        "persistent_sequence_setup_error":0, "persistent_sequence_setdown_error":0,
        "session_mode":true, "session_render_error":0,
        "session_sequence_setup_error":0,"session_sequence_setdown_error":0,
        "guard_bytes_intact":true,"suite_leases_balanced":true,
        "suite_fault_observed":false,"suite_acquires":2,"suite_releases":2,
        "handle_lifetimes_balanced":true,"param_checkouts_balanced":true,
        "world_lifetimes_balanced":true,"worlds_created":6,"worlds_disposed":2,
        "live_world_count":0,"live_world_bytes":0,"invalid_world_operations":0,
        "plugin_leaked_worlds_reclaimed":4,"plugin_leaked_world_bytes_reclaimed":8192,
        "plugin_world_leak_warning":true
    });
    for smart in [false, true] {
        assert!(validate_final_report(&base, smart).is_ok());
        let close = serde_json::json!({"invalidated":false,"worker":{"classification":"ok"},"final_report":base});
        assert!(validate_close_report(&close, smart).is_ok());
        for (field, value) in [
            ("plugin_world_leak_warning", serde_json::json!(false)),
            ("plugin_leaked_worlds_reclaimed", serde_json::json!(3)),
            ("plugin_leaked_world_bytes_reclaimed", serde_json::json!(0)),
            ("worlds_disposed", serde_json::json!(u64::MAX)),
            ("live_world_count", serde_json::json!(1)),
            ("live_world_bytes", serde_json::json!(1)),
            ("invalid_world_operations", serde_json::json!(1)),
            ("guard_bytes_intact", serde_json::json!(false)),
            ("global_setdown_error", serde_json::json!(4)),
        ] {
            let mut bad = base.clone();
            bad[field] = value;
            assert!(validate_final_report(&bad, smart).is_err(), "{field}");
        }
        for field in [
            "plugin_leaked_worlds_reclaimed",
            "plugin_leaked_world_bytes_reclaimed",
            "plugin_world_leak_warning",
        ] {
            let mut bad = base.clone();
            bad.as_object_mut().unwrap().remove(field);
            assert!(
                validate_final_report(&bad, smart).is_err(),
                "missing {field}"
            );
        }
    }
    let mut summary = serde_json::json!({});
    propagate_world_reclamation(&base, &mut summary);
    assert_eq!(
        summary,
        serde_json::json!({"plugin_world_leak_warning":true,
        "plugin_leaked_worlds_reclaimed":4,"plugin_leaked_world_bytes_reclaimed":8192})
    );
}

#[test]
fn bridge_fallback_close_accepts_reclaimed_worlds_but_rejects_world_faults() {
    let mut close = serde_json::json!({
        "invalidated":false,"worker":{"classification":"ok"},
        "frames_errored":1,"smart_output_untouched_frames":1,
        "final_report":{
            "status":"render_completed","global_setdown_error":0,
            "guard_bytes_intact":true,"suite_leases_balanced":true,
            "handle_lifetimes_balanced":true,"param_checkouts_balanced":true,
            "session_mode":true,"session_render_error":0,
            "session_sequence_setup_error":0,"session_sequence_setdown_error":0,
            "pre_render_error":0,"smart_render_selector_error":0,"smart_render_error":-6,
            "output_pixels_valid":false,"empty_result_rect":false,"result_rects_valid":true,
            "world_lifetimes_balanced":true,"worlds_created":6,"worlds_disposed":2,
            "live_world_count":0,"live_world_bytes":0,"invalid_world_operations":0,
            "plugin_leaked_worlds_reclaimed":4,"plugin_leaked_world_bytes_reclaimed":8192,
            "plugin_world_leak_warning":true
        }
    });
    assert!(validate_abandoned_smart_untouched_close(&close).is_ok());
    close["final_report"]["invalid_world_operations"] = serde_json::json!(1);
    assert_eq!(
        validate_abandoned_smart_untouched_close(&close),
        Err("world_lifetimes_balanced")
    );
}
