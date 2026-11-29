use aex_abi::x86_64_windows as abi;

use crate::backend::GuestError;
use crate::gpu_lifecycle::{GpuRuntimeBackendKind, LifecycleFailure};
use crate::pe::PeImage;
use crate::pixel::FramePixelFormat;

use super::abi_constants::*;
use super::diagnostics::*;
use super::params::*;
use super::session::*;
use super::*;
#[test]
fn resident_world_layout_expands_actual_stride_and_rejects_bad_geometry() {
    let requested = ResidentWorldLayout {
        rowbytes: 24,
        padding_byte: 0x5a,
        origin_x: -2,
        origin_y: 3,
        extent: [0, 0, 4, 3],
    };
    let (layout, bytes) =
        resident_world_shape(FramePixelFormat::Argb8, 4, 3, Some(requested)).unwrap();
    assert_eq!(bytes, 72);
    let packed = (0..48u8).collect::<Vec<_>>();
    let expanded = resident_world_pixels(&packed, FramePixelFormat::Argb8, 4, 3, layout).unwrap();
    for (index, row) in expanded.chunks_exact(24).enumerate() {
        assert_eq!(&row[..16], &packed[index * 16..(index + 1) * 16]);
        assert_eq!(&row[16..], &[0x5a; 8]);
    }
    let bad = ResidentWorldLayout {
        extent: [0, 0, 5, 3],
        ..requested
    };
    assert!(resident_world_shape(FramePixelFormat::Argb8, 4, 3, Some(bad)).is_err());
}

#[test]
fn resident_layout_reaches_public_layer_probe_and_preserves_raw_stride() {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let aex = repository.join("target/pf-layer-param-probe-build/Release/pf_layer_param_probe.aex");
    if !aex.is_file() {
        eprintln!("skipping guest layout AEX smoke: build public layer probe");
        return;
    }
    let image = PeImage::parse_and_map(&std::fs::read(aex).unwrap()).unwrap();
    let mut host = ClassicHost::new_with_effect(&image, None).unwrap();
    host.begin_resident_session(4, 3, 1).unwrap();
    let primary = [255u8, 40, 60, 80].repeat(12);
    let secondary = [255u8, 20, 100, 140].repeat(12);
    let layer = ResidentLayer {
        slot: 1,
        width: 4,
        height: 3,
        pixels: &secondary,
        format: FramePixelFormat::Argb8,
        layout: Some(ResidentWorldLayout {
            rowbytes: 24,
            padding_byte: 0x5a,
            origin_x: -2,
            origin_y: 3,
            extent: [0, 0, 4, 3],
        }),
    };
    let scalar = ParameterValue {
        slot: Some(2),
        name: "Amount".into(),
        value: Some(255.0),
        color: None,
        point: None,
        angle: None,
        point3d: None,
    };
    let report = host
        .render_resident_fixture_pixels(
            4,
            3,
            0,
            1,
            1,
            1,
            FramePixelFormat::Argb8,
            FramePixelFormat::Argb8,
            &primary,
            &[scalar],
            &[layer],
            false,
            Some(ResidentWorldLayout {
                rowbytes: 20,
                padding_byte: 0x5a,
                origin_x: 2,
                origin_y: -1,
                extent: [1, 0, 4, 3],
            }),
        )
        .unwrap();
    assert_eq!(report.raw_input_pixels.len(), 60);
    assert!(
        report
            .raw_input_pixels
            .chunks_exact(20)
            .all(|row| row[16..] == [0x5a; 4])
    );
    assert_eq!(report.raw_secondary_layers[0].raw_pixels.len(), 72);
    assert!(
        report.raw_secondary_layers[0]
            .raw_pixels
            .chunks_exact(24)
            .all(|row| row[16..] == [0x5a; 8])
    );
    assert_eq!(report.raw_secondary_layers[0].layout.origin_x, -2);
    assert_eq!(&report.raw_pixels[8..12], &[255, 3, 8, 126]);
    let _ = host.close_resident_session();
}

#[test]
fn resident_mixed_depth_layer_reaches_public_probe_with_raw_stride() {
    let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let aex = repository.join("target/pf-layer-param-probe-build/Release/pf_layer_param_probe.aex");
    if !aex.is_file() {
        eprintln!("skipping guest mixed-depth AEX smoke: build public layer probe");
        return;
    }
    let image = PeImage::parse_and_map(&std::fs::read(aex).unwrap()).unwrap();
    let mut host = ClassicHost::new_with_effect(&image, None).unwrap();
    host.begin_resident_session(4, 3, 1).unwrap();
    let primary = [255u8, 40, 60, 80].repeat(12);
    let secondary = FramePixelFormat::Argb16
        .promote_rgba8(&[20u8, 100, 140, 255].repeat(12))
        .unwrap();
    let layer = ResidentLayer {
        slot: 1,
        width: 4,
        height: 3,
        pixels: &secondary,
        format: FramePixelFormat::Argb16,
        layout: Some(ResidentWorldLayout {
            rowbytes: 40,
            padding_byte: 0x5a,
            origin_x: -2,
            origin_y: 3,
            extent: [0, 0, 4, 3],
        }),
    };
    let scalar = ParameterValue {
        slot: Some(2),
        name: "Amount".into(),
        value: Some(255.0),
        color: None,
        point: None,
        angle: None,
        point3d: None,
    };
    let report = host
        .render_resident_fixture_pixels(
            4,
            3,
            0,
            1,
            1,
            1,
            FramePixelFormat::Argb8,
            FramePixelFormat::Argb8,
            &primary,
            &[scalar],
            &[layer],
            false,
            None,
        )
        .unwrap();
    assert_eq!(
        report.raw_secondary_layers[0].format,
        FramePixelFormat::Argb16
    );
    assert_eq!(report.raw_secondary_layers[0].raw_pixels.len(), 120);
    assert!(
        report.raw_secondary_layers[0]
            .raw_pixels
            .chunks_exact(40)
            .all(|row| row[32..] == [0x5a; 8])
    );
    assert_eq!(&report.raw_pixels[8..12], &[255, 3, 24, 126]);
    let _ = host.close_resident_session();
}

#[test]
fn failure_text_is_utf8_safe_and_bounded() {
    let text = "界".repeat(MAX_FAILURE_TEXT_BYTES);
    let bounded = bounded_failure_text(&text);
    assert!(bounded.len() <= MAX_FAILURE_TEXT_BYTES);
    assert!(bounded.is_char_boundary(bounded.len()));
    assert_eq!(bounded, "界".repeat(MAX_FAILURE_TEXT_BYTES / 3));
}

#[test]
fn resident_crash_snapshot_drops_unbounded_history_but_keeps_crash_location() {
    let snapshot = serde_json::json!({
        "reason": "unmapped write",
        "registers": {"rip": 0x18000539bu64, "rcx": 0x100001000u64},
        "instruction_address": 0x18000539bu64,
        "instruction_rva": 0x539bu64,
        "instruction_bytes": "48".repeat(32),
        "runtime_target": null,
        "handle_allocations": vec![4096u64; 16_384],
        "handle_allocation_failures": vec!["failure"; 1024],
        "live_handle_count": 1,
        "next_pf_handle_data": 0x100002000u64,
        "pf_handle_data_end": 0x110000000u64,
    });

    let bounded = bounded_crash_snapshot(snapshot);
    assert_eq!(bounded["truncated"], true);
    assert_eq!(bounded["instruction_rva"], 0x539bu64);
    assert_eq!(bounded["handle_allocation_count"], 16_384);
    assert!(serde_json::to_vec(&bounded).unwrap().len() <= MAX_FAILURE_CRASH_SNAPSHOT_BYTES);
}

#[test]
fn return_message_is_bounded_nul_terminated_and_utf8_safe() {
    assert_eq!(decode_return_message(&[0; 256]), None);
    assert_eq!(
        decode_return_message(b"could not be initialized\0ignored"),
        Some("could not be initialized".into())
    );
    assert_eq!(
        decode_return_message(&[b'a', 0xff, b'b', 0]),
        Some("a\u{fffd}b".into())
    );
    let full = vec![b'x'; abi::OUT_RETURN_MSG_SIZE];
    assert_eq!(
        decode_return_message(&full).unwrap(),
        "x".repeat(abi::OUT_RETURN_MSG_SIZE)
    );
}

#[test]
fn cleanup_selector_failure_preserves_its_selector() {
    let failure = selector_failure("FRAME_SETDOWN", -40).unwrap();
    assert!(matches!(
        failure,
        ClassicError::Selector {
            selector: "FRAME_SETDOWN",
            error: -40
        }
    ));
    assert!(selector_failure("FRAME_SETDOWN", 0).is_none());
}

#[test]
fn runtime_end_failure_is_promoted_after_a_successful_render_body() {
    let mut result: Result<&str, LifecycleFailure<ClassicError>> = Ok("rendered");
    apply_runtime_end_failure(
        &mut result,
        GpuRuntimeBackendKind::AppleOpenCl,
        GuestError::Callback("unbalanced OpenCL objects".into()),
    );
    assert!(matches!(
        result,
        Err(LifecycleFailure::Dispatch {
            selector: "OPENCL_RUNTIME_END",
            source: ClassicError::Guest(GuestError::Callback(ref message)),
        }) if message == "unbalanced OpenCL objects"
    ));
}

#[test]
fn runtime_end_failure_does_not_replace_the_primary_selector_error() {
    let mut result: Result<(), LifecycleFailure<ClassicError>> = Err(LifecycleFailure::Selector {
        selector: "SMART_RENDER_GPU",
        error: 25,
    });
    apply_runtime_end_failure(
        &mut result,
        GpuRuntimeBackendKind::AppleOpenCl,
        GuestError::Callback("unbalanced OpenCL objects".into()),
    );
    assert!(matches!(
        result,
        Err(LifecycleFailure::Selector {
            selector: "SMART_RENDER_GPU",
            error: 25,
        })
    ));
}

#[test]
fn unsupported_suite_throw_maps_to_the_active_selector_error() {
    let failure = selector_guest_error(
        "SMART_RENDER",
        GuestError::SelectorAbort {
            error: 13,
            suite_name: "FLT Blur Suite".into(),
            suite_version: 1,
            acquire_error: -1,
        },
    );
    assert!(matches!(
        failure,
        ClassicError::Selector {
            selector: "SMART_RENDER",
            error: 13
        }
    ));
}

#[test]
fn materializes_supported_parameter_defaults() {
    let mut slider = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    slider[abi::PARAM_U_OFFSET + abi::SLIDER_DEFAULT_OFFSET
        ..abi::PARAM_U_OFFSET + abi::SLIDER_DEFAULT_OFFSET + abi::SLIDER_DEFAULT_SIZE]
        .copy_from_slice(&123i32.to_le_bytes());
    materialize_default(&mut slider, PARAM_FIXED_SLIDER, 32, 20).unwrap();
    assert_eq!(
        &slider[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + 4],
        &123i32.to_le_bytes()
    );

    let mut float_slider = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    float_slider[abi::PARAM_U_OFFSET + abi::FLOAT_SLIDER_DEFAULT_OFFSET
        ..abi::PARAM_U_OFFSET + abi::FLOAT_SLIDER_DEFAULT_OFFSET + abi::FLOAT_SLIDER_DEFAULT_SIZE]
        .copy_from_slice(&5.0f32.to_le_bytes());
    materialize_default(&mut float_slider, PARAM_FLOAT_SLIDER, 32, 20).unwrap();
    assert_eq!(
        &float_slider[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + 8],
        &5.0f64.to_le_bytes()
    );

    let mut color = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    color[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + 8]
        .copy_from_slice(&[1, 2, 3, 4, 255, 64, 128, 192]);
    materialize_default(&mut color, PARAM_COLOR, 32, 20).unwrap();
    assert_eq!(
        &color[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + 4],
        &[255, 64, 128, 192]
    );

    let mut point = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    point[abi::PARAM_U_OFFSET + POINT_DEFAULT_X_OFFSET
        ..abi::PARAM_U_OFFSET + POINT_DEFAULT_X_OFFSET + 4]
        .copy_from_slice(&(50 * 65536i32).to_le_bytes());
    point[abi::PARAM_U_OFFSET + POINT_DEFAULT_Y_OFFSET
        ..abi::PARAM_U_OFFSET + POINT_DEFAULT_Y_OFFSET + 4]
        .copy_from_slice(&(25 * 65536i32).to_le_bytes());
    materialize_default(&mut point, PARAM_POINT, 32, 20).unwrap();
    assert_eq!(
        read_i32(&point, abi::PARAM_U_OFFSET),
        16 * 65536,
        "point x percentage default must become a source coordinate"
    );
    assert_eq!(
        read_i32(&point, abi::PARAM_U_OFFSET + 4),
        5 * 65536,
        "point y percentage default must become a source coordinate"
    );

    let mut point3d = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    for (index, value) in [50.0f64, 25.0, 75.0].into_iter().enumerate() {
        point3d[abi::PARAM_U_OFFSET + 24 + index * 8..abi::PARAM_U_OFFSET + 32 + index * 8]
            .copy_from_slice(&value.to_le_bytes());
    }
    materialize_default(&mut point3d, PARAM_POINT3D, 32, 20).unwrap();
    for (index, expected) in [16.0f64, 5.0, 15.0].into_iter().enumerate() {
        assert_eq!(
            f64::from_le_bytes(
                point3d[abi::PARAM_U_OFFSET + index * 8..abi::PARAM_U_OFFSET + index * 8 + 8]
                    .try_into()
                    .unwrap()
            ),
            expected
        );
    }
}

#[test]
fn setup_component_descriptors_preserve_angle_point_and_point3d_defaults() {
    let mut angle = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    angle[abi::PARAM_U_OFFSET + ANGLE_DEFAULT_OFFSET
        ..abi::PARAM_U_OFFSET + ANGLE_DEFAULT_OFFSET + 4]
        .copy_from_slice(&(45i32 * 65536).to_le_bytes());
    assert_eq!(
        component_descriptor(&angle, PARAM_ANGLE),
        (Some(vec![45.0]), Some(vec![45.0]))
    );

    let mut point = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    point[abi::PARAM_U_OFFSET + POINT_DEFAULT_X_OFFSET
        ..abi::PARAM_U_OFFSET + POINT_DEFAULT_X_OFFSET + 4]
        .copy_from_slice(&(25i32 * 65536).to_le_bytes());
    point[abi::PARAM_U_OFFSET + POINT_DEFAULT_Y_OFFSET
        ..abi::PARAM_U_OFFSET + POINT_DEFAULT_Y_OFFSET + 4]
        .copy_from_slice(&(-10i32 * 65536).to_le_bytes());
    assert_eq!(
        component_descriptor(&point, PARAM_POINT),
        (Some(vec![25.0, -10.0]), Some(vec![25.0, -10.0]))
    );

    let mut point3d = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    for (index, value) in [10.5f64, -20.25, 30.75].into_iter().enumerate() {
        let offset = abi::PARAM_U_OFFSET + 24 + index * 8;
        point3d[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    assert_eq!(
        component_descriptor(&point3d, PARAM_POINT3D),
        (
            Some(vec![10.5, -20.25, 30.75]),
            Some(vec![10.5, -20.25, 30.75])
        )
    );
}

#[test]
fn materialize_default_never_aliases_arbitrary_default_into_value() {
    let union = abi::PARAM_U_OFFSET;
    let mut arbitrary = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    arbitrary[union..union + 4].copy_from_slice(&[7, 0, 0, 0]);
    arbitrary[union + ARBITRARY_DEFAULT_HANDLE_OFFSET
        ..union + ARBITRARY_DEFAULT_HANDLE_OFFSET + abi::ARBITRARY_DEFAULT_SIZE]
        .copy_from_slice(&0x1234_5678_9abc_def0u64.to_le_bytes());
    arbitrary[union + ARBITRARY_VALUE_HANDLE_OFFSET
        ..union + ARBITRARY_VALUE_HANDLE_OFFSET + abi::ARBITRARY_VALUE_SIZE]
        .copy_from_slice(&0x5555_5555_5555_5555u64.to_le_bytes());
    arbitrary[union + ARBITRARY_REFCON_OFFSET
        ..union + ARBITRARY_REFCON_OFFSET + abi::ARBITRARY_REFCON_SIZE]
        .copy_from_slice(&0x0fed_cba9_8765_4321u64.to_le_bytes());

    materialize_default(&mut arbitrary, PARAM_ARBITRARY_DATA, 32, 20).unwrap();

    // The value is left null for the host's COPY; the default and refcon
    // metadata stay intact for that callback.
    assert_eq!(
        read_u64(&arbitrary, union + ARBITRARY_VALUE_HANDLE_OFFSET),
        0
    );
    assert_eq!(
        read_u64(&arbitrary, union + ARBITRARY_DEFAULT_HANDLE_OFFSET),
        0x1234_5678_9abc_def0
    );
    assert_eq!(&arbitrary[union..union + 4], &[7, 0, 0, 0]);
    assert_eq!(
        read_u64(&arbitrary, union + ARBITRARY_REFCON_OFFSET),
        0x0fed_cba9_8765_4321
    );
}

#[test]
fn arbitrary_null_default_leaves_value_uninitialized() {
    let union = abi::PARAM_U_OFFSET;
    let mut arbitrary = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    arbitrary[union + ARBITRARY_VALUE_HANDLE_OFFSET
        ..union + ARBITRARY_VALUE_HANDLE_OFFSET + abi::ARBITRARY_VALUE_SIZE]
        .copy_from_slice(&0x5555_5555_5555_5555u64.to_le_bytes());
    materialize_default(&mut arbitrary, PARAM_ARBITRARY_DATA, 32, 20).unwrap();
    assert_eq!(
        read_u64(&arbitrary, union + ARBITRARY_VALUE_HANDLE_OFFSET),
        0
    );
}

#[test]
fn combine_failures_keeps_every_error_visible_in_order() {
    assert!(combine_failures(Vec::new()).is_ok());
    let single = combine_failures(vec![ClassicError::Selector {
        selector: "GLOBAL_SETDOWN",
        error: 5,
    }])
    .unwrap_err();
    assert!(matches!(
        single,
        ClassicError::Selector {
            selector: "GLOBAL_SETDOWN",
            error: 5
        }
    ));
    let combined = combine_failures(vec![
        ClassicError::Arbitrary {
            operation: "DISPOSE",
            id: 3,
            message: "ARBITRARY_CALLBACK returned 9".into(),
        },
        ClassicError::Selector {
            selector: "GLOBAL_SETDOWN",
            error: 5,
        },
        ClassicError::Input("third".into()),
    ])
    .unwrap_err();
    assert_eq!(combined.selector_error_code(), None);
    assert_eq!(
        combined.to_string(),
        "arbitrary parameter id=3 DISPOSE failed: ARBITRARY_CALLBACK returned 9; additionally: selector GLOBAL_SETDOWN returned 5; additionally: invalid frame input: third"
    );
    let selector_primary = ClassicError::Compound {
        primary: Box::new(ClassicError::Selector {
            selector: "GLOBAL_SETDOWN",
            error: 5,
        }),
        secondary: Box::new(ClassicError::Input("cleanup".into())),
    };
    assert_eq!(selector_primary.selector_error_code(), Some(5));
}

fn dispose_failure(id: i16, error: i32) -> ClassicError {
    ClassicError::Arbitrary {
        operation: "DISPOSE",
        id,
        message: format!("ARBITRARY_CALLBACK returned {error}"),
    }
}

#[test]
fn finished_render_survives_dispose_failures_and_records_them() {
    let settled = settle_render_disposal(
        Ok::<Vec<String>, ClassicError>(Vec::new()),
        vec![dispose_failure(3, 9), dispose_failure(5, -1)],
        |recorded, failures| *recorded = failures,
    )
    .unwrap();
    assert_eq!(
        settled,
        [
            "arbitrary parameter id=3 DISPOSE failed: ARBITRARY_CALLBACK returned 9",
            "arbitrary parameter id=5 DISPOSE failed: ARBITRARY_CALLBACK returned -1",
        ]
    );

    let clean = settle_render_disposal(
        Ok::<Vec<String>, ClassicError>(vec!["untouched".into()]),
        Vec::new(),
        |recorded, failures| {
            assert!(failures.is_empty());
            recorded.push("recorded".into());
        },
    )
    .unwrap();
    assert_eq!(clean, ["untouched", "recorded"]);
}

#[test]
fn failed_render_keeps_its_error_primary_over_dispose_failures() {
    let failed = settle_render_disposal(
        Err::<(), _>(ClassicError::Selector {
            selector: "SMART_RENDER",
            error: 25,
        }),
        vec![dispose_failure(3, 9)],
        |_, _| panic!("a failed render has no report to record on"),
    )
    .unwrap_err();
    assert_eq!(failed.selector_error_code(), Some(25));
    assert_eq!(
        failed.to_string(),
        "selector SMART_RENDER returned 25; additionally: arbitrary parameter id=3 DISPOSE failed: ARBITRARY_CALLBACK returned 9"
    );

    let untouched = settle_render_disposal(
        Err::<(), _>(ClassicError::Input("bad frame".into())),
        Vec::new(),
        |_, _| panic!("a failed render has no report to record on"),
    )
    .unwrap_err();
    assert!(matches!(untouched, ClassicError::Input(ref message) if message == "bad frame"));
}

#[test]
fn global_setdown_error_stays_primary_over_dispose_failures() {
    let cleanup = || combine_failures(vec![dispose_failure(3, 9)]);

    assert_eq!(settle_global_setdown(Ok(0), Ok(())).unwrap(), 0);
    assert_eq!(settle_global_setdown(Ok(7), Ok(())).unwrap(), 7);

    let cleanup_only = settle_global_setdown(Ok(0), cleanup()).unwrap_err();
    assert_eq!(cleanup_only.selector_error_code(), None);
    assert!(matches!(
        cleanup_only,
        ClassicError::Arbitrary {
            operation: "DISPOSE",
            id: 3,
            ..
        }
    ));

    let setdown_code = settle_global_setdown(Ok(5), cleanup()).unwrap_err();
    assert_eq!(setdown_code.selector_error_code(), Some(5));
    assert_eq!(
        setdown_code.to_string(),
        "selector GLOBAL_SETDOWN returned 5; additionally: arbitrary parameter id=3 DISPOSE failed: ARBITRARY_CALLBACK returned 9"
    );

    let setdown_crash = settle_global_setdown(
        Err(ClassicError::SelectorGuest {
            selector: "GLOBAL_SETDOWN",
            source: GuestError::Callback("faulted".into()),
        }),
        cleanup(),
    )
    .unwrap_err();
    assert_eq!(setdown_crash.selector_error_code(), None);
    assert!(matches!(
        setdown_crash,
        ClassicError::Compound { ref primary, .. }
            if matches!(**primary, ClassicError::SelectorGuest { selector: "GLOBAL_SETDOWN", .. })
    ));
}

#[test]
fn applies_generic_editable_parameter_values() {
    let union = abi::PARAM_U_OFFSET;

    let mut fixed = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    let scalar = |value| ParameterValue {
        slot: None,
        name: "fixture".into(),
        value: Some(value),
        color: None,
        point: None,
        angle: None,
        point3d: None,
    };
    apply_parameter_value(&mut fixed, PARAM_FIXED_SLIDER, &scalar(12.5)).unwrap();
    assert_eq!(read_i32(&fixed, union), 12 * 65536 + 32768);

    let mut checkbox = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    apply_parameter_value(&mut checkbox, PARAM_CHECKBOX, &scalar(1.0)).unwrap();
    assert_eq!(read_i32(&checkbox, union), 1);

    let mut popup = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    apply_parameter_value(&mut popup, PARAM_POPUP, &scalar(2.0)).unwrap();
    assert_eq!(read_i32(&popup, union), 2);

    let mut float_slider = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    apply_parameter_value(&mut float_slider, PARAM_FLOAT_SLIDER, &scalar(42.25)).unwrap();
    assert_eq!(
        f64::from_le_bytes(
            float_slider[union..union + 8]
                .try_into()
                .expect("parameter value is eight bytes")
        ),
        42.25
    );

    let mut point = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    apply_parameter_value(
        &mut point,
        PARAM_POINT,
        &ParameterValue {
            name: "point".into(),
            slot: None,
            value: None,
            color: None,
            point: Some([42.5, -7.25]),
            angle: None,
            point3d: None,
        },
    )
    .unwrap();
    assert_eq!(
        read_i32(&point, abi::PARAM_U_OFFSET),
        (42.5 * 65536.0) as i32
    );
    assert_eq!(
        read_i32(&point, abi::PARAM_U_OFFSET + 4),
        (-7.25 * 65536.0) as i32
    );

    let mut angle = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    apply_parameter_value_for_layer(
        &mut angle,
        PARAM_ANGLE,
        &ParameterValue {
            name: "angle".into(),
            slot: None,
            value: None,
            color: None,
            point: None,
            angle: Some(12.5),
            point3d: None,
        },
        32,
        20,
    )
    .unwrap();
    assert_eq!(read_i32(&angle, union), (12.5 * 65536.0) as i32);

    let mut point3d = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    apply_parameter_value_for_layer(
        &mut point3d,
        PARAM_POINT3D,
        &ParameterValue {
            name: "point3d".into(),
            slot: None,
            value: None,
            color: None,
            point: None,
            angle: None,
            point3d: Some([50.0, 25.0, 75.0]),
        },
        32,
        20,
    )
    .unwrap();
    for (index, expected) in [16.0f64, 5.0, 15.0].into_iter().enumerate() {
        assert_eq!(
            f64::from_le_bytes(
                point3d[union + index * 8..union + index * 8 + 8]
                    .try_into()
                    .unwrap()
            ),
            expected
        );
    }
}

#[test]
fn fixture_frame_context_preserves_non_unit_time_step() {
    let mut input = vec![0u8; abi::PF_IN_DATA_SIZE];
    populate_frame_context(&mut input, 640, 360, 42, 7, 210, 30);
    assert_eq!(read_i32(&input, abi::IN_CURRENT_TIME_OFFSET), 42);
    assert_eq!(read_i32(&input, abi::IN_TIME_STEP_OFFSET), 7);
    assert_eq!(read_i32(&input, abi::IN_TOTAL_TIME_OFFSET), 210);
    assert_eq!(read_i32(&input, abi::IN_LOCAL_TIME_STEP_OFFSET), 7);
    assert_eq!(read_u32(&input, abi::IN_TIME_SCALE_OFFSET), 30);
}

#[test]
fn reports_and_applies_argb8_color_values() {
    let union = abi::PARAM_U_OFFSET;
    let mut definition = vec![0u8; abi::PF_PARAM_DEF_SIZE];
    definition[union..union + 8].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(
        color_descriptor(&definition, PARAM_COLOR),
        (Some([5, 6, 7, 8]), Some([5, 6, 7, 8]))
    );

    apply_parameter_value(
        &mut definition,
        PARAM_COLOR,
        &ParameterValue {
            slot: Some(2),
            name: "Key Color".into(),
            value: None,
            color: Some([255, 64, 128, 192]),
            point: None,
            angle: None,
            point3d: None,
        },
    )
    .unwrap();
    assert_eq!(
        &definition[union..union + abi::PF_PIXEL_SIZE],
        &[255, 64, 128, 192]
    );
    let applied = serde_json::to_value(AppliedParameter {
        slot: 2,
        name: "Color".into(),
        value: None,
        color: Some([255, 64, 128, 192]),
        point: None,
        angle: None,
        point3d: None,
    })
    .unwrap();
    assert_eq!(applied["slot"], 2);
    assert_eq!(applied["color"], serde_json::json!([255, 64, 128, 192]));
    assert!(applied.get("point").is_none());
}

#[test]
fn rejects_color_payload_for_numeric_parameter() {
    let mut definition = [0u8; abi::PF_PARAM_DEF_SIZE];
    let error = apply_parameter_value(
        &mut definition,
        PARAM_SLIDER,
        &ParameterValue {
            slot: None,
            name: "Amount".into(),
            value: None,
            color: Some([255, 1, 2, 3]),
            point: None,
            angle: None,
            point3d: None,
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("does not accept an ARGB8 color"));
}

#[test]
fn cleanup_guest_failures_are_reported_as_unclean() {
    assert_eq!(cleanup_error_code(Ok(0)), 0);
    assert_eq!(cleanup_error_code(Ok(17)), 17);
    assert_eq!(
        cleanup_error_code(Err(ClassicError::Input("fixture failure".into()))),
        CLEANUP_GUEST_ERROR
    );
}

#[test]
fn public_iterate16_callback_uses_the_observed_utility_slot() {
    assert_eq!(abi::UTILS_ITERATE16_OFFSET, 0x1f8);
    assert_eq!(abi::UTILS_ITERATE16_SIZE, std::mem::size_of::<u64>());
}

#[test]
fn declared_layer_parameters_inherit_the_active_input_world() {
    let input_world = (0..abi::PF_LAYER_DEF_SIZE as u8).collect::<Vec<_>>();
    let mut definition = vec![0xa5; abi::PF_PARAM_DEF_SIZE];
    definition[abi::PARAM_U_OFFSET + LAYER_DEFAULT_OFFSET
        ..abi::PARAM_U_OFFSET + LAYER_DEFAULT_OFFSET + 4]
        .copy_from_slice(&(-1i32).to_le_bytes());
    materialize_layer_world(&mut definition, PARAM_LAYER, &input_world);
    assert_eq!(
        &definition[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + abi::PF_LAYER_DEF_SIZE],
        input_world
    );

    let mut scalar = vec![0xa5; abi::PF_PARAM_DEF_SIZE];
    materialize_layer_world(&mut scalar, PARAM_SLIDER, &input_world);
    assert_eq!(
        &scalar[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + abi::PF_LAYER_DEF_SIZE],
        vec![0xa5; abi::PF_LAYER_DEF_SIZE]
    );

    let mut explicit_none = vec![0xa5; abi::PF_PARAM_DEF_SIZE];
    explicit_none[abi::PARAM_U_OFFSET + LAYER_DEFAULT_OFFSET
        ..abi::PARAM_U_OFFSET + LAYER_DEFAULT_OFFSET + 4]
        .copy_from_slice(&0i32.to_le_bytes());
    let explicit_before = explicit_none.clone();
    materialize_layer_world(&mut explicit_none, PARAM_LAYER, &input_world);
    assert_eq!(
        &explicit_none[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + abi::PF_LAYER_DEF_SIZE],
        &explicit_before[abi::PARAM_U_OFFSET..abi::PARAM_U_OFFSET + abi::PF_LAYER_DEF_SIZE]
    );
}

#[test]
fn resident_smart_watch_config_preserves_occurrence_and_bounds() {
    let all = smart_trace_watches("0x1ec0,1048576,all").unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].function_rva, Some(0x1ec0));
    assert_eq!(all[0].size, 1048576);
    assert_eq!(all[0].register, "rcx");
    assert_eq!(all[1].register, "rdx");
    assert_eq!(all[1].occurrence, None);
    assert_eq!(
        smart_trace_watches("1ec0,16,first").unwrap()[0].occurrence,
        Some(1)
    );
    for bad in [
        "1ec0,0,all",
        "1ec0,1048577,all",
        "no,16,all",
        "1ec0,16,other",
        "1ec0,16",
    ] {
        assert!(smart_trace_watches(bad).is_err(), "{bad}");
    }
}

#[test]
fn resident_watch_configuration_validation() {
    let parse = |s: &str| resident_trace_watches(s.as_bytes());
    let good = r#"[{"id":"plane","function_rva":42,"register":"stack5","dereference_offsets":[8,245760],"size":132710400}]"#;
    let watches = parse(good).unwrap();
    assert_eq!(watches[0].dereference_offsets, [8, 245760]);
    assert_eq!(watches[0].occurrence, None);
    for bad in [
        "[]".to_string(),
        good.replace("stack5", "rsp"),
        good.replace("132710400", "268435457"),
        good.replace("132710400", "0"),
        good.replace("\"size\"", "\"unknown\""),
        good.replace("\"size\":", "\"occurrence\":0,\"size\":"),
        good.replace("\"size\":", "\"instruction_rva\":1,\"size\":"),
        good.replace("\"size\":", "\"dereference_offset\":0,\"size\":"),
        format!(
            "[{},{}]",
            &good[1..good.len() - 1],
            &good[1..good.len() - 1]
        ),
    ] {
        assert!(parse(&bad).is_err(), "{bad}");
    }
    let single = good.replace(
        "\"dereference_offsets\":[8,245760]",
        "\"dereference_offset\":245760",
    );
    assert_eq!(parse(&single).unwrap()[0].dereference_offset, Some(245760));
}
