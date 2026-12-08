use super::app::{
    AegpRoundtripDispatch, HarnessApp, canonical_runtime_dependency_root,
    normalize_inspected_ui_parameters, parameters_for_native_action, show_aegp_roundtrip_actions,
};
use super::cli::{
    admit_cli_runtime_roots, cli_inspection_failure_document, cli_runtime_candidates_for_plugin,
    inspect_dependency_roots, plugin_read_diagnostic, read_plugin_hash,
    registered_cli_runtime_roots_for_unresolved, repository_root_from_runtime_paths,
    unique_cli_runtime_candidate, uses_interactive_frame_deadline,
};
use super::effect_chain::{
    ChainRenderStage, EffectChainSlot, chain_raw_extension, run_effect_chain,
};
use super::live_session::live_render;
use super::live_session::{
    InspectedRenderCapability, LiveRenderRequest, LiveSessionKey, LiveSessionState,
    inspected_render_capability, interactive_selection_failure, parameter_structure_signature,
    selected_interactive_session_selection,
};
use super::preflight::{
    DIAGNOSTIC_SCHEMA, DIAGNOSTIC_VERSION, DiagnosticHistory, DispatchIdentity, ImportKind,
    MAX_DIAGNOSTIC_FILE_BYTES, MAX_DIAGNOSTIC_SUMMARY_BYTES, MAX_DISCOVERY_FILE_BYTES,
    PreflightImportWarning, Selection, TaskResult, aggregate_missing_suites, diagnostic_details,
    diagnostic_directory, diagnostic_summary, discover_adjacent_imports, is_system_import_name,
    load_diagnostic_history, parse_delay_import_table, persist_diagnostic_with_nonce,
    persist_preflight_warnings, read_bounded_pe, resolve_adjacent_import,
};
use super::render_contract::{
    MissingSuite, ParameterInspectionState, TaskKind, apply_dynamic_ui_report,
    apply_typed_assignments, apply_typed_render_assignments, assign_layer_paths, compare_images,
    compatibility_matrix, depth_render_classification, failure_diagnostics,
    host_request_validation_failure, matrix_error_summary, matrix_success_classification,
    native_failure_status, parameter_inspection_message, parameter_inspection_state,
    parameter_inspection_status, prepare_render_preview, receive_task_result,
    render_action_enabled, render_diagnostics, report_ui_output_failure, typed_failure_document,
    typed_request_dependencies, typed_request_document, typed_request_render_settings,
    typed_request_timing, update_params_ui_failure, user_changed_diagnostic_status,
    user_changed_suite_leases_unbalanced, visible_report_summary,
};
use super::ui::AexUiKit;
use super::viewer::{canonical_deverbatim, is_supported_input_image};
use crate::shared_ui::AegpRoundtripAction;
use eframe::egui;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};
use std::{fs, thread};

fn chain_test_app(root: &Path) -> HarnessApp {
    let mut app = HarnessApp::new(root.to_path_buf());
    app.live_render = false;
    for (index, name) in ["first.aex", "second.aex"].iter().enumerate() {
        app.close_selected_aex();
        app.selection = Some(Selection {
            path: root.join(name),
            size: 1,
            sha256: "11".repeat(32),
            modified: None,
        });
        app.session_approved = true;
        app.parameter_inspection_state = ParameterInspectionState::Ready;
        app.smart_render_capability = Some(InspectedRenderCapability {
            smart_render_advertised: false,
            out_flags2: 0,
        });
        let mut value = parameter(1, "float");
        value.value = (index + 1) as f64;
        app.parameters = vec![value.clone()];
        app.parameter_defaults = vec![value];
        app.effect_chain.push(EffectChainSlot {
            enabled: true,
            editor: app.capture_effect(),
        });
    }
    app.active_effect = 1;
    app
}

#[test]
fn effect_chain_editor_preserves_independent_controls_and_order() {
    let root = temporary_directory("chain-editor");
    let mut app = chain_test_app(&root);
    app.select_chain_effect(0);
    assert_eq!(app.parameters[0].value, 1.0);
    app.parameters[0].value = 7.0;
    app.host_context =
        Some(serde_json::from_value(serde_json::json!({"mask_scene":{"masks":[]}})).unwrap());
    app.runtime_dependency_roots.push(root.join("runtime-a"));
    app.custom_ui_click_point = [83, 17];
    app.apply_custom_ui_draw_to_render = true;
    app.select_chain_effect(1);
    assert_eq!(app.parameters[0].value, 2.0);
    assert!(app.host_context.is_none());
    assert!(app.runtime_dependency_roots.is_empty());
    assert!(!app.apply_custom_ui_draw_to_render);
    app.select_chain_effect(0);
    assert_eq!(app.parameters[0].value, 7.0);
    assert!(app.host_context.is_some());
    assert_eq!(app.custom_ui_click_point, [83, 17]);
    assert_eq!(app.runtime_dependency_roots, [root.join("runtime-a")]);
    app.move_chain_effect(1);
    app.save_active_effect();
    let plan = app.chain_render_plan().unwrap();
    assert_eq!(
        plan.iter()
            .map(|s| s.parameters[0].value)
            .collect::<Vec<_>>(),
        [2.0, 7.0]
    );
    assert_eq!(plan[1].plugin, root.join("first.aex"));
    app.effect_chain[0].enabled = false;
    let plan = app.chain_render_plan().unwrap();
    assert_eq!(plan.len(), 1);
    assert_eq!(plan[0].ordinal, 2);
    app.remove_chain_effect();
    assert_eq!(app.effect_chain.len(), 1);
    assert_eq!(app.parameters[0].value, 2.0);
    assert!(!app.effect_chain[0].enabled);
    app.remove_chain_effect();
    assert!(app.selection.is_none());
    assert!(app.effect_chain.is_empty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn effect_chain_accepts_deep_and_rejects_missing_or_audio_stages_without_launch() {
    use aexcompat_broker::image_render::RenderPixelFormat;
    let root = temporary_directory("chain-validation");
    let mut app = chain_test_app(&root);
    for format in [RenderPixelFormat::Argb16, RenderPixelFormat::Argb32f] {
        app.pixel_format = format;
        assert_eq!(app.chain_render_plan().unwrap().len(), 2);
        assert!(!app.busy);
        assert!(app.receiver.is_none());
    }
    app.pixel_format = RenderPixelFormat::Argb8;
    app.effect_chain[0].editor.smart_render_capability = None;
    assert!(app.chain_render_plan().err().unwrap().contains("Effect 1"));
    app.effect_chain[0].enabled = false;
    assert_eq!(app.chain_render_plan().unwrap().len(), 1);
    app.audio_effect_only = true;
    app.save_active_effect();
    assert!(app.chain_render_plan().err().unwrap().contains("audio"));
    app.effect_chain[1].enabled = false;
    assert!(app.chain_render_plan().err().unwrap().contains("Enable"));
    assert!(!root.join("forbidden.png").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn effect_chain_bypassed_failed_selected_stage_does_not_disable_final_render() {
    let root = temporary_directory("chain-bypass-readiness");
    let mut app = chain_test_app(&root);
    app.input_image = Some(root.join("input.png"));
    app.select_chain_effect(0);
    app.smart_render_capability = None;
    app.session_approved = false;
    app.audio_effect_only = true;
    assert!(!app.current_image_render_ready());
    app.effect_chain[0].enabled = false;
    assert!(app.current_image_render_ready());
    assert_eq!(app.chain_render_plan().unwrap()[0].ordinal, 2);
    app.effect_chain[1].enabled = false;
    assert!(!app.current_image_render_ready());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn effect_chain_keeps_pending_supervised_update_on_its_source_stage() {
    let root = temporary_directory("chain-supervised");
    let mut app = chain_test_app(&root);
    app.pending_parameter_slot = Some(1);
    app.live_render_due = Some(Instant::now() + Duration::from_millis(500));
    let due = app.live_render_due;
    app.select_chain_effect(0);
    app.move_chain_effect(0);
    app.remove_chain_effect();
    app.add_chain_effect_path(root.join("third.aex"));
    app.render_to(root.join("pending.png"));
    assert_eq!(app.active_effect, 1);
    assert_eq!(app.effect_chain.len(), 2);
    assert_eq!(app.pending_parameter_slot, Some(1));
    assert_eq!(app.live_render_due, due);
    assert!(app.receiver.is_none());
    // Once the native callback has completed, stage selection is available.
    app.pending_parameter_slot = None;
    app.select_chain_effect(0);
    assert_eq!(app.active_effect, 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn effect_chain_gui_buttons_select_reorder_remove_and_respect_busy_state() {
    fn draw(
        app: &mut HarnessApp,
        context: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        context.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(420.0, 800.0),
                )),
                events,
                ..Default::default()
            },
            |context| {
                egui::CentralPanel::default().show(context, |ui| app.show_effect_chain(ui));
            },
        )
    }
    fn text_rect(shape: &egui::Shape, label: &str) -> Option<egui::Rect> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(shape.visual_bounding_rect())
            }
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| text_rect(shape, label)),
            _ => None,
        }
    }
    fn click(app: &mut HarnessApp, context: &egui::Context, label: &str) {
        let frame = draw(app, context, Vec::new());
        let rect = frame
            .shapes
            .iter()
            .find_map(|shape| text_rect(&shape.shape, label))
            .unwrap_or_else(|| panic!("missing GUI control {label}"));
        draw(
            app,
            context,
            vec![
                egui::Event::PointerMoved(rect.center()),
                egui::Event::PointerButton {
                    pos: rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                },
                egui::Event::PointerButton {
                    pos: rect.center(),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    let root = temporary_directory("chain-ui-buttons");
    let mut app = chain_test_app(&root);
    let context = egui::Context::default();
    click(&mut app, &context, "1  first");
    assert_eq!(app.active_effect, 0);
    assert_eq!(app.parameters[0].value, 1.0);
    click(&mut app, &context, "Down");
    assert_eq!(app.active_effect, 1);
    assert!(
        app.effect_chain[0]
            .editor
            .selection
            .as_ref()
            .unwrap()
            .path
            .ends_with("second.aex")
    );
    app.busy = true;
    click(&mut app, &context, "Remove");
    assert_eq!(app.effect_chain.len(), 2);
    app.busy = false;
    click(&mut app, &context, "Remove");
    assert_eq!(app.effect_chain.len(), 1);
    assert_eq!(app.parameters[0].value, 2.0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn effect_chain_pixels_are_serial_order_sensitive_and_cleanup_is_complete() {
    let root = temporary_directory("chain-pixels");
    let app = chain_test_app(&root);
    let mut plan = app.chain_render_plan().unwrap();
    let input = root.join("input.png");
    image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 20, 30, 255]))
        .save(&input)
        .unwrap();
    let mut observed = Vec::new();
    let mut transform =
        |stage: &ChainRenderStage,
         from: &Path,
         to: &Path,
         _: Option<&aexcompat_broker::image_render::NativeImageInput>| {
            observed.push(stage.plugin.clone());
            let mut image = image::open(from).unwrap().into_rgba8();
            for pixel in image.pixels_mut() {
                if stage.plugin.ends_with("first.aex") {
                    pixel[0] += 5;
                } else {
                    pixel[0] *= 2;
                }
            }
            image.save(to).unwrap();
            Ok(serde_json::json!({"passed": true, "plugin_sha256": "22".repeat(32)}))
        };
    let output = root.join("forward.png");
    let report = run_effect_chain(&root, &input, &output, &plan, &mut transform);
    assert_eq!(report["passed"], true, "{report}");
    assert_eq!(
        report["stages"][0]["inspection_plugin_sha256"],
        "11".repeat(32)
    );
    assert_eq!(report["stages"][0]["plugin_sha256"], "22".repeat(32));
    assert_eq!(
        image::open(&output).unwrap().into_rgba8().get_pixel(0, 0)[0],
        30
    );
    plan.reverse();
    let output = root.join("reverse.png");
    assert_eq!(
        run_effect_chain(&root, &input, &output, &plan, &mut transform)["passed"],
        true
    );
    assert_eq!(
        image::open(output).unwrap().into_rgba8().get_pixel(0, 0)[0],
        25
    );
    assert_eq!(
        observed,
        [
            root.join("first.aex"),
            root.join("second.aex"),
            root.join("second.aex"),
            root.join("first.aex")
        ]
    );
    assert_eq!(
        fs::read_dir(root.join("target/chain-transport"))
            .unwrap()
            .count(),
        0
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn effect_chain_stops_on_error_or_invalid_image_never_publishes_partial_output() {
    let root = temporary_directory("chain-failure");
    let app = chain_test_app(&root);
    let plan = app.chain_render_plan().unwrap();
    let input = root.join("input.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]))
        .save(&input)
        .unwrap();
    for mode in [
        "native-false",
        "exception",
        "missing",
        "corrupt",
        "second-fails",
    ] {
        let mut calls = 0;
        let output = root.join(format!("{mode}.png"));
        let report = run_effect_chain(&root, &input, &output, &plan, |_, from, to, _| {
            calls += 1;
            match mode {
                "native-false" => Ok(serde_json::json!({"passed": false, "render_error": -1})),
                "exception" => Err("worker exited".into()),
                "missing" => Ok(serde_json::json!({"passed": true})),
                "corrupt" => {
                    fs::write(to, b"not an image").unwrap();
                    Ok(serde_json::json!({"passed": true}))
                }
                _ if calls == 2 => Err("second effect failed".into()),
                _ => {
                    fs::copy(from, to).unwrap();
                    Ok(serde_json::json!({"passed": true}))
                }
            }
        });
        assert_eq!(report["passed"], false, "{mode}: {report}");
        assert_eq!(calls, if mode == "second-fails" { 2 } else { 1 });
        assert_eq!(report["failed_stage"], calls);
        assert!(!output.exists());
        assert_eq!(
            fs::read_dir(root.join("target/chain-transport"))
                .unwrap()
                .count(),
            0
        );
    }
    let mut calls = 0;
    let report = run_effect_chain(&root, &input, &input, &plan, |_, _, _, _| {
        calls += 1;
        unreachable!()
    });
    assert_eq!(report["passed"], false);
    assert_eq!(calls, 0);
    assert_eq!(
        image::open(&input).unwrap().into_rgba8().get_pixel(0, 0).0,
        [1, 2, 3, 255]
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn effect_chain_poll_displays_final_image_and_failure_clears_preview() {
    let root = temporary_directory("chain-poll");
    let mut app = chain_test_app(&root);
    let output = root.join("final.png");
    image::RgbaImage::from_pixel(3, 2, image::Rgba([30, 20, 10, 255]))
        .save(&output)
        .unwrap();
    let context = egui::Context::default();
    for success in [true, false] {
        let (send, receive) = mpsc::channel();
        app.receiver = Some(receive);
        app.busy = true;
        app.rendering = true;
        app.task_kind = TaskKind::RenderChain;
        send.send(TaskResult {
            success,
            body: serde_json::json!({"passed":success,"stage":"effect_chain_render"}).to_string(),
            output: success.then(|| output.clone()),
            preview_image: None,
            operation: None,
            identity: None,
            diagnostic_eligible: false,
        })
        .unwrap();
        app.poll(&context);
        assert_eq!(app.preview.is_some(), success);
        assert_eq!(app.output_image.is_some(), success);
        assert!(!app.busy);
        assert!(!app.rendering);
        assert!(app.receiver.is_none());
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn effect_chain_poll_discards_a_result_for_changed_render_settings() {
    let root = temporary_directory("chain-stale-result");
    let mut app = chain_test_app(&root);
    let output = root.join("old-settings.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]))
        .save(&output)
        .unwrap();
    app.chain_render_fingerprint = Some(app.current_render_input_fingerprint());
    fs::write(output.with_extension("rgba32f-le"), [0u8; 16]).unwrap();
    app.frame += 1;
    let (send, receive) = mpsc::channel();
    app.receiver = Some(receive);
    app.busy = true;
    app.task_kind = TaskKind::RenderChain;
    send.send(TaskResult {
        success: true,
        body: serde_json::json!({"passed":true,"pixel_format":"argb32f"}).to_string(),
        output: Some(output.clone()),
        preview_image: None,
        operation: None,
        identity: None,
        diagnostic_eligible: false,
    })
    .unwrap();
    app.poll(&egui::Context::default());
    assert!(app.preview.is_none());
    assert!(app.output_image.is_none());
    assert!(!output.exists());
    assert!(!output.with_extension("rgba32f-le").exists());
    assert!(app.report.contains("settings changed"));
    assert!(app.chain_render_fingerprint.is_none());
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "requires Release worker and built performance / still-primary SDK probes"]
fn effect_chain_native_gui_preview_applies_both_aex_stages() {
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let scratch = temporary_directory("chain-native");
    let input = scratch.join("input.png");
    let output = scratch.join("output.png");
    image::RgbaImage::from_pixel(8, 5, image::Rgba([73, 19, 41, 255]))
        .save(&input)
        .unwrap();
    let plugins = [
        repository.join("target/instruments-build/pf-performance-probe/pf_performance_probe.aex"),
        repository.join(
            "target/instruments-build/pf-wide-time-probe/pf_automatic_wide_time_allowed_probe.aex",
        ),
    ];
    let mut app = HarnessApp::new(repository.clone());
    app.live_render = false;
    let context = egui::Context::default();
    for plugin in plugins {
        assert!(plugin.is_file(), "build {} first", plugin.display());
        app.add_chain_effect_path(plugin);
        let deadline = Instant::now() + Duration::from_secs(30);
        while app.busy && Instant::now() < deadline {
            app.poll(&context);
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!app.busy, "inspection timeout: {}", app.report);
        assert!(app.smart_render_capability.is_some(), "{}", app.report);
    }
    app.input_image = Some(input);
    // A stale inspection identity must be reported separately, not copied
    // into the identity observed by the actual native render.
    app.effect_chain[0]
        .editor
        .selection
        .as_mut()
        .unwrap()
        .sha256 = "00".repeat(32);
    app.render_to(output.clone());
    assert!(app.task_kind == TaskKind::RenderChain);
    let deadline = Instant::now() + Duration::from_secs(30);
    while app.busy && Instant::now() < deadline {
        app.poll(&context);
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!app.busy, "render timeout");
    let report: serde_json::Value = serde_json::from_str(&app.report).unwrap();
    assert_eq!(report["passed"], true, "{report}");
    assert_eq!(report["stages"].as_array().unwrap().len(), 2);
    let first = &report["stages"][0];
    assert_eq!(first["inspection_plugin_sha256"], "00".repeat(32));
    let actual = format!(
        "{:x}",
        Sha256::digest(
            fs::read(&app.effect_chain[0].editor.selection.as_ref().unwrap().path).unwrap()
        )
    );
    assert_eq!(first["plugin_sha256"], actual);
    assert_eq!(first["render"]["plugin_sha256"], actual);
    assert!(app.preview.is_some());
    let pixels = image::open(&output).unwrap().into_rgba8();
    assert_eq!(pixels.get_pixel(0, 0).0, [0, 0, 0, 255]);
    assert_eq!(pixels.get_pixel(2, 1).0, [3, 3, 0, 255]);
    println!("{report}");
    assert_eq!(
        fs::read_dir(repository.join("target/chain-transport"))
            .unwrap()
            .count(),
        0
    );
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
#[ignore = "requires Release worker and built deep-copy / still-primary SDK probes"]
fn effect_chain_native_gui_preserves_deep_precision_in_both_orders() {
    use aexcompat_broker::image_render::{NativeImageInput, RenderPixelFormat};
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let scratch = temporary_directory("chain-native-deep");
    for format in [RenderPixelFormat::Argb16, RenderPixelFormat::Argb32f] {
        let input = scratch.join(format!("{}.tiff", format.report_name()));
        if format == RenderPixelFormat::Argb16 {
            image::ImageBuffer::<image::Rgba<u16>, Vec<u16>>::from_pixel(
                7,
                3,
                image::Rgba([20001, 7, 40001, 32769]),
            )
            .save(&input)
            .unwrap();
        } else {
            image::ImageBuffer::<image::Rgba<f32>, Vec<f32>>::from_pixel(
                7,
                3,
                image::Rgba([1.25, -0.125, 0.1001, 0.5]),
            )
            .save(&input)
            .unwrap();
        }
        let secondary = scratch.join(format!("{}-secondary.tiff", format.report_name()));
        if format == RenderPixelFormat::Argb16 {
            image::ImageBuffer::<image::Rgba<u16>, Vec<u16>>::from_pixel(
                7,
                3,
                image::Rgba([10003, 22223, 40001, 32769]),
            )
            .save(&secondary)
            .unwrap();
        } else {
            image::ImageBuffer::<image::Rgba<f32>, Vec<f32>>::from_pixel(
                7,
                3,
                image::Rgba([2.25, -0.25, 0.3001, 0.5]),
            )
            .save(&secondary)
            .unwrap();
        }
        for reverse in [false, true] {
            for use_secondary in [false, true] {
                let expected = NativeImageInput::decode(
                    if use_secondary { &secondary } else { &input },
                    format,
                )
                .unwrap();
                let mut plugins = [
                repository.join("target/instruments-build/pf-wide-time-probe/pf_deep_copy_probe.aex"),
                repository.join("target/instruments-build/pf-wide-time-probe/pf_automatic_wide_time_allowed_probe.aex"),
            ];
                if reverse {
                    plugins.reverse();
                }
                let mut app = HarnessApp::new(repository.clone());
                app.live_render = false;
                let context = egui::Context::default();
                for plugin in plugins {
                    assert!(plugin.is_file(), "build {} first", plugin.display());
                    app.add_chain_effect_path(plugin);
                    let deadline = Instant::now() + Duration::from_secs(30);
                    while app.busy && Instant::now() < deadline {
                        app.poll(&context);
                        thread::sleep(Duration::from_millis(10));
                    }
                    assert!(
                        !app.busy && app.smart_render_capability.is_some(),
                        "{}",
                        app.report
                    );
                }
                app.input_image = Some(input.clone());
                app.pixel_format = format;
                if use_secondary {
                    app.select_chain_effect(if reverse { 1 } else { 0 });
                    let layer = app
                        .parameters
                        .iter_mut()
                        .find(|p| p.kind == "layer" && p.slot == 1)
                        .expect("probe layer");
                    layer.layer_path = Some(secondary.clone());
                }
                let output = scratch.join(format!(
                    "{}-{reverse}-{use_secondary}.png",
                    format.report_name()
                ));
                app.render_to(output.clone());
                assert!(app.task_kind == TaskKind::RenderChain);
                let deadline = Instant::now() + Duration::from_secs(30);
                while app.busy && Instant::now() < deadline {
                    app.poll(&context);
                    thread::sleep(Duration::from_millis(10));
                }
                assert!(!app.busy, "render timeout");
                let report: serde_json::Value = serde_json::from_str(&app.report).unwrap();
                assert_eq!(report["passed"], true, "{report}");
                assert_eq!(report["pixel_format"], format.report_name());
                assert_eq!(report["stages"].as_array().unwrap().len(), 2);
                assert!(app.preview.is_some());
                let raw = NativeImageInput::read_raw(
                    &output.with_extension(chain_raw_extension(format).unwrap()),
                    7,
                    3,
                    format,
                )
                .unwrap();
                assert_eq!(raw.rgba, expected.rgba, "{format:?} reverse={reverse}");
                if format == RenderPixelFormat::Argb16 {
                    assert_eq!(
                        image::open(&output).unwrap().color(),
                        image::ColorType::Rgba16
                    );
                    assert_eq!(
                        NativeImageInput::decode(&output, format).unwrap().rgba,
                        expected.rgba
                    );
                }
                println!(
                    "deep chain {format:?} reverse={reverse} secondary={use_secondary}: exact native pixels preserved"
                );
            }
        }
    }
    assert_eq!(
        fs::read_dir(repository.join("target/chain-transport"))
            .unwrap()
            .count(),
        0
    );
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn effect_chain_deep_rejects_missing_truncated_nonfinite_and_mixed_depth_output() {
    use aexcompat_broker::image_render::RenderPixelFormat;
    let root = temporary_directory("chain-deep-failure");
    let mut app = chain_test_app(&root);
    app.pixel_format = RenderPixelFormat::Argb32f;
    let mut plan = app.chain_render_plan().unwrap();
    let input = root.join("input.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]))
        .save(&input)
        .unwrap();
    for mode in ["missing", "truncated", "nonfinite", "second-error"] {
        let output = root.join(format!("{mode}.png"));
        let mut calls = 0;
        let report = run_effect_chain(&root, &input, &output, &plan, |_, from, to, native| {
            calls += 1;
            if calls == 2 {
                return Err("second failed".into());
            }
            fs::copy(from, to).unwrap();
            let mut rgba = native.unwrap().rgba.clone();
            if mode == "truncated" {
                rgba.pop();
            }
            if mode == "nonfinite" {
                rgba[..4].copy_from_slice(&f32::NAN.to_le_bytes());
            }
            if mode != "missing" {
                fs::write(to.with_extension("rgba32f-le"), rgba).unwrap();
            }
            Ok(serde_json::json!({"passed":true}))
        });
        assert_eq!(report["passed"], false, "{report}");
        assert_eq!(calls, if mode == "second-error" { 2 } else { 1 });
        assert!(!output.exists());
        assert!(!output.with_extension("rgba32f-le").exists());
        assert_eq!(
            fs::read_dir(root.join("target/chain-transport"))
                .unwrap()
                .count(),
            0
        );
    }
    plan[0].pixel_format = RenderPixelFormat::Argb16;
    let report = run_effect_chain(
        &root,
        &input,
        &root.join("mixed.png"),
        &plan,
        |_, _, _, _| unreachable!(),
    );
    assert_eq!(report["passed"], false);
    assert!(report["error"].as_str().unwrap().contains("selected depth"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn effect_chain_deep_uses_native_intermediates_and_publishes_atomically() {
    use aexcompat_broker::image_render::{NativeImageInput, RenderPixelFormat};
    let root = temporary_directory("chain-deep-values");
    let input = root.join("input.png");
    image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255]))
        .save(&input)
        .unwrap();
    let mut app = chain_test_app(&root);
    for format in [RenderPixelFormat::Argb16, RenderPixelFormat::Argb32f] {
        app.pixel_format = format;
        let plan = app.chain_render_plan().unwrap();
        for collision in [false, true] {
            let output = root.join(format!("{}-{collision}.png", format.report_name()));
            let raw_path = output.with_extension(chain_raw_extension(format).unwrap());
            let report = run_effect_chain(&root, &input, &output, &plan, |stage, _, to, native| {
                let native = native.unwrap();
                let rgba = if format == RenderPixelFormat::Argb16 {
                    let red = if stage.ordinal == 1 {
                        10001u16
                    } else {
                        u16::from_le_bytes(native.rgba[..2].try_into().unwrap()) + 1
                    };
                    [red, 3, 20001, 16385]
                        .into_iter()
                        .flat_map(u16::to_le_bytes)
                        .collect::<Vec<_>>()
                } else {
                    if stage.ordinal == 1 {
                        [1.25f32, -0.125, 0.1001, 0.5]
                            .into_iter()
                            .flat_map(f32::to_le_bytes)
                            .collect()
                    } else {
                        let first = f32::from_le_bytes(native.rgba[..4].try_into().unwrap());
                        assert_eq!(first, 1.25);
                        assert_eq!(
                            f32::from_le_bytes(native.rgba[4..8].try_into().unwrap()),
                            -0.125
                        );
                        [(first - 1.0) * 2.0, 0.75, 0.1001, 0.5]
                            .into_iter()
                            .flat_map(f32::to_le_bytes)
                            .collect()
                    }
                };
                // Deliberately unrelated preview: the second stage must use raw.
                fs::copy(&input, to).unwrap();
                fs::write(
                    to.with_extension(chain_raw_extension(format).unwrap()),
                    rgba,
                )
                .unwrap();
                if collision && stage.ordinal == 2 {
                    fs::write(&output, b"foreign output").unwrap();
                }
                Ok(serde_json::json!({"passed":true}))
            });
            assert_eq!(report["passed"], !collision, "{report}");
            if collision {
                assert!(!raw_path.exists());
                assert_eq!(fs::read(&output).unwrap(), b"foreign output");
            } else {
                let raw = NativeImageInput::read_raw(&raw_path, 1, 1, format).unwrap();
                if format == RenderPixelFormat::Argb16 {
                    assert_eq!(u16::from_le_bytes(raw.rgba[..2].try_into().unwrap()), 10002);
                } else {
                    assert_eq!(f32::from_le_bytes(raw.rgba[..4].try_into().unwrap()), 0.5);
                }
                let protected = root.join(format!("{}-protected.png", format.report_name()));
                let protected_raw = protected.with_extension(chain_raw_extension(format).unwrap());
                fs::write(&protected_raw, b"foreign raw").unwrap();
                let report = run_effect_chain(&root, &input, &protected, &plan, |_, _, _, _| {
                    panic!("existing raw must reject before launch")
                });
                assert_eq!(report["passed"], false);
                assert_eq!(fs::read(protected_raw).unwrap(), b"foreign raw");
                assert!(!protected.exists());
            }
            assert_eq!(
                fs::read_dir(root.join("target/chain-transport"))
                    .unwrap()
                    .count(),
                0
            );
        }
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn frame_deadline_check_covers_exactly_the_commands_that_read_the_override() {
    for command in [
        "--render-experimental",
        "--render-experimental-smart-32-gpu-auto-policy",
        "--render-experimental-session-param",
        "--render-experimental-request",
        "--render-raw",
        "--render-exr",
        "--render-fixture",
        "--probe-experimental-nop-render",
        "--probe-experimental-expand-buffer",
    ] {
        assert!(uses_interactive_frame_deadline(command), "{command}");
    }
    for command in [
        "--probe-experimental-options-dialog",
        "--probe-experimental-automatic-options-dialog",
        "--render-differential",
        "--render-performance-diagnostics",
        "--render-memory-diagnostics",
        "--inspect-experimental",
        "--compare-images",
        "--trigger-experimental-button",
        "--dispatch-experimental-aegp-idle",
        "--initialize-experimental-aegp",
    ] {
        assert!(!uses_interactive_frame_deadline(command), "{command}");
    }
}

#[test]
#[cfg(windows)]
fn live_still_primary_reopens_on_same_size_source_change() {
    use aexcompat_broker::image_render::{
        InteractiveCapabilitySource, InteractiveRenderPath, InteractiveSessionSelection,
        RenderPixelFormat, RenderTiming,
    };
    use sha2::{Digest, Sha256};
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let plugin = repository.join(
        "target/instruments-build/pf-wide-time-probe/pf_automatic_wide_time_allowed_probe.aex",
    );
    if !plugin.is_file()
        || !repository
            .join("target/minihost-build/aex_worker.exe")
            .is_file()
    {
        eprintln!("skipping live still-primary: build the worker and future-primary probe first");
        return;
    }
    let scratch = temporary_directory("live-still-primary");
    let input_path = scratch.join("input.png");
    let mut state = LiveSessionState {
        decoded: None,
        cached_opencl_policy: None,
        open: None,
        active_auto_gpu_fallback_reason: None,
        active_auto_gpu_promoted_from: None,
        session_generation: 0,
        pending_close_summary: None,
    };
    let (respond, _) = mpsc::channel();
    let mut request = LiveRenderRequest {
        repository: repository.clone(),
        plugin_path: plugin.clone(),
        plugin_sha256: format!("{:x}", Sha256::digest(fs::read(&plugin).unwrap())),
        dependencies: Vec::new(),
        dependency_search_dirs: vec![plugin.parent().unwrap().to_path_buf()],
        parameters: Vec::new(),
        selection: InteractiveSessionSelection::new(
            InteractiveRenderPath::SmartFx,
            InteractiveCapabilitySource::AdvertisedSmart,
            1,
            0,
        )
        .unwrap(),
        input_path: input_path.clone(),
        timing: RenderTiming::default(),
        pixel_format: RenderPixelFormat::Argb8,
        gpu_backend: aexcompat_broker::image_render::RenderGpuBackend::Auto,
        auto_opencl: false,
        output: scratch.join("first.png"),
        write_output_png: true,
        preview_downsample: 1,
        respond,
        identity: test_identity(0x11),
        diagnostic_eligible: false,
    };
    for (index, color, generation) in [
        (0, [17, 83, 149, 255], 1),
        (1, [17, 83, 149, 255], 1),
        (2, [71, 23, 9, 255], 2),
    ] {
        image::RgbaImage::from_pixel(8, 5, image::Rgba(color))
            .save(&input_path)
            .unwrap();
        request.output = scratch.join(format!("frame-{index}.png"));
        let (body, _, _) = live_render(&mut state, &request).unwrap();
        let report: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(report["passed"], true, "{report}");
        assert!(
            report.get("resident_session_fallback").is_none(),
            "{report}"
        );
        assert_eq!(report["primary_input_temporal_model"], "static");
        assert_eq!(state.session_generation, generation);
        assert_eq!(
            image::open(&request.output)
                .unwrap()
                .into_rgba8()
                .into_raw(),
            color.repeat(40)
        );
    }
    state.close_current();
    fs::remove_dir_all(scratch).unwrap();
}

#[test]
fn repository_root_prefers_worktree_cwd_to_a_separated_binary_location() {
    let fixture = std::env::temp_dir().join(format!(
        "aexcompat-harness-root-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let root = fixture.join("worktree");
    std::fs::create_dir_all(root.join("guest")).unwrap();
    std::fs::create_dir_all(root.join("broker/crates/harness")).unwrap();
    std::fs::write(root.join("guest/Cargo.toml"), "[workspace]\n").unwrap();
    std::fs::write(root.join("broker/Cargo.toml"), "[workspace]\n").unwrap();

    let cwd = root.join("broker/crates/harness");
    let separated_exe = fixture.join("target/debug/aexcompat-harness.exe");
    assert_eq!(
        repository_root_from_runtime_paths(Some(cwd), Some(separated_exe)),
        Some(root)
    );
    std::fs::remove_dir_all(fixture).unwrap();
}

#[test]
fn aegp_roundtrip_gui_exposes_and_routes_each_shipping_action() {
    let ui_kit = AexUiKit::default();
    for expected in AegpRoundtripAction::ALL {
        let click = |busy| {
            let ctx = egui::Context::default();
            let mut rect = egui::Rect::NOTHING;
            ctx.begin_pass(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500.0, 500.0),
                )),
                ..Default::default()
            });
            egui::CentralPanel::default().show(&ctx, |ui| {
                let (clicked, buttons) = show_aegp_roundtrip_actions(ui, busy, &ui_kit);
                assert_eq!(clicked, None);
                assert_eq!(
                    buttons
                        .iter()
                        .map(|(action, _)| *action)
                        .collect::<Vec<_>>(),
                    AegpRoundtripAction::ALL
                );
                rect = buttons
                    .into_iter()
                    .find(|(action, _)| *action == expected)
                    .unwrap()
                    .1;
            });
            let _ = ctx.end_pass();

            ctx.begin_pass(egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(500.0, 500.0),
                )),
                events: vec![
                    egui::Event::PointerMoved(rect.center()),
                    egui::Event::PointerButton {
                        pos: rect.center(),
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                    egui::Event::PointerButton {
                        pos: rect.center(),
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            });
            let mut clicked = None;
            egui::CentralPanel::default().show(&ctx, |ui| {
                clicked = show_aegp_roundtrip_actions(ui, busy, &ui_kit).0;
            });
            let _ = ctx.end_pass();
            clicked
        };
        assert_eq!(click(false), Some(expected));
        assert_eq!(click(true), None, "busy GUI must reject a second task");
    }

    let expected = [
        (
            "dispatch_aegp_keyframe_roundtrip",
            aexcompat_broker::image_render::dispatch_experimental_aegp_keyframe_roundtrip
                as AegpRoundtripDispatch,
        ),
        (
            "dispatch_aegp_seek_roundtrip",
            aexcompat_broker::image_render::dispatch_experimental_aegp_seek_roundtrip
                as AegpRoundtripDispatch,
        ),
        (
            "dispatch_aegp_trim_roundtrip",
            aexcompat_broker::image_render::dispatch_experimental_aegp_trim_roundtrip
                as AegpRoundtripDispatch,
        ),
        (
            "dispatch_aegp_switch_roundtrip",
            aexcompat_broker::image_render::dispatch_experimental_aegp_switch_roundtrip
                as AegpRoundtripDispatch,
        ),
    ];
    for (action, (operation, dispatch)) in AegpRoundtripAction::ALL.into_iter().zip(expected) {
        let spec = action.spec();
        assert_eq!(spec.operation, operation);
        assert!(std::ptr::fn_addr_eq(spec.dispatch, dispatch));
    }
}

#[test]
fn aegp_roundtrip_app_dispatch_preserves_selection_and_task_lifecycle() {
    let root = temporary_directory("ui-aegp-roundtrip-dispatch");
    let plugin = root.join("provider.aex");
    fs::write(&plugin, b"fixture").unwrap();
    let mut app = HarnessApp::new(root.clone());
    app.selection = Some(Selection {
        path: plugin.clone(),
        sha256: "approved-hash".into(),
        size: 7,
        modified: Some(SystemTime::UNIX_EPOCH),
    });
    let (observed_sender, observed_receiver) = mpsc::channel();
    app.dispatch_aegp_roundtrip_with(AegpRoundtripAction::Seek, move |repository, path, hash| {
        observed_sender
            .send((
                repository.to_path_buf(),
                path.to_path_buf(),
                hash.to_owned(),
            ))
            .unwrap();
        Ok(serde_json::json!({"event_requested": "seek_roundtrip"}))
    });

    assert!(app.busy);
    assert_eq!(app.status, AegpRoundtripAction::Seek.status());
    let observed = observed_receiver
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    assert_eq!(observed, (root.clone(), plugin, "approved-hash".into()));
    let result = app
        .receiver
        .as_ref()
        .unwrap()
        .recv_timeout(Duration::from_secs(2))
        .unwrap();
    assert!(result.success);
    assert_eq!(
        result.operation.as_deref(),
        Some(AegpRoundtripAction::Seek.spec().operation)
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&result.body).unwrap()["event_requested"],
        "seek_roundtrip"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn input_image_path_uses_one_state_transition_for_picker_and_drop() {
    let root = temporary_directory("ui-dropped-input");
    let valid = root.join("frame.PNG");
    let invalid = root.join("notes.txt");
    image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 20, 30, 255]))
        .save(&valid)
        .unwrap();
    fs::write(&invalid, b"not an image").unwrap();
    assert!(is_supported_input_image(&valid));
    assert!(!is_supported_input_image(&invalid));
    assert!(!is_supported_input_image(&root.join("missing.png")));
    let path_drop = egui::DroppedFile {
        path: Some(valid.clone()),
        ..Default::default()
    };
    let memory_drop = egui::DroppedFile {
        name: "clipboard.png".into(),
        bytes: Some(std::sync::Arc::from(&b"payload"[..])),
        ..Default::default()
    };
    assert_eq!(
        crate::shared_ui::single_supported_dropped_path(
            std::slice::from_ref(&path_drop),
            is_supported_input_image,
        ),
        Some(valid.clone())
    );
    assert!(
        crate::shared_ui::single_supported_dropped_path(
            std::slice::from_ref(&memory_drop),
            is_supported_input_image,
        )
        .is_none()
    );
    assert!(
        crate::shared_ui::single_supported_dropped_path(
            &[path_drop, memory_drop],
            is_supported_input_image,
        )
        .is_none()
    );

    let ctx = egui::Context::default();
    let mut app = HarnessApp::new(root.clone());
    app.output_image = Some(root.join("stale-output.png"));
    app.viewer_mode = 2;
    app.load_input_path(&ctx, valid.clone());
    assert_eq!(app.input_image.as_deref(), Some(valid.as_path()));
    assert_eq!(app.input_preview.as_ref().unwrap().size(), [3, 2]);
    assert!(app.output_image.is_none());
    assert_eq!(app.viewer_mode, 0);
    assert_eq!(app.status, "Input image loaded. Ready to render.");

    fs::remove_dir_all(root).unwrap();
}

#[test]
fn analysis_panel_uses_shared_bounded_state() {
    let mut state = crate::gui_state::AnalysisPaneState::default();
    state.set_width(0.0);
    assert_eq!(state.width, crate::gui_state::AnalysisPaneState::MIN_WIDTH);
    state.set_width(f32::MAX);
    assert_eq!(state.width, crate::gui_state::AnalysisPaneState::MAX_WIDTH);
    state.set_width(540.0 + 8.0);
    assert_eq!(state.width, 548.0);
}

#[test]
fn render_success_requires_a_displayable_output_image() {
    let root = std::env::temp_dir().join(format!(
        "aexcompat-ui-output-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    let valid = root.join("valid.png");
    image::RgbaImage::from_pixel(2, 3, image::Rgba([1, 2, 3, 255]))
        .save(&valid)
        .unwrap();
    let prepared = prepare_render_preview(true, Some("render_image"), Some(&valid))
        .expect("valid PNG must complete the UI render boundary")
        .expect("image render must publish a preview");
    assert_eq!(prepared.0, valid);
    assert_eq!(prepared.1.size, [2, 3]);

    let missing = root.join("missing.png");
    assert!(
        prepare_render_preview(true, Some("render_image"), Some(&missing))
            .unwrap_err()
            .contains("not displayable")
    );
    assert!(
        prepare_render_preview(true, Some("render_image"), None)
            .unwrap_err()
            .contains("without an output image")
    );
    assert!(
        prepare_render_preview(false, Some("render_image"), Some(&missing))
            .unwrap()
            .is_none(),
        "a native failure must retain its original report"
    );
    assert!(
        prepare_render_preview(true, Some("render_audio"), Some(&missing))
            .unwrap()
            .is_none(),
        "non-image outputs must not be decoded as previews"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn ui_output_failure_preserves_native_result_and_surfaces_details() {
    let report = report_ui_output_failure(
        r#"{"passed":true,"worker_diagnostics":{"stage":"render"}}"#,
        "native render output is not displayable",
    );
    let value: serde_json::Value = serde_json::from_str(&report).unwrap();
    assert_eq!(value["native_passed"], true);
    assert_eq!(value["passed"], false);
    assert_eq!(value["worker_diagnostics"]["stage"], "render");
    assert_eq!(value["ui_output"]["displayable"], false);
    assert_eq!(
        native_failure_status(Some("render_image"), &report),
        "AEX output could not be loaded."
    );
    assert_eq!(
        visible_report_summary(&report).as_deref(),
        Some("native render output is not displayable")
    );

    let missing_worker = serde_json::json!({
        "passed": false,
        "error": "session open failed: local worker binary is missing or unreadable"
    });
    let missing_worker = missing_worker.to_string();
    assert_eq!(
        native_failure_status(Some("render_image"), &missing_worker),
        "Required render worker is missing or unreadable."
    );
    assert!(
        visible_report_summary(&missing_worker)
            .unwrap()
            .contains("local worker binary is missing")
    );
}

#[test]
fn render_worker_preflight_and_disconnected_tasks_are_explicit() {
    let repository = Path::new("C:/aexcompat");
    assert_eq!(
        crate::worker_backend::required_render_worker_path(repository, false),
        repository.join("target/minihost-build/aex_worker.exe")
    );
    assert_eq!(
        crate::worker_backend::required_render_worker_path(repository, true),
        repository.join("target/minihost-build/aex_worker.exe")
    );

    let (sender, receiver) = mpsc::channel();
    drop(sender);
    let result = receive_task_result(&receiver).expect("disconnect must become a UI result");
    assert!(!result.success);
    assert!(
        visible_report_summary(&result.body)
            .unwrap()
            .contains("ended without returning a result")
    );
}

#[test]
fn poll_connects_native_image_result_to_ui_preview_and_failure_state() {
    let root = std::env::temp_dir().join(format!(
        "aexcompat-ui-poll-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    let output = root.join("output.png");
    image::RgbaImage::from_pixel(4, 5, image::Rgba([9, 8, 7, 255]))
        .save(&output)
        .unwrap();
    let mut app = HarnessApp::new(root.clone());
    let (sender, receiver) = mpsc::channel();
    sender
        .send(TaskResult {
            success: true,
            body: serde_json::json!({ "passed": true }).to_string(),
            output: Some(output.clone()),
            preview_image: None,
            identity: None,
            operation: Some("render_image".into()),
            diagnostic_eligible: false,
        })
        .unwrap();
    app.receiver = Some(receiver);
    app.busy = true;
    app.rendering = true;
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    app.poll(&ctx);
    let _ = ctx.end_pass();
    assert_eq!(app.output_image.as_deref(), Some(output.as_path()));
    assert_eq!(app.preview.as_ref().unwrap().size(), [4, 5]);
    assert_eq!(app.viewer_mode, 1);
    assert_eq!(app.status, "AEX output ready.");
    assert!(!app.busy);
    assert!(!app.rendering);

    let (sender, receiver) = mpsc::channel();
    sender
        .send(TaskResult {
            success: false,
            body: serde_json::json!({
                "passed": false,
                "error": "session open failed: local worker binary is missing or unreadable"
            })
            .to_string(),
            output: None,
            preview_image: None,
            identity: None,
            operation: Some("render_image".into()),
            diagnostic_eligible: false,
        })
        .unwrap();
    app.receiver = Some(receiver);
    app.busy = true;
    app.rendering = true;
    ctx.begin_pass(Default::default());
    app.poll(&ctx);
    let _ = ctx.end_pass();
    assert!(app.output_image.is_none());
    assert!(app.preview.is_none());
    assert_eq!(
        app.status,
        "Required render worker is missing or unreadable."
    );
    assert!(
        visible_report_summary(&app.report)
            .unwrap()
            .contains("local worker binary is missing")
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn auto_update_render_completion_preserves_compare_view() {
    let root = std::env::temp_dir().join(format!(
        "aexcompat-ui-compare-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    let output = root.join("output.png");
    image::RgbaImage::from_pixel(4, 5, image::Rgba([9, 8, 7, 255]))
        .save(&output)
        .unwrap();
    let ctx = egui::Context::default();
    let mut app = HarnessApp::new(root.clone());
    app.input_preview = Some(ctx.load_texture(
        "compare-input",
        egui::ColorImage::new([4, 5], vec![egui::Color32::BLACK; 20]),
        egui::TextureOptions::LINEAR,
    ));
    app.viewer_mode = 2;
    let (sender, receiver) = mpsc::channel();
    sender
        .send(TaskResult {
            success: true,
            body: serde_json::json!({ "passed": true }).to_string(),
            output: Some(output),
            preview_image: None,
            identity: None,
            operation: Some("render_image".into()),
            diagnostic_eligible: false,
        })
        .unwrap();
    app.receiver = Some(receiver);
    app.busy = true;
    app.rendering = true;
    ctx.begin_pass(Default::default());
    app.poll(&ctx);
    let _ = ctx.end_pass();
    assert!(app.preview.is_some());
    assert_eq!(app.viewer_mode, 2);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn closing_aex_clears_plugin_authority_and_output_but_keeps_input() {
    let root = std::env::temp_dir().join(format!(
        "aexcompat-ui-close-aex-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    let ctx = egui::Context::default();
    let mut app = HarnessApp::new(root.clone());
    app.selection = Some(Selection {
        path: root.join("effect.aex"),
        size: 123,
        sha256: "ABC".into(),
        modified: None,
    });
    app.session_approved = true;
    app.input_image = Some(root.join("input.png"));
    app.output_image = Some(root.join("output.png"));
    app.preview = Some(ctx.load_texture(
        "close-output",
        egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]),
        egui::TextureOptions::LINEAR,
    ));
    app.viewer_mode = 2;
    app.pending_live_render = true;
    app.render_after_parameter_change = true;

    app.close_selected_aex();

    assert!(app.selection.is_none());
    assert!(!app.session_approved);
    assert!(app.parameters.is_empty());
    assert!(app.smart_render_capability.is_none());
    assert!(app.output_image.is_none());
    assert!(app.preview.is_none());
    assert_eq!(app.viewer_mode, 0);
    assert!(!app.pending_live_render);
    assert!(!app.render_after_parameter_change);
    assert_eq!(
        app.input_image.as_deref(),
        Some(root.join("input.png").as_path())
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn individual_reset_queues_the_same_supervised_or_live_transition_as_an_edit() {
    let mut app = HarnessApp::new(std::env::temp_dir());
    let now = Instant::now();

    app.queue_parameter_transition(7, true, now);
    assert_eq!(app.pending_parameter_slot, Some(7));
    assert!(!app.pending_live_render);
    assert_eq!(
        app.live_render_due,
        Some(now + super::app::LIVE_RENDER_DEBOUNCE)
    );

    app.pending_parameter_slot = None;
    app.live_render_due = None;
    app.live_render = true;
    app.queue_parameter_transition(8, false, now);
    assert_eq!(app.pending_parameter_slot, None);
    assert!(app.pending_live_render);
    assert_eq!(
        app.live_render_due,
        Some(now + super::app::LIVE_RENDER_DEBOUNCE)
    );
}

#[test]
fn reset_all_preserves_runtime_ui_state_and_queues_live_render_only_on_change() {
    let mut app = HarnessApp::new(std::env::temp_dir());
    let mut default = parameter(1, "integer");
    default.value = 10.0;
    let mut current = default.clone();
    current.value = 40.0;
    current.enabled = false;
    current.visible = false;
    current.supervised = true;
    current.minimum = -100.0;
    current.maximum = 500.0;
    app.parameter_defaults = vec![default];
    app.parameters = vec![current];
    app.live_render = true;
    let now = Instant::now();

    assert!(app.reset_all_parameters(now));
    assert_eq!(app.parameters[0].value, 10.0);
    assert!(!app.parameters[0].enabled);
    assert!(!app.parameters[0].visible);
    assert!(app.parameters[0].supervised);
    assert_eq!(
        (app.parameters[0].minimum, app.parameters[0].maximum),
        (-100.0, 500.0)
    );
    assert!(app.pending_live_render);
    assert_eq!(
        app.live_render_due,
        Some(now + super::app::LIVE_RENDER_DEBOUNCE)
    );

    app.pending_live_render = false;
    app.live_render_due = None;
    assert!(!app.reset_all_parameters(now));
    assert!(!app.pending_live_render);
    assert_eq!(app.live_render_due, None);
}

#[test]
fn poll_loads_in_memory_preview_without_output_png() {
    let mut app = HarnessApp::new(std::env::temp_dir());
    let (sender, receiver) = mpsc::channel();
    let image = egui::ColorImage::new([6, 4], vec![egui::Color32::from_rgb(12, 34, 56); 24]);
    sender
        .send(TaskResult {
            success: true,
            body: serde_json::json!({
                "passed": true,
                "output_transport": "in_memory_rgba8_preview"
            })
            .to_string(),
            output: None,
            preview_image: Some(image),
            identity: None,
            operation: Some("render_image".into()),
            diagnostic_eligible: false,
        })
        .unwrap();
    app.receiver = Some(receiver);
    app.busy = true;
    app.rendering = true;
    let ctx = egui::Context::default();
    ctx.begin_pass(Default::default());
    app.poll(&ctx);
    let _ = ctx.end_pass();
    assert!(app.output_image.is_none());
    assert_eq!(app.preview.as_ref().unwrap().size(), [6, 4]);
    assert_eq!(app.status, "AEX output ready.");
    assert!(!app.busy);
    assert!(!app.rendering);
}

#[test]
fn render_input_changes_invalidate_the_previous_ui_output() {
    let root = std::env::temp_dir().join(format!(
        "aexcompat-ui-invalidate-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    let mut app = HarnessApp::new(root.clone());
    let ctx = egui::Context::default();
    app.output_image = Some(root.join("old.png"));
    app.pixel_comparison = Some(Err("old comparison".into()));
    app.viewer_mode = 2;
    app.preview = Some(ctx.load_texture(
        "old-output",
        egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]),
        egui::TextureOptions::LINEAR,
    ));
    app.invalidate_render_output();
    assert!(app.output_image.is_none());
    assert!(app.preview.is_none());
    assert!(app.pixel_comparison.is_none());
    assert_eq!(app.viewer_mode, 0);

    app.output_image = Some(root.join("old-again.png"));
    app.preview = Some(ctx.load_texture(
        "old-output-again",
        egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]),
        egui::TextureOptions::LINEAR,
    ));
    app.viewer_mode = 2;
    app.clear_render_output();
    assert!(app.output_image.is_none());
    assert!(app.preview.is_none());
    assert_eq!(
        app.viewer_mode, 2,
        "Auto Update invalidation must preserve the selected compare view"
    );

    let before = app.current_render_input_fingerprint();
    app.frame += 1;
    assert_ne!(app.current_render_input_fingerprint(), before);
    app.apply_custom_ui_click_to_render = true;
    let before_click_edit = app.current_render_input_fingerprint();
    app.custom_ui_click_point[0] += 1;
    assert_ne!(app.current_render_input_fingerprint(), before_click_edit);
    let before_color_edit = app.current_render_input_fingerprint();
    app.custom_ui_click_color[2] = 0.5;
    assert_ne!(app.current_render_input_fingerprint(), before_color_edit);
    let before_negotiate_edit = app.current_render_input_fingerprint();
    app.negotiate_output = !app.negotiate_output;
    assert_ne!(
        app.current_render_input_fingerprint(),
        before_negotiate_edit
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn cli_inspection_paths_are_absolute_and_deverbatim() {
    let relative = Path::new("Cargo.toml");
    let canonical = canonical_deverbatim(relative).unwrap();
    assert!(canonical.is_absolute());
    assert!(!canonical.as_os_str().to_string_lossy().starts_with(r"\\?\"));
    let roots = inspect_dependency_roots(relative, &[]).unwrap();
    assert_eq!(roots, vec![canonical.parent().unwrap().to_path_buf()]);
}

#[test]
fn inspected_defaults_are_normalized_before_ui_or_cli_rendering() {
    let parameter = aexcompat_broker::image_render::InteractiveParameter {
        slot: 5,
        name: "Brightness Gain".to_owned(),
        kind: "float".to_owned(),
        minimum: 1.0,
        maximum: 100.0,
        value: 0.1,
        choices: Vec::new(),
        use_declared_default: false,
        color_float: None,
        color: [0; 4],
        components: [0.0; 3],
        component_count: 0,
        layer_path: None,
        enabled: true,
        visible: true,
        supervised: false,
        debug_summary: None,
        custom_ui_events: 0,
        control_size: [0; 2],
    };
    let arbitrary = aexcompat_broker::image_render::InteractiveParameter {
        slot: 14,
        name: "Ramp".to_owned(),
        kind: "arbitrary_data".to_owned(),
        debug_summary: None,
        ..parameter.clone()
    };
    let descriptor = |slot, kind: &str| aexcompat_broker::image_render::InteractiveParameter {
        slot,
        name: kind.to_owned(),
        kind: kind.to_owned(),
        minimum: 0.0,
        maximum: 0.0,
        value: 0.0,
        ..parameter.clone()
    };
    let radial_blur_parameters = [
        parameter.clone(),
        arbitrary,
        descriptor(3, "group_start"),
        descriptor(8, "group_end"),
        descriptor(26, "layer"),
    ];
    let normalized = normalize_inspected_ui_parameters(&radial_blur_parameters);
    assert_eq!(normalized[0].value, 0.1);
    assert!(normalized[0].use_declared_default);
    assert_eq!(normalized.len(), 5, "UI keeps every discovered descriptor");
    assert_eq!(normalized[1].kind, "arbitrary_data");
    let defaults = normalized.clone();
    let sendable = parameters_for_native_action(&normalized, &defaults);
    assert_eq!(
        sendable.len(),
        1,
        "render omits unsendable defaults and display-only descriptors"
    );
    assert!(
        aexcompat_broker::image_render::encode_interactive_payload(&sendable).is_ok(),
        "normalized discovery defaults must be renderable"
    );
    assert!(
        aexcompat_broker::image_render::encode_interactive_payload(&[parameter]).is_err(),
        "an explicit out-of-range edit remains fail-closed"
    );
    let mut displayed = normalized.clone();
    displayed[1].debug_summary = Some(String::new());
    assert_eq!(
        parameters_for_native_action(&displayed, &defaults).len(),
        1,
        "opening an empty arbitrary editor does not make it sendable"
    );
    displayed[1].debug_summary = Some("edited ramp".to_owned());
    assert_eq!(
        parameters_for_native_action(&displayed, &defaults).len(),
        2,
        "an explicit printable arbitrary edit is retained"
    );
}

#[test]
fn parameter_signature_ignores_values_but_pins_structure() {
    let parameter = |slot: u32, kind: &str, value: f64| {
        serde_json::from_value::<aexcompat_broker::image_render::InteractiveParameter>(
            serde_json::json!({
                "slot": slot, "name": "amount", "kind": kind,
                "minimum": 0.0, "maximum": 100.0, "value": value,
                "choices": [], "color": [0, 0, 0, 0],
                "components": [0.0, 0.0, 0.0], "component_count": 0,
                "layer_path": null, "enabled": true, "visible": true,
                "supervised": false,
            }),
        )
        .expect("parameter fixture")
    };
    // A value change is a per-frame update, never a session reopen.
    assert_eq!(
        parameter_structure_signature(&[parameter(1, "float", 1.0)]),
        parameter_structure_signature(&[parameter(1, "float", 99.0)]),
    );
    // Structure changes must produce a different key.
    assert_ne!(
        parameter_structure_signature(&[parameter(1, "float", 1.0)]),
        parameter_structure_signature(&[parameter(2, "float", 1.0)]),
    );
    assert_ne!(
        parameter_structure_signature(&[parameter(1, "float", 1.0)]),
        parameter_structure_signature(&[parameter(1, "integer", 1.0)]),
    );
}

#[test]
fn resident_session_selection_rejects_unknown_or_unsupported_capabilities() {
    let smart = InspectedRenderCapability {
        smart_render_advertised: true,
        out_flags2: 1 << 10,
    };
    let auto = selected_interactive_session_selection(smart, true, false)
        .expect("advertised SmartFX selects SmartFX");
    assert_eq!(auto.path.report_name(), "smartfx");
    assert_eq!(auto.source.report_name(), "advertised_smart");
    let manual = selected_interactive_session_selection(smart, true, true)
        .expect("a valid manual SmartFX choice is retained as manual");
    assert_eq!(manual.source.report_name(), "manual_smart");
    let key = |selection| LiveSessionKey {
        input_content_sha256: [0; 32],
        plugin_sha256: "a".repeat(64),
        dependency_identities: vec![],
        dependency_search_dirs: vec![],
        parameter_signature: "[]".into(),
        selection,
        width: 16,
        height: 16,
        pixel_format: aexcompat_broker::image_render::RenderPixelFormat::Argb8,
        gpu_backend: aexcompat_broker::image_render::RenderGpuBackend::Auto,
        auto_opencl: false,
        time_step: 1,
        total_time: 1,
        time_scale: 1,
    };
    // The only difference is the typed provenance. This must change the
    // resident key so `render_live_request` closes and reopens instead of
    // reporting a new source from a stale session.
    assert!(key(auto) != key(manual));
    let mut rooted = key(auto);
    rooted.dependency_search_dirs = vec![PathBuf::from(r"C:\runtime")];
    assert!(
        key(auto) != rooted,
        "a runtime-root change must reopen the resident worker"
    );
    assert!(selected_interactive_session_selection(smart, false, true).is_err());

    let classic = InspectedRenderCapability {
        smart_render_advertised: false,
        out_flags2: 0,
    };
    assert_eq!(
        selected_interactive_session_selection(classic, false, false)
            .expect("advertised classic selects classic")
            .source
            .report_name(),
        "advertised_classic"
    );
    assert_eq!(
        selected_interactive_session_selection(classic, false, true)
            .expect("an explicit same-path Classic selection is retained")
            .source
            .report_name(),
        "manual_classic"
    );
    assert!(selected_interactive_session_selection(classic, true, true).is_err());
}

#[test]
fn inspection_capability_rejects_missing_malformed_and_contradictory_facts() {
    for report in [
        serde_json::json!({}),
        serde_json::json!({"worker_diagnostics":{"advertised_out_flags2":"1024","smart_render_advertised":true}}),
        serde_json::json!({"worker_diagnostics":{"advertised_out_flags2":0,"smart_render_advertised":true}}),
    ] {
        assert!(inspected_render_capability(&report).is_err(), "{report}");
    }
}

#[test]
fn parameter_inspection_state_distinguishes_zero_filtering_and_failure_inputs() {
    let parameter = |visible: bool| {
        serde_json::from_value::<aexcompat_broker::image_render::InteractiveParameter>(
            serde_json::json!({
                "slot": 1, "name": "Amount", "kind": "float",
                "minimum": 0.0, "maximum": 100.0, "value": 25.0,
                "choices": [], "color": [0, 0, 0, 0],
                "components": [0.0, 0.0, 0.0], "component_count": 0,
                "layer_path": null, "enabled": true, "visible": visible,
                "supervised": false,
            }),
        )
        .unwrap()
    };
    let report = |raw_count: usize| {
        serde_json::json!({
            "worker_diagnostics": {
                "parameter_metadata": (0..raw_count)
                    .map(|index| serde_json::json!({"index": index + 1}))
                    .collect::<Vec<_>>()
            }
        })
    };

    assert_eq!(
        parameter_inspection_state(&report(0), &[]).unwrap(),
        ParameterInspectionState::ZeroParameters
    );
    assert_eq!(
        parameter_inspection_state(&report(1), &[]).unwrap(),
        ParameterInspectionState::UnsupportedParameters
    );
    assert_eq!(
        parameter_inspection_state(&report(1), &[parameter(false)]).unwrap(),
        ParameterInspectionState::HiddenParameters
    );
    assert_eq!(
        parameter_inspection_state(&report(1), &[parameter(true)]).unwrap(),
        ParameterInspectionState::Ready
    );
    assert!(parameter_inspection_state(&serde_json::json!({}), &[]).is_err());
    assert!(parameter_inspection_state(&report(0), &[parameter(true)]).is_err());

    assert_eq!(
        parameter_inspection_message(ParameterInspectionState::ZeroParameters),
        Some((
            "This effect intentionally declared no parameters.",
            "このエフェクトはパラメーターを定義していません。"
        ))
    );
    assert_eq!(
        parameter_inspection_message(ParameterInspectionState::UnsupportedParameters),
        Some((
            "This effect declared parameters, but none use supported control types.",
            "パラメーターはありますが、対応しているコントロール形式がありません。"
        ))
    );
    assert_eq!(
        parameter_inspection_message(ParameterInspectionState::HiddenParameters),
        Some((
            "This effect declared controls, but all are hidden by the plug-in.",
            "コントロールはありますが、プラグインによってすべて非表示です。"
        ))
    );
    assert_eq!(
        parameter_inspection_message(ParameterInspectionState::Failed),
        Some((
            "Effect Controls inspection failed. See the diagnostic report below.",
            "エフェクトコントロールの検査に失敗しました。下の診断レポートを確認してください。"
        ))
    );
    assert_eq!(
        parameter_inspection_message(ParameterInspectionState::Ready),
        None
    );
    assert_eq!(
        parameter_inspection_status(
            ParameterInspectionState::HiddenParameters,
            &[parameter(false)],
            false
        ),
        "Effect Controls inspected: all declared controls are hidden. Render path: Classic."
    );
    assert_eq!(
        parameter_inspection_status(
            ParameterInspectionState::Ready,
            &[parameter(false), parameter(true)],
            true
        ),
        "Effect Controls ready: 1 visible parameter(s). Render path: SmartFX."
    );
}

#[test]
fn render_action_requires_current_successful_inspection() {
    assert!(render_action_enabled(false, true, true, true, false, true));
    assert!(!render_action_enabled(
        false, true, true, true, false, false
    ));
    assert!(!render_action_enabled(
        false, true, true, false, false, true
    ));
    assert!(!render_action_enabled(false, true, true, true, true, true));
    assert!(!render_action_enabled(true, true, true, true, false, true));
    assert!(!render_action_enabled(
        false, false, true, true, false, true
    ));
    assert!(!render_action_enabled(
        false, true, false, true, false, true
    ));
}

#[test]
fn selection_failure_keeps_the_open_time_snapshot() {
    let selection = selected_interactive_session_selection(
        InspectedRenderCapability {
            smart_render_advertised: true,
            out_flags2: 1 << 10,
        },
        true,
        true,
    )
    .expect("same-path manual SmartFX selection");
    let report: serde_json::Value = serde_json::from_str(&interactive_selection_failure(
        selection,
        "session invalidated; fallback failed".into(),
    ))
    .expect("structured failure report");
    assert_eq!(report["passed"], false);
    assert_eq!(report["render_path"], "smartfx");
    assert_eq!(report["smart_capability_source"], "manual_smart");
    assert_eq!(report["smart_capability_identity"], 1 << 10);
    assert_eq!(report["smart_capability_version"], 1);
}

fn temporary_directory(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "aexcompat-diagnostics-{name}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&path).unwrap();
    path
}

fn test_identity(byte: u8) -> DispatchIdentity {
    DispatchIdentity {
        sha256: format!("{byte:02x}").repeat(32),
        size: 123,
    }
}

fn persist_missing_suite_event(
    root: &Path,
    identity: &DispatchIdentity,
    nonce: &str,
    suites: serde_json::Value,
) {
    persist_diagnostic_with_nonce(
        root,
        identity,
        "render",
        false,
        "failed safely",
        &serde_json::json!({"classification":"failed", "missing_suites":suites}),
        nonce,
    )
    .unwrap();
}

#[test]
fn missing_suite_aggregate_prefers_sha_coverage_and_separates_case_and_version() {
    let root = temporary_directory("aggregate-bias");
    let first = test_identity(0x10);
    let second = test_identity(0x20);
    for nonce in ["a", "b", "c"] {
        persist_missing_suite_event(
            &root,
            &first,
            nonce,
            serde_json::json!([{"name":"Repeated Suite","version":1}]),
        );
    }
    persist_missing_suite_event(
        &root,
        &first,
        "d",
        serde_json::json!([
            {"name":"Covered Suite","version":1},
            {"name":"covered suite","version":1},
            {"name":"Covered Suite","version":2}
        ]),
    );
    persist_missing_suite_event(
        &root,
        &second,
        "e",
        serde_json::json!([{"name":"Covered Suite","version":1}]),
    );
    let aggregate = aggregate_missing_suites(&root);
    assert_eq!(aggregate.top[0].name, "Covered Suite");
    assert_eq!(
        (aggregate.top[0].sha_count, aggregate.top[0].event_count),
        (2, 2)
    );
    assert!(aggregate.top.iter().any(|gap| gap.name == "covered suite"));
    assert!(
        aggregate
            .top
            .iter()
            .any(|gap| gap.name == "Covered Suite" && gap.version == 2)
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn missing_suite_aggregate_skips_corrupt_oversize_and_sha_mismatch_without_private_fields() {
    let root = temporary_directory("aggregate-bounds");
    let identity = test_identity(0x30);
    persist_missing_suite_event(
        &root,
        &identity,
        "valid",
        serde_json::json!([{"name":"PF World Suite","version":2}]),
    );
    let directory = diagnostic_directory(&root, &identity.sha256).unwrap();
    fs::write(directory.join("corrupt.local.json"), b"not-json").unwrap();
    fs::File::create(directory.join("oversize.local.json"))
        .unwrap()
        .set_len(MAX_DIAGNOSTIC_FILE_BYTES + 1)
        .unwrap();
    let mismatch = fs::read(directory.join("valid.local.json")).unwrap();
    let mut mismatch: serde_json::Value = serde_json::from_slice(&mismatch).unwrap();
    mismatch["identity"]["sha256"] = serde_json::json!("ff".repeat(32));
    fs::write(
        directory.join("mismatch.local.json"),
        serde_json::to_vec(&mismatch).unwrap(),
    )
    .unwrap();
    let aggregate = aggregate_missing_suites(&root);
    assert_eq!(aggregate.valid_failure_event_count, 1);
    assert!(aggregate.skipped_count >= 3);
    let debug = format!("{aggregate:?}");
    assert!(!debug.contains(&identity.sha256));
    assert!(!debug.contains("local.json"));
    assert!(!debug.contains("failed safely"));
    fs::remove_dir_all(root).unwrap();
}

#[cfg(windows)]
#[test]
fn missing_suite_aggregate_rejects_reparse_sha_directories() {
    use std::os::windows::fs::symlink_dir;
    let root = temporary_directory("aggregate-reparse");
    let target = temporary_directory("aggregate-reparse-target");
    let diagnostics = root.join("target/harness-diagnostics");
    fs::create_dir_all(&diagnostics).unwrap();
    let link = diagnostics.join("ab".repeat(32));
    if symlink_dir(&target, &link).is_ok() {
        let aggregate = aggregate_missing_suites(&root);
        assert_eq!(aggregate.scanned_sha_count, 0);
        assert_eq!(aggregate.skipped_count, 1);
    }
    fs::remove_dir_all(root).unwrap();
    fs::remove_dir_all(target).unwrap();
}

#[test]
fn adjacent_import_resolution_tracks_normal_delay_missing_present_and_system() {
    let mut adjacent = std::collections::HashMap::new();
    adjacent.insert("present.dll".into(), PathBuf::from("present.dll"));
    let mut warnings = std::collections::BTreeMap::new();
    assert!(
        resolve_adjacent_import("present.dll", ImportKind::Normal, &adjacent, &mut warnings)
            .is_some()
    );
    assert!(
        resolve_adjacent_import("missing.dll", ImportKind::Normal, &adjacent, &mut warnings)
            .is_none()
    );
    assert!(
        resolve_adjacent_import("missing.dll", ImportKind::Delay, &adjacent, &mut warnings)
            .is_none()
    );
    resolve_adjacent_import("missing.dll", ImportKind::Normal, &adjacent, &mut warnings);
    resolve_adjacent_import(
        "api-ms-win-core-file-l1-1-0.dll",
        ImportKind::Delay,
        &adjacent,
        &mut warnings,
    );
    assert_eq!(warnings.len(), 2);
    assert!(warnings.contains_key(&("missing.dll".into(), ImportKind::Normal)));
    assert!(warnings.contains_key(&("missing.dll".into(), ImportKind::Delay)));
    resolve_adjacent_import(
        "C:\\private\\secret.dll",
        ImportKind::Normal,
        &adjacent,
        &mut warnings,
    );
    assert_eq!(warnings.len(), 2);
}

#[test]
fn preflight_warning_event_contains_only_basenames_and_kinds() {
    let root = temporary_directory("preflight-privacy");
    let identity = test_identity(0x42);
    persist_preflight_warnings(
        &root,
        &identity,
        &[PreflightImportWarning {
            basename: "helper.dll".into(),
            kind: ImportKind::Delay,
        }],
    )
    .unwrap();
    let directory = diagnostic_directory(&root, &identity.sha256).unwrap();
    let path = fs::read_dir(directory)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let value: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(value["success"], true);
    assert_eq!(
        value["diagnostics"]["preflight_warnings"][0],
        serde_json::json!({
            "basename":"helper.dll", "kind":"delay"
        })
    );
    let diagnostics = value["diagnostics"].to_string();
    assert!(!diagnostics.contains("path"));
    assert!(!diagnostics.contains("error"));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_dispatch_keeps_identity_when_selection_changes() {
    let mut app = HarnessApp::new(temporary_directory("identity-race"));
    app.selection = Some(Selection {
        path: PathBuf::from("first.aex"),
        size: 11,
        sha256: "11".repeat(32),
        modified: None,
    });
    app.spawn_native("race_test", || Ok(("ok".into(), None)));
    app.selection = Some(Selection {
        path: PathBuf::from("second.aex"),
        size: 22,
        sha256: "22".repeat(32),
        modified: None,
    });
    let result = app.receiver.take().unwrap().recv().unwrap();
    assert_eq!(
        result.identity,
        Some(DispatchIdentity {
            sha256: "11".repeat(32),
            size: 11
        })
    );
    assert_eq!(result.operation.as_deref(), Some("race_test"));
}

#[test]
fn diagnostic_dto_is_private_bounded_and_collision_safe() {
    let root = temporary_directory("privacy");
    let identity = test_identity(0x33);
    let secret = "C:\\Users\\private\\effect.aex RAW_STDERR image-pixels ";
    assert_eq!(diagnostic_summary(false, secret), "failed safely");
    let summary = secret.to_owned();
    let path = persist_diagnostic_with_nonce(
        &root,
        &identity,
        "render_image",
        false,
        &summary,
        &diagnostic_details(false, secret),
        "same",
    )
    .unwrap();
    assert!(
        persist_diagnostic_with_nonce(
            &root,
            &identity,
            "render_image",
            true,
            "new",
            &serde_json::json!({"classification":"completed"}),
            "same"
        )
        .is_err()
    );
    let bytes = fs::read(path).unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();
    assert!(!text.contains("Users"));
    assert!(!text.contains("RAW_STDERR"));
    assert!(!text.contains("image-pixels"));
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value["summary"], "redacted");
    let keys = value
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        keys,
        [
            "identity",
            "diagnostics",
            "operation",
            "schema",
            "success",
            "summary",
            "timestamp",
            "version"
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    );
    assert!(value["summary"].as_str().unwrap().len() <= MAX_DIAGNOSTIC_SUMMARY_BYTES);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn diagnostic_reader_ignores_corrupt_oversize_sha_mismatch_and_temp() {
    let root = temporary_directory("reader");
    let identity = test_identity(0x44);
    let directory = diagnostic_directory(&root, &identity.sha256).unwrap();
    fs::create_dir_all(&directory).unwrap();
    persist_diagnostic_with_nonce(
        &root,
        &identity,
        "valid",
        true,
        "valid summary",
        &serde_json::json!({"classification":"completed"}),
        "001",
    )
    .unwrap();
    fs::write(directory.join("002.local.json"), b"not-json").unwrap();
    fs::write(
        directory.join("003.local.json"),
        vec![b'x'; MAX_DIAGNOSTIC_FILE_BYTES as usize + 1],
    )
    .unwrap();
    let mismatch = serde_json::json!({"schema":DIAGNOSTIC_SCHEMA,"version":DIAGNOSTIC_VERSION,
        "identity":{"sha256":"55".repeat(32),"size":1},"summary":"wrong"});
    fs::write(
        directory.join("004.local.json"),
        serde_json::to_vec(&mismatch).unwrap(),
    )
    .unwrap();
    fs::write(directory.join("005.tmp"), b"ignored").unwrap();
    let history = load_diagnostic_history(&root, &identity.sha256);
    assert_eq!(
        history,
        DiagnosticHistory {
            count: 1,
            latest: Some("valid summary".into())
        }
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn diagnostic_details_preserve_bounded_compatibility_keys() {
    let body = concat!(
        r#"failed: diagnostics={"classification":"nonzero_exit","failure_stage":"render","exit_code":7,"missing_suites":[{"name":"PF World Suite","version":2}]}, report="#,
        r#"{"last_seh_selector":"RENDER","last_seh_error":512,"last_seh_exception_code":3221225477}"#,
    );
    let details = diagnostic_details(false, body);
    assert_eq!(details["classification"], "nonzero_exit");
    assert_eq!(details["failure_stage"], "render");
    assert_eq!(details["last_seh_selector"], "RENDER");
    assert_eq!(details["missing_suites"][0]["name"], "PF World Suite");
    assert_eq!(details["missing_suites"][0]["version"], 2);
    assert!(!details.to_string().contains("failed: diagnostics="));
}

fn temporary_aex(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "aexcompat-harness-{name}-{}-{}.{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        "aex"
    ))
}

fn temporary_png(name: &str) -> PathBuf {
    temporary_aex(name).with_extension("png")
}

fn parameter(slot: u32, kind: &str) -> aexcompat_broker::image_render::InteractiveParameter {
    aexcompat_broker::image_render::InteractiveParameter {
        slot,
        name: format!("Parameter {slot}"),
        kind: kind.into(),
        minimum: 0.0,
        maximum: 1.0,
        value: 0.0,
        choices: Vec::new(),
        use_declared_default: false,
        color_float: None,
        color: [255, 0, 0, 0],
        components: [0.0; 3],
        component_count: 0,
        layer_path: None,
        enabled: true,
        visible: true,
        supervised: kind == "button",
        debug_summary: None,
        custom_ui_events: 0,
        control_size: [0, 0],
    }
}

#[test]
fn layer_cli_assignments_are_multi_slot_and_fail_closed() {
    let assignments = ["2", "map.png", "9", "background.png"].map(std::ffi::OsString::from);
    let mut parameters = vec![
        parameter(1, "float"),
        parameter(2, "layer"),
        parameter(9, "layer"),
    ];
    assign_layer_paths(&mut parameters, &assignments).unwrap();
    assert_eq!(
        parameters[1].layer_path.as_deref(),
        Some(Path::new("map.png"))
    );
    assert_eq!(
        parameters[2].layer_path.as_deref(),
        Some(Path::new("background.png"))
    );

    let duplicate = ["2", "a.png", "2", "b.png"].map(std::ffi::OsString::from);
    let mut rejected = vec![parameter(2, "layer")];
    assert!(
        assign_layer_paths(&mut rejected, &duplicate)
            .unwrap_err()
            .contains("more than once")
    );
    assert!(rejected[0].layer_path.is_none());
    let wrong_type = ["1", "a.png"].map(std::ffi::OsString::from);
    assert!(
        assign_layer_paths(&mut parameters, &wrong_type)
            .unwrap_err()
            .contains("not a Layer input")
    );
    let unknown = ["77", "a.png"].map(std::ffi::OsString::from);
    assert!(
        assign_layer_paths(&mut parameters, &unknown)
            .unwrap_err()
            .contains("no parameter")
    );
}

#[test]
fn memory_fill_keeps_render_defaults_and_assignments_identical() {
    let originals = vec![parameter(1, "integer"), parameter(2, "color")];
    let plain = serde_json::json!({"schema_version":1,"assignments":[{"slot":1,"value":1.0}]});
    let mut expected = originals.clone();
    apply_typed_render_assignments(&mut expected, &plain, None).unwrap();
    for pattern in ["00000000", "3f3f3f3f"] {
        let mut document = plain.clone();
        document["diagnostics"] = serde_json::json!({"memory_fill":{
            "pattern_hex":pattern,"parameter_unused_storage":true}});
        assert!(
            aexcompat_broker::memory_fill::parse_request(&serde_json::to_vec(&document).unwrap())
                .unwrap()
                .is_some()
        );
        let mut actual = originals.clone();
        apply_typed_render_assignments(&mut actual, &document, None).unwrap();
        assert_eq!(
            serde_json::to_value(&actual).unwrap(),
            serde_json::to_value(&expected).unwrap()
        );
        // Other assignment consumers must not silently accept render diagnostics.
        assert!(apply_typed_assignments(&mut actual, &document, None).is_err());
    }
}

#[test]
fn typed_large_parameter_boundaries_and_sparse_defaults() {
    use aexcompat_broker::{image_render::encode_interactive_payload, parameter_limits::*};
    for count in [1025, 1623, MAX_PARAMETERS] {
        let original = (1..=count)
            .map(|slot| parameter(slot, "integer"))
            .collect::<Vec<_>>();
        let mut all = original.clone();
        let assignments = (1..=count)
            .map(|slot| serde_json::json!({"slot":slot,"value":1}))
            .collect::<Vec<_>>();
        apply_typed_render_assignments(
            &mut all,
            &serde_json::json!({"schema_version":1,"assignments":assignments}),
            None,
        )
        .unwrap();
        assert_eq!(all.len(), count as usize);
        let payload = encode_interactive_payload(&all).unwrap();
        assert!(payload.len() > 16384);
        assert!(payload.ends_with(&format!("param_{count}@{count}:i32=1")));
        let mut sparse = original;
        apply_typed_render_assignments(
            &mut sparse,
            &serde_json::json!({"schema_version":1,"assignments":[{"slot":count,"value":1}]}),
            None,
        )
        .unwrap();
        assert_eq!(sparse.len(), 1);
        assert_eq!(sparse[0].slot, count);
    }
    let mut too_many = (1..=MAX_PARAMETERS + 1)
        .map(|slot| parameter(slot, "integer"))
        .collect::<Vec<_>>();
    let assignments = (1..=MAX_PARAMETERS + 1)
        .map(|slot| serde_json::json!({"slot":slot,"value":1}))
        .collect::<Vec<_>>();
    assert!(
        apply_typed_render_assignments(
            &mut too_many,
            &serde_json::json!({"schema_version":1,"assignments":assignments}),
            None
        )
        .unwrap_err()
        .contains("4096")
    );
    assert!(
        encode_interactive_payload(&[parameter(MAX_PARAMETERS + 1, "integer")])
            .unwrap_err()
            .to_string()
            .contains("range")
    );
    let mut arbitrary = (1..=129)
        .map(|slot| parameter(slot, "arbitrary_data"))
        .collect::<Vec<_>>();
    for p in &mut arbitrary {
        p.debug_summary = Some("x".repeat(4096));
    }
    assert!(
        encode_interactive_payload(&arbitrary)
            .unwrap_err()
            .to_string()
            .contains("1048576")
    );
    assert!(encode_interactive_payload(&arbitrary[..127]).unwrap().len() > 1024 * 1024 - 32768);
}

#[test]
fn typed_render_preserves_unassigned_defaults_without_weakening_edits() {
    let mut gain = parameter(5, "float");
    gain.minimum = 1.0;
    gain.maximum = 100.0;
    gain.value = 0.1f32 as f64;
    let ramp = parameter(14, "arbitrary_data");
    let mut printable_ramp = parameter(20, "arbitrary_data");
    printable_ramp.debug_summary = Some("debug summary is not persisted state".into());
    let originals = vec![gain, ramp, printable_ramp];
    let mut parameters = originals.clone();
    apply_typed_render_assignments(
        &mut parameters,
        &serde_json::json!({"schema_version":1,"assignments":[]}),
        None,
    )
    .unwrap();
    assert!(parameters.is_empty());
    assert_eq!(
        aexcompat_broker::image_render::encode_interactive_payload(&parameters).unwrap(),
        "v2|"
    );
    // The editable inventory still exposes every discovered value.
    let mut inventory = originals.clone();
    assert!(
        apply_typed_assignments(
            &mut inventory,
            &serde_json::json!({"schema_version":1,"assignments":[]}),
            None
        )
        .unwrap()
        .is_empty()
    );
    assert_eq!(
        serde_json::to_value(&inventory).unwrap(),
        serde_json::to_value(&originals).unwrap()
    );
    for value in [0.1f32 as f64, 101.0] {
        let mut parameters = originals.clone();
        assert_eq!(
            apply_typed_render_assignments(
                &mut parameters,
                &serde_json::json!({"schema_version":1,"assignments":[{"slot":5,"value":value}]}),
                None
            )
            .unwrap_err(),
            "parameter slot 5 value is out of range"
        );
        assert_eq!(
            serde_json::to_value(&parameters).unwrap(),
            serde_json::to_value(&originals).unwrap()
        );
    }
    let mut parameters = originals.clone();
    apply_typed_render_assignments(
        &mut parameters,
        &serde_json::json!({"schema_version":1,"assignments":[
            {"slot":5,"value":2.0},{"slot":14,"text":"edited ramp"}]}),
        None,
    )
    .unwrap();
    assert_eq!(parameters.len(), 2);
    assert!(!parameters[0].use_declared_default);
    assert_eq!(parameters[0].value, 2.0);
    assert_eq!(parameters[1].debug_summary.as_deref(), Some("edited ramp"));
    assert_eq!(
        aexcompat_broker::image_render::encode_interactive_payload(&parameters).unwrap(),
        "v5|param_5@5:f64=2;param_14@14:arbhex=6564697465642072616d70"
    );
    for text in [String::new(), "embedded\0nul".into(), "x".repeat(4097)] {
        let mut parameters = originals.clone();
        assert_eq!(
            apply_typed_render_assignments(
                &mut parameters,
                &serde_json::json!({"schema_version":1,"assignments":[
                {"slot":5,"value":2.0},{"slot":14,"text":text}]}),
                None
            )
            .unwrap_err(),
            "parameter slot 14 requires bounded text"
        );
        assert_eq!(
            serde_json::to_value(&parameters).unwrap(),
            serde_json::to_value(&originals).unwrap()
        );
    }
}

#[test]
fn typed_assignment_document_is_strict_typed_and_atomic() {
    let mut parameters = vec![
        parameter(1, "integer"),
        parameter(2, "color"),
        parameter(3, "point"),
        parameter(4, "layer"),
        parameter(5, "arbitrary_data"),
    ];
    parameters[0].maximum = 10.0;
    parameters[2].component_count = 2;
    let document = serde_json::json!({
        "schema_version": 1,
        "assignments": [
            {"slot": 1, "value": 7},
            {"slot": 2, "color": [255, 20, 40, 60]},
            {"slot": 3, "components": [320.0, 180.0]},
            {"slot": 4, "layer": "map.png"},
            {"slot": 5, "text": "value=7"}
        ]
    });
    apply_typed_assignments(&mut parameters, &document, None).unwrap();
    let default_timing = typed_request_timing(&document).unwrap();
    assert_eq!(default_timing.current_time, 0);
    assert_eq!(default_timing.time_scale, 1);
    assert_eq!(parameters[0].value, 7.0);
    assert_eq!(parameters[1].color, [255, 20, 40, 60]);
    assert_eq!(parameters[2].components[..2], [320.0, 180.0]);
    assert_eq!(
        parameters[3].layer_path.as_deref(),
        Some(Path::new("map.png"))
    );
    assert_eq!(parameters[4].debug_summary.as_deref(), Some("value=7"));
    let saved = typed_request_document(&parameters, 12, 60, 1, 600, None);
    let saved_timing = typed_request_timing(&saved).unwrap();
    assert_eq!(saved_timing.current_time, 12);
    assert_eq!(saved_timing.time_scale, 60);
    assert_eq!(saved_timing.total_time, 600);
    let mut roundtripped = vec![
        parameter(1, "integer"),
        parameter(2, "color"),
        parameter(3, "point"),
        parameter(4, "layer"),
        parameter(5, "arbitrary_data"),
    ];
    roundtripped[0].maximum = 10.0;
    roundtripped[2].component_count = 2;
    apply_typed_assignments(&mut roundtripped, &saved, None).unwrap();
    assert_eq!(
        serde_json::to_value(&roundtripped).unwrap(),
        serde_json::to_value(&parameters).unwrap()
    );

    let before = parameters.clone();
    for invalid in [
        serde_json::json!({"schema_version":1,"assignments":[
            {"slot":1,"value":3},{"slot":1,"value":4}
        ]}),
        serde_json::json!({"schema_version":1,"assignments":[
            {"slot":1,"value":3,"unknown":true}
        ]}),
        serde_json::json!({"schema_version":1,"assignments":[
            {"slot":2,"value":3}
        ]}),
        serde_json::json!({"schema_version":1,"assignments":[
            {"slot":1,"value":11}
        ]}),
        serde_json::json!({"schema_version":1,"assignments":[
            {"slot":5,"text":""}
        ]}),
    ] {
        assert!(apply_typed_assignments(&mut parameters, &invalid, None).is_err());
        assert_eq!(
            serde_json::to_value(&parameters).unwrap(),
            serde_json::to_value(&before).unwrap()
        );
    }

    let timed = serde_json::json!({
        "schema_version": 1,
        "timing": {"frame": 30, "fps": 24},
        "assignments": []
    });
    let timing = typed_request_timing(&timed).unwrap();
    assert_eq!(timing.current_time, 30);
    assert_eq!(timing.time_step, 1);
    assert_eq!(timing.total_time, 31);
    assert_eq!(timing.time_scale, 24);
    let duration_timing = typed_request_timing(&serde_json::json!({
        "timing":{"frame":30,"fps":24,"duration_frames":240}
    }))
    .unwrap();
    assert_eq!(duration_timing.total_time, 240);
    let fractional_timing = typed_request_timing(&serde_json::json!({
        "timing":{
            "frame":30,"time_scale":30000,"time_step":1001,"duration_frames":300
        }
    }))
    .unwrap();
    assert_eq!(fractional_timing.current_time, 30_030);
    assert_eq!(fractional_timing.time_step, 1_001);
    assert_eq!(fractional_timing.total_time, 300_300);
    assert_eq!(fractional_timing.time_scale, 30_000);
    for invalid_timing in [
        serde_json::json!({"timing":{"frame":-1,"fps":30}}),
        serde_json::json!({"timing":{"frame":1,"fps":0}}),
        serde_json::json!({"timing":{"frame":1,"fps":30,"extra":true}}),
        serde_json::json!({"timing":{"frame":30,"fps":30,"duration_frames":30}}),
        serde_json::json!({"timing":{"frame":1,"time_scale":30000}}),
        serde_json::json!({"timing":{"frame":1,"fps":30,"time_scale":30000,"time_step":1001}}),
        serde_json::json!({"timing":{"frame":10000000,"time_scale":1000000,"time_step":100000,"duration_frames":10000001}}),
    ] {
        assert!(typed_request_timing(&invalid_timing).is_err());
    }
}

#[test]
fn typed_dependencies_are_bundle_bound_and_identity_pinned() {
    let root = temporary_directory("typed-dependencies");
    let requests = root.join("requests");
    let artifacts = root.join("artifacts");
    fs::create_dir_all(&requests).unwrap();
    fs::create_dir_all(&artifacts).unwrap();
    let dependency = artifacts.join("helper.dll");
    fs::write(&dependency, b"dependency").unwrap();
    let digest = format!("{:x}", Sha256::digest(b"dependency"));
    let document = serde_json::json!({
        "dependencies": [{
            "path": "artifacts/helper.dll",
            "sha256": digest,
            "size_bytes": 10
        }]
    });
    let approved = typed_request_dependencies(&document, &requests.join("argb8.json")).unwrap();
    assert_eq!(approved.len(), 1);
    assert_eq!(approved[0].path, dependency.canonicalize().unwrap());
    assert_eq!(approved[0].expected_size, 10);

    let escaped = serde_json::json!({
        "dependencies": [{
            "path": "../outside.dll",
            "sha256": format!("{:064x}", 0),
            "size_bytes": 0
        }]
    });
    assert!(typed_request_dependencies(&escaped, &requests.join("argb8.json")).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn conformance_render_settings_are_supported_or_rejected_before_render() {
    let supported = serde_json::json!({
        "render_settings": {
            "premultiplication": "premultiplied",
            "color_management": {"enabled": false, "working_space": null},
            "linear_light": false,
            "renderer": "AEXCompat CPU"
        }
    });
    assert_eq!(
        typed_request_render_settings(&supported)
            .unwrap()
            .as_deref(),
        Some("v1|premultiplied|0|-|0|AEXCompat CPU")
    );
    for unsupported in [
        serde_json::json!({"render_settings": {"premultiplication":"straight","color_management":{"enabled":true,"working_space":null},"linear_light":false,"renderer":"AEXCompat CPU"}}),
        serde_json::json!({"render_settings": {"premultiplication":"straight","color_management":{"enabled":false,"working_space":null},"linear_light":true,"renderer":"AEXCompat CPU"}}),
        serde_json::json!({"render_settings": {"premultiplication":"straight","color_management":{"enabled":false,"working_space":null},"linear_light":false,"renderer":"GPU"}}),
    ] {
        assert!(typed_request_render_settings(&unsupported).is_err());
    }
}

#[test]
fn supervised_change_applies_dynamic_ui_flags_atomically() {
    let mut parameters = vec![parameter(1, "integer"), parameter(2, "float")];
    parameters[0].supervised = true;
    let report = serde_json::json!({
        "user_changed_param_requested": true,
        "user_changed_param_error": 0,
        "parameters": [
            {"index": 1, "ui_flags": 1 << 5},
            {"index": 2, "ui_flags": 1 << 9}
        ]
    });
    assert!(apply_dynamic_ui_report(&mut parameters, &report));
    assert!(!parameters[0].enabled);
    assert!(parameters[0].visible);
    assert!(parameters[1].enabled);
    assert!(!parameters[1].visible);

    let before = serde_json::to_value(&parameters).unwrap();
    let incomplete = serde_json::json!({
        "user_changed_param_requested": true,
        "user_changed_param_error": 0,
        "parameters": [{"index": 1, "ui_flags": 0}]
    });
    assert!(!apply_dynamic_ui_report(&mut parameters, &incomplete));
    assert_eq!(serde_json::to_value(&parameters).unwrap(), before);
}

fn poll_user_changed_task(
    parameters: Vec<aexcompat_broker::image_render::InteractiveParameter>,
    success: bool,
    report: serde_json::Value,
) -> HarnessApp {
    let mut app = HarnessApp::new(std::env::temp_dir());
    app.parameters = parameters;
    app.busy = true;
    app.task_kind = TaskKind::Generic;
    let (tx, rx) = mpsc::channel();
    tx.send(TaskResult {
        success,
        body: report.to_string(),
        output: None,
        preview_image: None,
        identity: None,
        operation: Some("user_changed_parameter".into()),
        diagnostic_eligible: false,
    })
    .unwrap();
    app.receiver = Some(rx);
    let context = egui::Context::default();
    app.poll(&context);
    app
}

#[test]
fn supervised_change_surfaces_unbalanced_suite_leases_and_still_applies_ui_flags() {
    let mut parameters = vec![parameter(1, "integer"), parameter(2, "float")];
    parameters[0].supervised = true;
    let report = serde_json::json!({
        "user_changed_param_requested": true,
        "user_changed_param_error": 0,
        "update_params_ui_error": 0,
        "suite_leases_balanced": false,
        "parameters": [
            {"index": 1, "ui_flags": 1 << 5},
            {"index": 2, "ui_flags": 1 << 9}
        ]
    });
    assert!(user_changed_suite_leases_unbalanced(&report));
    assert_eq!(update_params_ui_failure(&report), None);
    assert_eq!(
        user_changed_diagnostic_status(&report).as_deref(),
        Some("PF_Cmd_USER_CHANGED_PARAM reported unbalanced suite leases.")
    );

    let app = poll_user_changed_task(parameters, true, report);
    assert_eq!(
        app.status,
        "PF_Cmd_USER_CHANGED_PARAM reported unbalanced suite leases."
    );
    assert!(!app.parameters[0].enabled);
    assert!(app.parameters[0].visible);
    assert!(app.parameters[1].enabled);
    assert!(!app.parameters[1].visible);
}

#[test]
fn supervised_change_with_balanced_or_absent_suite_leases_keeps_clean_status() {
    for report in [
        serde_json::json!({
            "user_changed_param_requested": true,
            "user_changed_param_error": 0,
            "update_params_ui_error": 0,
            "suite_leases_balanced": true,
            "parameters": [
                {"index": 1, "ui_flags": 1 << 5},
                {"index": 2, "ui_flags": 0}
            ]
        }),
        serde_json::json!({
            "user_changed_param_requested": true,
            "user_changed_param_error": 0,
            "parameters": [
                {"index": 1, "ui_flags": 1 << 5},
                {"index": 2, "ui_flags": 0}
            ]
        }),
    ] {
        assert!(!user_changed_suite_leases_unbalanced(&report));
        assert_eq!(user_changed_diagnostic_status(&report), None);
        let mut parameters = vec![parameter(1, "integer"), parameter(2, "float")];
        parameters[0].supervised = true;
        let app = poll_user_changed_task(parameters, true, report);
        assert_eq!(app.status, "Completed");
        assert!(!app.parameters[0].enabled);
        assert!(app.parameters[1].enabled);
    }
}

#[test]
fn supervised_change_surfaces_both_update_params_ui_failure_and_unbalanced_suite_leases() {
    let mut parameters = vec![parameter(1, "integer"), parameter(2, "float")];
    parameters[0].supervised = true;
    let report = serde_json::json!({
        "user_changed_param_requested": true,
        "user_changed_param_error": 0,
        "update_params_ui_error": 4,
        "suite_leases_balanced": false,
        "parameters": [
            {"index": 1, "ui_flags": 0},
            {"index": 2, "ui_flags": 1 << 5}
        ]
    });
    assert_eq!(update_params_ui_failure(&report), Some(4));
    assert!(user_changed_suite_leases_unbalanced(&report));
    assert_eq!(
        user_changed_diagnostic_status(&report).as_deref(),
        Some(
            "PF_Cmd_UPDATE_PARAMS_UI returned 4; its UI changes were not applied. Suite leases were unbalanced."
        )
    );

    let app = poll_user_changed_task(parameters, true, report);
    assert_eq!(
        app.status,
        "PF_Cmd_UPDATE_PARAMS_UI returned 4; its UI changes were not applied. Suite leases were unbalanced."
    );
    // Worker already rolled back UPDATE_PARAMS_UI writes and kept USER_CHANGED_PARAM flags (#1858).
    assert!(app.parameters[0].enabled);
    assert!(!app.parameters[1].enabled);
}

#[test]
fn unbalanced_suite_leases_ignored_for_non_user_changed_or_failed_tasks() {
    let non_user_changed = serde_json::json!({
        "user_changed_param_requested": false,
        "suite_leases_balanced": false,
    });
    assert!(!user_changed_suite_leases_unbalanced(&non_user_changed));
    assert_eq!(user_changed_diagnostic_status(&non_user_changed), None);

    let mut parameters = vec![parameter(1, "integer")];
    parameters[0].supervised = true;
    let failed_report = serde_json::json!({
        "user_changed_param_requested": true,
        "user_changed_param_error": 0,
        "suite_leases_balanced": false,
        "parameters": [{"index": 1, "ui_flags": 1 << 5}]
    });
    let app = poll_user_changed_task(parameters, false, failed_report);
    assert_eq!(app.status, "Failed safely");
    assert!(app.parameters[0].enabled);
}

fn poll_inspect_parameters_task(
    parameters: Vec<aexcompat_broker::image_render::InteractiveParameter>,
    initial_update: Option<serde_json::Value>,
) -> HarnessApp {
    let mut app = HarnessApp::new(std::env::temp_dir());
    app.busy = true;
    app.task_kind = TaskKind::InspectParameters;
    let parameter_metadata: Vec<serde_json::Value> = parameters
        .iter()
        .map(|parameter| serde_json::json!({"index": parameter.slot, "kind": parameter.kind}))
        .collect();
    let mut report = serde_json::json!({
        "stage": "parameter_inspection",
        "parameters": parameters,
        "worker_diagnostics": {
            "advertised_out_flags": 1u64 << 26,
            "advertised_out_flags2": 0u64,
            "smart_render_advertised": false,
            "update_params_ui_advertised": true,
            "audio_effect_only": false,
            "image_render_supported": true,
            "reported_parameter_count": parameters.len(),
            "parameter_metadata": parameter_metadata,
        },
    });
    if let Some(initial_update) = initial_update {
        report["initial_update_params_ui"] = initial_update;
    }
    let (tx, rx) = mpsc::channel();
    tx.send(TaskResult {
        success: true,
        body: report.to_string(),
        output: None,
        preview_image: None,
        identity: None,
        operation: Some("inspect_parameters".into()),
        diagnostic_eligible: false,
    })
    .unwrap();
    app.receiver = Some(rx);
    let context = egui::Context::default();
    app.poll(&context);
    app
}

#[test]
fn initial_post_inspection_update_params_ui_applies_flags_and_surfaces_diagnostics() {
    // Clean initial UPDATE_PARAMS_UI applies disabled + hidden flags cleanly.
    let clean = poll_inspect_parameters_task(
        vec![parameter(1, "integer"), parameter(2, "float")],
        Some(serde_json::json!({
            "update_params_ui_requested": true,
            "user_changed_param_requested": false,
            "update_params_ui_error": 0,
            "suite_leases_balanced": true,
            "parameters": [
                {"index": 1, "ui_flags": 1 << 5},
                {"index": 2, "ui_flags": 1 << 9}
            ]
        })),
    );
    assert!(!clean.parameters[0].enabled);
    assert!(clean.parameters[0].visible);
    assert!(clean.parameters[1].enabled);
    assert!(!clean.parameters[1].visible);
    assert!(!clean.status.contains("PF_Cmd_UPDATE_PARAMS_UI"));

    // Unbalanced suite leases still apply UI flags and surface warning in status.
    let unbalanced = poll_inspect_parameters_task(
        vec![parameter(1, "integer"), parameter(2, "float")],
        Some(serde_json::json!({
            "update_params_ui_requested": true,
            "user_changed_param_requested": false,
            "update_params_ui_error": 0,
            "suite_leases_balanced": false,
            "parameters": [
                {"index": 1, "ui_flags": 1 << 5},
                {"index": 2, "ui_flags": 0}
            ]
        })),
    );
    assert!(!unbalanced.parameters[0].enabled);
    assert!(unbalanced.parameters[1].enabled);
    assert_eq!(
        unbalanced.status,
        "PF_Cmd_UPDATE_PARAMS_UI reported unbalanced suite leases."
    );

    // Failed initial UPDATE_PARAMS_UI preserves PARAMS_SETUP table and surfaces error.
    let failed = poll_inspect_parameters_task(
        vec![parameter(1, "integer"), parameter(2, "float")],
        Some(serde_json::json!({
            "update_params_ui_requested": true,
            "user_changed_param_requested": false,
            "update_params_ui_error": 4,
            "suite_leases_balanced": false,
            "parameters": [
                {"index": 1, "ui_flags": 1 << 5},
                {"index": 2, "ui_flags": 1 << 9}
            ]
        })),
    );
    assert!(failed.parameters[0].enabled);
    assert!(failed.parameters[0].visible);
    assert!(failed.parameters[1].enabled);
    assert!(failed.parameters[1].visible);
    assert_eq!(
        failed.status,
        "PF_Cmd_UPDATE_PARAMS_UI returned 4; its UI changes were not applied. Suite leases were unbalanced."
    );
}

#[test]
fn ae_reference_comparison_reports_exact_and_bounded_pixel_error() {
    let reference_path = temporary_png("reference");
    let exact_path = temporary_png("exact");
    let changed_path = temporary_png("changed");
    let reference =
        image::RgbaImage::from_raw(2, 1, vec![10, 20, 30, 255, 40, 50, 60, 128]).unwrap();
    reference.save(&reference_path).unwrap();
    reference.save(&exact_path).unwrap();
    let changed = image::RgbaImage::from_raw(2, 1, vec![10, 20, 30, 255, 40, 54, 60, 128]).unwrap();
    changed.save(&changed_path).unwrap();

    let exact = compare_images(&reference_path, &exact_path).unwrap();
    assert!(exact.exact());
    assert_eq!(exact.max_channel_error, 0);
    assert_eq!(exact.mean_absolute_error, 0.0);

    let changed = compare_images(&reference_path, &changed_path).unwrap();
    assert!(!changed.exact());
    assert_eq!(changed.differing_pixels, 1);
    assert_eq!(changed.max_channel_error, 4);
    assert_eq!(changed.mean_absolute_error, 0.5);

    for path in [reference_path, exact_path, changed_path] {
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn ae_reference_comparison_rejects_dimension_mismatch() {
    let reference_path = temporary_png("reference-size");
    let output_path = temporary_png("output-size");
    image::RgbaImage::new(2, 2).save(&reference_path).unwrap();
    image::RgbaImage::new(3, 2).save(&output_path).unwrap();
    let error = compare_images(&reference_path, &output_path).unwrap_err();
    assert!(error.contains("AE reference is 2x2"));
    assert!(error.contains("AEX output is 3x2"));
    fs::remove_file(reference_path).unwrap();
    fs::remove_file(output_path).unwrap();
}

#[test]
fn plugin_hash_reads_bytes_and_formats_sha256() {
    let path = temporary_aex("cli-hash");
    let bytes = b"synthetic AEX bytes";
    fs::write(&path, bytes).unwrap();

    let hash = read_plugin_hash(&path).unwrap();
    assert_eq!(hash, format!("{:X}", Sha256::digest(bytes)));

    fs::remove_file(path).unwrap();
}

#[test]
fn plugin_read_diagnostic_is_structured_and_does_not_export_path() {
    let path = Path::new(r"C:privatemissing-plugin.aex");
    let error = std::io::Error::from(std::io::ErrorKind::NotFound);
    let diagnostic = plugin_read_diagnostic(path, &error);

    assert_eq!(diagnostic["schema"], DIAGNOSTIC_SCHEMA);
    assert_eq!(diagnostic["version"], DIAGNOSTIC_VERSION);
    assert_eq!(diagnostic["success"], false);
    assert_eq!(diagnostic["classification"], "input_error");
    assert_eq!(diagnostic["failure_stage"], "input_validation");
    assert_eq!(diagnostic["operation"], "read_plugin");
    assert_eq!(diagnostic["path_kind"], "aex");
    assert_eq!(diagnostic["error_kind"], "NotFound");
    assert!(!diagnostic.to_string().contains("missing-plugin.aex"));
    assert!(!diagnostic.to_string().contains(r"C:private"));
}

#[test]
fn plugin_hash_rejects_missing_and_directory_paths_without_panicking() {
    let missing = temporary_aex("cli-missing");
    let missing_error = read_plugin_hash(&missing).unwrap_err();
    assert_eq!(missing_error.kind(), std::io::ErrorKind::NotFound);

    let directory = temporary_aex("cli-directory");
    fs::create_dir(&directory).unwrap();
    let directory_error = read_plugin_hash(&directory).unwrap_err();
    assert!(!directory_error.to_string().is_empty());

    fs::remove_dir(directory).unwrap();
}

#[test]
fn effect_diagnostics_separate_rejected_gpu_and_final_cpu_timelines() {
    let report = serde_json::json!({
        "stage": "interactive_image_render",
        "render_path": "smartfx",
        "pixel_format": "argb32f",
        "worker_classification": "ok",
        "gpu_fallback_used": true,
        "worker_diagnostics": { "stage_events": [
            { "stage": "smart_pre_render", "state": "end", "errors": { "error": 0 } },
            { "stage": "smart_render_cpu", "state": "end", "errors": { "error": 0 } }
        ]},
        "gpu_attempt": {
            "worker_classification": "nonzero_exit",
            "worker_diagnostics": {
                "failure_stage": "gpu_device_setdown",
                "stage_events": [
                    { "stage": "smart_render_gpu", "state": "end", "errors": { "error": 0 } },
                    { "stage": "gpu_device_setdown", "state": "end", "errors": { "error": 512 } }
                ]
            }
        }
    });
    let diagnostics = render_diagnostics(&report).unwrap();
    assert_eq!(diagnostics.render_path, "smartfx");
    assert_eq!(diagnostics.pixel_format, "argb32f");
    assert!(diagnostics.gpu_fallback_used);
    assert_eq!(
        diagnostics.gpu_attempt_classification.as_deref(),
        Some("nonzero_exit")
    );
    assert_eq!(
        diagnostics.gpu_failure_stage.as_deref(),
        Some("gpu_device_setdown")
    );
    assert!(diagnostics.final_stages[1].starts_with("smart_render_cpu"));
    assert!(diagnostics.gpu_stages[0].starts_with("smart_render_gpu"));
    assert!(diagnostics.gpu_stages[1].contains("512"));
}

#[test]
fn failed_worker_diagnostics_are_extracted_from_bounded_error_text() {
    let message = concat!(
        "isolated AEX image render failed validation: diagnostics=",
        r#"{"classification":"nonzero_exit","failure_stage":"smart_render_cpu","exit_code":22,"elapsed_ms":19,"stage_events":[{"stage":"smart_pre_render","state":"end","errors":{"error":0}},{"stage":"smart_render_cpu","state":"end","errors":{"error":25}}]}"#,
        r#", report={"smart_render_error":25}"#,
    );
    let diagnostics = failure_diagnostics(message).unwrap();
    assert_eq!(diagnostics.classification, "nonzero_exit");
    assert_eq!(
        diagnostics.failure_stage.as_deref(),
        Some("smart_render_cpu")
    );
    assert_eq!(diagnostics.exit_code, Some(22));
    assert_eq!(diagnostics.elapsed_ms, Some(19));
    assert_eq!(diagnostics.selector_error, Some(25));
    assert_eq!(diagnostics.stages.len(), 2);
    assert!(diagnostics.stages[1].contains("25"));
}

#[test]
fn typed_failure_document_preserves_structured_native_evidence() {
    let message = concat!(
        r#"failed: diagnostics={"classification":"nonzero_exit","failure_stage":"render","exit_code":7,"missing_suites":[{"name":"PF World Suite","version":2}],"suite_timeline":[{"sequence":1,"operation":"acquire","name":"PF World Suite","version":2,"result":25}]}, report="#,
        r#"{"render_error":25,"smart_render_supported":true,"depth_supported":true}"#,
    );
    let document = typed_failure_document(message).expect("structured failure");
    assert_eq!(document["classification"], "nonzero_exit");
    assert_eq!(document["failure_stage"], "render");
    assert_eq!(document["render_error"], 25);
    assert_eq!(document["missing_suites"][0]["name"], "PF World Suite");
    assert_eq!(document["suite_timeline"][0]["result"], 25);
}

#[test]
fn host_request_validation_failure_preserves_immutable_parameter_metadata() {
    let metadata = serde_json::json!([{
        "index": 1,
        "type": "float_slider",
        "initial_value": 25.0,
        "host_range": {"minimum": 0.0, "maximum": 100.0},
        "user_range": {"minimum": 10.0, "maximum": 90.0}
    }]);
    let document = host_request_validation_failure(&metadata);
    assert_eq!(document["classification"], "host_validation_error");
    assert_eq!(document["failure_stage"], "request_validation");
    assert_eq!(document["parameter_metadata"], metadata);
}

#[test]
fn typed_failure_document_preserves_inspection_worker_evidence() {
    let message = concat!(
        "AEX parameter inspection worker failed safely: ",
        r#"{"classification":"crashed","failure_stage":"parameter_inspection","exit_code":3221225477,"plugin_kind":"unknown_no_effect_entrypoint","missing_suites":[{"name":"PF Handle Suite","version":1}]}"#,
    );
    let document = typed_failure_document(message).expect("structured inspection failure");
    assert_eq!(document["classification"], "crashed");
    assert_eq!(document["failure_stage"], "parameter_inspection");
    assert_eq!(document["exit_code"], 3221225477u64);
    assert_eq!(document["plugin_kind"], "unknown_no_effect_entrypoint");
    assert_eq!(document["missing_suites"][0]["name"], "PF Handle Suite");
}

#[test]
fn cli_inspection_failure_document_preserves_diagnostics_and_redacts_paths() {
    let generic = cli_inspection_failure_document("file must have one link");
    assert_eq!(generic["classification"], "inspection_error");
    assert_eq!(generic["failure_stage"], "parameter_inspection");
    assert_eq!(generic["message"], "file must have one link");

    let structured = cli_inspection_failure_document(concat!(
        "AEX parameter inspection worker failed safely: ",
        r#"{"classification":"crashed","failure_stage":"parameter_inspection","exit_code":12}"#,
    ));
    assert_eq!(structured["classification"], "crashed");
    assert_eq!(structured["failure_stage"], "parameter_inspection");
    assert_eq!(structured["exit_code"], 12);

    let path = cli_inspection_failure_document(r#"could not open C:\private\bad.aex"#);
    assert_eq!(path["message"], "redacted");

    let stage_error = cli_inspection_failure_document(
        "trusted worker staging failed: open content root: access denied (os error 5)",
    );
    assert_eq!(stage_error["classification"], "inspection_error");
    assert_eq!(stage_error["failure_stage"], "parameter_inspection");
    assert_eq!(
        stage_error["message"],
        "trusted worker staging failed: open content root: access denied (os error 5)"
    );

    let localized_stage_error = cli_inspection_failure_document(
        "trusted worker staging failed: 指定されたファイルが見つかりません。 (os error 2)",
    );
    assert_eq!(
        localized_stage_error["message"],
        "trusted worker staging failed: 指定されたファイルが見つかりません。 (os error 2)"
    );

    let numeric_code = cli_inspection_failure_document("smart render failed: frame_error:14");
    assert_eq!(
        numeric_code["message"],
        "smart render failed: frame_error:14"
    );

    let signed_code = cli_inspection_failure_document("smart render failed: frame_error:-5");
    assert_eq!(
        signed_code["message"],
        "smart render failed: frame_error:-5"
    );

    for sensitive in [
        "could not open /Users/alice/bad.aex",
        "could not open C:bad.aex",
        "drive C: unavailable",
        "could not open secret.aex:Zone.Identifier",
        "file:secret.aex",
        "file:\nsecret.aex",
        "secret.aex:\tZone.Identifier",
        "C\x00: unavailable",
        "could not open C\x07:\nbad.aex",
        r#"could not open \\server\share\bad.aex"#,
    ] {
        let doc = cli_inspection_failure_document(sensitive);
        assert_eq!(
            doc["message"], "redacted",
            "expected path-like message to be redacted: {sensitive}"
        );
    }
}

#[test]
fn failure_diagnostics_keep_only_bounded_suites_and_seh_fields() {
    let message = concat!(
        r#"failed: diagnostics={"classification":"crashed","missing_suites":[{"name":"PF World Suite","version":2},{"name":"PF World Suite","version":2},{"name":"C:\\private\\suite","version":1},{"name":"Bad","version":-1}]}, report="#,
        r#"{"last_seh_selector":"SMART_RENDER_GPU","last_seh_error":512,"last_seh_exception_code":3221225477}"#,
    );
    let diagnostics = failure_diagnostics(message).unwrap();
    assert_eq!(
        diagnostics.missing_suites,
        vec![MissingSuite {
            name: "PF World Suite".into(),
            version: 2
        }]
    );
    assert_eq!(
        diagnostics.last_seh_selector.as_deref(),
        Some("SMART_RENDER_GPU")
    );
    assert_eq!(diagnostics.last_seh_error, Some(512));
    assert_eq!(diagnostics.last_seh_exception_code, Some(0xC0000005));
}

#[test]
fn failure_diagnostics_reject_unbounded_seh_and_suite_values() {
    let message = format!(
        "failed: diagnostics={{\"classification\":\"crashed\",\"missing_suites\":[{{\"name\":\"{}\",\"version\":1}}]}}, report={{\"last_seh_selector\":\"{}\",\"last_seh_error\":4294967296,\"last_seh_exception_code\":4294967296}}",
        "A".repeat(97),
        "A".repeat(33),
    );
    let diagnostics = failure_diagnostics(&message).unwrap();
    assert!(diagnostics.missing_suites.is_empty());
    assert_eq!(diagnostics.last_seh_selector, None);
    assert_eq!(diagnostics.last_seh_error, None);
    assert_eq!(diagnostics.last_seh_exception_code, None);
}

#[test]
fn malformed_failure_diagnostics_do_not_escape_the_ui_boundary() {
    assert!(failure_diagnostics("worker report unavailable: not-json").is_none());
    assert!(failure_diagnostics("unrelated error").is_none());
}

#[test]
fn invalid_smartfx_rect_is_reported_without_copying_the_full_worker_report() {
    let message = concat!(
        r#"failed: diagnostics={"classification":"nonzero_exit","failure_stage":null}, report="#,
        r#"{"result_rects_valid":false,"width":0,"height":0,"large":"payload"}"#,
    );
    let diagnostics = failure_diagnostics(message).unwrap();
    assert_eq!(
        diagnostics.failure_stage.as_deref(),
        Some("result_rect_validation")
    );
    assert_eq!(
        matrix_error_summary(message),
        "SmartFX did not return a valid result rectangle"
    );
}

#[test]
fn stale_unsupported_depth_flag_does_not_hide_a_selector_or_rect_failure() {
    let message = concat!(
        r#"failed: diagnostics={"classification":"nonzero_exit","failure_stage":"render"}, report="#,
        r#"{"depth_supported":false,"smart_render_error":-1,"result_rects_valid":false}"#,
    );
    let diagnostics = failure_diagnostics(message).unwrap();
    assert_eq!(diagnostics.classification, "nonzero_exit");
    assert_eq!(diagnostics.failure_stage.as_deref(), Some("render"));
    assert_eq!(diagnostics.selector_error, Some(-1));
    assert_eq!(
        matrix_error_summary(message),
        "SmartFX did not return a valid result rectangle"
    );
}

#[test]
fn unsupported_smart_render_path_precedes_depth_and_selector_failures() {
    let message = concat!(
        r#"failed: diagnostics={"classification":"nonzero_exit","failure_stage":"smart_render"}, report="#,
        r#"{"smart_render_supported":false,"depth_supported":false,"smart_render_error":-1,"result_rects_valid":false}"#,
    );
    let diagnostics = failure_diagnostics(message).unwrap();
    assert_eq!(diagnostics.classification, "unsupported_render_path");
    assert_eq!(
        diagnostics.failure_stage.as_deref(),
        Some("render_path_negotiation")
    );
    assert_eq!(diagnostics.selector_error, None);
    assert_eq!(
        matrix_error_summary(message),
        "AEX did not advertise SmartFX render support"
    );
}

#[test]
fn matrix_rows_preserve_success_and_failure_diagnostics() {
    let report = serde_json::json!({
        "stage": "effect_compatibility_matrix",
        "cases": [
            {"render_path":"classic","pixel_format":"argb8","passed":true,
             "classification":"ok","output_png":"classic.png",
             "output_relation":"pixels_changed","differing_input_pixels":42,
             "advertised_depth_supported":true,"planned_dispatch_pixel_bytes":4,
             "dispatch_pixel_bytes":4,"depth_relation":"native"},
            {"render_path":"smartfx","pixel_format":"argb32f","passed":false,
             "classification":"crashed","failure_stage":"smart_render_gpu",
             "selector_error":512,"error":"GPU selector crashed"},
            {"render_path":"classic","pixel_format":"argb16","passed":true,
             "applicable":true,"classification":"depth_fallback_rendered",
             "advertised_depth_supported":false,"planned_dispatch_pixel_bytes":4,
             "dispatch_pixel_bytes":4,"depth_relation":"advertised_fallback"}
        ]
    });
    let cases = compatibility_matrix(&report).unwrap();
    assert_eq!(cases.len(), 3);
    assert!(cases[0].passed);
    assert!(cases[0].applicable);
    assert_eq!(cases[0].output_png.as_deref(), Some("classic.png"));
    assert_eq!(cases[0].output_relation.as_deref(), Some("pixels_changed"));
    assert_eq!(cases[0].differing_input_pixels, Some(42));
    assert_eq!(cases[0].depth_relation.as_deref(), Some("native"));
    assert!(!cases[1].passed);
    assert_eq!(cases[1].classification, "crashed");
    assert_eq!(cases[1].failure_stage.as_deref(), Some("smart_render_gpu"));
    assert_eq!(cases[1].selector_error, Some(512));
    assert_eq!(cases[1].error.as_deref(), Some("GPU selector crashed"));
    assert!(cases[2].passed);
    assert!(cases[2].applicable);
    assert_eq!(cases[2].classification, "depth_fallback_rendered");
    assert_eq!(cases[2].advertised_depth_supported, Some(false));
    assert_eq!(cases[2].planned_dispatch_pixel_bytes, Some(4));
    assert_eq!(cases[2].dispatch_pixel_bytes, Some(4));
    assert_eq!(
        cases[2].depth_relation.as_deref(),
        Some("advertised_fallback")
    );
}

#[test]
fn depth_render_classification_separates_plugin_fallback_from_gpu_capture() {
    assert_eq!(depth_render_classification(4, 4, 4), ("ok", "native"));
    assert_eq!(
        depth_render_classification(8, 4, 4),
        ("depth_fallback_rendered", "advertised_fallback")
    );
    assert_eq!(
        depth_render_classification(4, 4, 16),
        ("capture_converted_rendered", "gpu_capture_conversion")
    );
    assert_eq!(
        depth_render_classification(8, 4, 16),
        ("depth_fallback_rendered", "fallback_and_gpu_capture")
    );
}

#[test]
fn matrix_success_classification_distinguishes_no_image_from_missing_provenance() {
    let empty = serde_json::json!({"width":0,"height":0,"output_png":null,"depth_provenance":null});
    assert_eq!(
        matrix_success_classification(&empty, 4),
        (
            "empty_result",
            "not_dispatched",
            false,
            true,
            Some("empty_result")
        )
    );
    let audio_only = serde_json::json!({"width":2,"height":2,"output_png":"passthrough.png",
                                       "image_render_supported":false,"depth_provenance":null});
    assert_eq!(
        matrix_success_classification(&audio_only, 4),
        (
            "unsupported_media_type",
            "not_dispatched",
            false,
            false,
            Some("media_type_negotiation")
        )
    );
    let malformed = serde_json::json!({"width":2,"height":2,"output_png":"render.png",
                                      "image_render_supported":true,"depth_provenance":null});
    assert_eq!(
        matrix_success_classification(&malformed, 4),
        (
            "depth_provenance_missing",
            "unknown",
            false,
            true,
            Some("report_validation")
        )
    );
}

#[test]
fn rebuilt_dev_binary_is_rehashed_and_automatically_enabled() {
    let root = std::env::temp_dir().join(format!(
        "aexcompat-reload-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let path = root.join("reload.aex");
    let mut first_build = fs::read(std::env::current_exe().unwrap()).unwrap();
    fs::write(&path, &first_build).unwrap();
    let metadata = fs::metadata(&path).unwrap();
    let first_hash = format!("{:X}", Sha256::digest(&first_build));
    let mut app = HarnessApp::new(std::env::temp_dir());
    app.selection = Some(Selection {
        path: path.clone(),
        size: metadata.len(),
        sha256: first_hash.clone(),
        modified: metadata.modified().ok(),
    });
    app.session_approved = true;
    app.trust_rebuilds = true;
    app.last_identity_check = Instant::now() - Duration::from_secs(1);

    first_build.extend_from_slice(b"second build");
    fs::write(&path, &first_build).unwrap();
    app.check_selected_identity();
    assert!(app.selection_stale);

    app.refresh_aex();
    let refreshed = app.selection.as_ref().unwrap();
    assert_ne!(refreshed.sha256, first_hash);
    assert!(!app.selection_stale);
    assert!(app.session_approved, "{} / {}", app.status, app.report);
    assert!(app.inspect_after_refresh);
    assert!(app.parameters.is_empty());
    assert!(app.preview.is_none());

    let retained_hash = refreshed.sha256.clone();
    let parameter = serde_json::from_value::<aexcompat_broker::image_render::InteractiveParameter>(
        serde_json::json!({
            "slot": 1, "name": "Amount", "kind": "float",
            "minimum": 0.0, "maximum": 100.0, "value": 25.0,
            "choices": [], "color": [0, 0, 0, 0],
            "components": [0.0, 0.0, 0.0], "component_count": 0,
            "layer_path": null, "enabled": true, "visible": true,
            "supervised": false,
        }),
    )
    .unwrap();
    app.parameters = vec![parameter.clone()];
    app.parameter_defaults = vec![parameter];
    app.parameter_inspection_state = ParameterInspectionState::Ready;
    app.inspect_after_refresh = false;
    app.refresh_aex();
    assert_eq!(app.selection.as_ref().unwrap().sha256, retained_hash);
    assert!(app.session_approved);
    assert!(app.inspect_after_refresh);
    assert_eq!(
        app.parameter_inspection_state,
        ParameterInspectionState::Loading
    );
    assert!(app.parameters.is_empty());
    assert!(app.parameter_defaults.is_empty());

    app.trust_rebuilds = false;
    first_build.extend_from_slice(b"third build");
    fs::write(&path, &first_build).unwrap();
    app.refresh_aex();
    assert!(app.session_approved);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn adjacent_import_discovery_accepts_a_valid_pe_and_rejects_malformed_input() {
    let root = std::env::temp_dir().join(format!(
        "aexcompat-import-discovery-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&root).unwrap();
    let valid = root.join("valid.aex");
    fs::copy(std::env::current_exe().unwrap(), &valid).unwrap();
    let discovery = discover_adjacent_imports(&valid).unwrap();
    assert!(discovery.dependencies.is_empty());

    let malformed = root.join("malformed.aex");
    fs::write(&malformed, b"not a PE image").unwrap();
    assert!(
        discover_adjacent_imports(&malformed)
            .unwrap_err()
            .contains("Could not inspect PE imports")
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn cli_runtime_roots_require_unambiguous_live_dll() {
    let root = std::env::temp_dir().join(format!(
        "aexcompat-cli-runtime-candidate-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let first = root.join("first");
    let second = root.join("second");
    fs::create_dir_all(&first).unwrap();
    fs::create_dir_all(&second).unwrap();
    fs::write(first.join("helper.dll"), b"same DLL bytes").unwrap();
    fs::write(second.join("helper.dll"), b"same DLL bytes").unwrap();

    let nested_plugin = first.join("Plug-ins").join("effect.aex");
    fs::create_dir_all(nested_plugin.parent().unwrap()).unwrap();
    fs::write(&nested_plugin, b"fixture AEX").unwrap();
    let nested_plugin = canonical_deverbatim(&nested_plugin).unwrap();
    assert_eq!(
        registered_cli_runtime_roots_for_unresolved(&nested_plugin, &[]).unwrap(),
        vec![nested_plugin.parent().unwrap().to_path_buf()]
    );
    let mut found = std::collections::BTreeMap::new();
    found.insert("helper.dll".to_owned(), vec![first.clone(), second.clone()]);
    assert_eq!(
        admit_cli_runtime_roots(&nested_plugin, &["helper.dll".to_owned()], &found, true,).unwrap(),
        vec![
            nested_plugin.parent().unwrap().to_path_buf(),
            canonical_runtime_dependency_root(&first).unwrap(),
        ]
    );
    assert!(
        admit_cli_runtime_roots(&nested_plugin, &["helper.dll".to_owned()], &found, false,)
            .unwrap_err()
            .contains("Ambiguous")
    );
    assert_eq!(
        cli_runtime_candidates_for_plugin(
            &nested_plugin,
            vec![first.clone(), second.clone()],
            true
        ),
        vec![first.clone()]
    );
    assert_eq!(
        cli_runtime_candidates_for_plugin(
            &nested_plugin,
            vec![first.clone(), second.clone()],
            false
        )
        .len(),
        2
    );

    assert_eq!(
        unique_cli_runtime_candidate("helper.dll", vec![first.clone()]).unwrap(),
        Some(canonical_runtime_dependency_root(&first).unwrap())
    );
    assert_eq!(
        unique_cli_runtime_candidate("helper.dll", vec![]).unwrap(),
        None
    );
    assert!(
        unique_cli_runtime_candidate("helper.dll", vec![first.clone(), second.clone()])
            .unwrap_err()
            .contains("Ambiguous")
    );
    fs::remove_file(first.join("helper.dll")).unwrap();
    assert!(
        unique_cli_runtime_candidate("helper.dll", vec![first.clone()])
            .unwrap_err()
            .contains("disappeared")
    );
    fs::create_dir(first.join("helper.dll")).unwrap();
    assert!(
        unique_cli_runtime_candidate("helper.dll", vec![first])
            .unwrap_err()
            .contains("disappeared")
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn delay_import_table_is_bounded_terminated_and_basename_only() {
    let mut bytes = vec![0u8; 96];
    bytes[0..4].copy_from_slice(&1u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&0x1000u32.to_le_bytes());
    bytes[64..75].copy_from_slice(b"helper.dll\0");
    assert_eq!(
        parse_delay_import_table(&bytes, 0, 64, 0x400000, true, |rva| {
            (rva == 0x1000).then_some(64)
        })
        .unwrap(),
        ["helper.dll"]
    );

    assert!(
        parse_delay_import_table(&bytes, 0, 63, 0x400000, true, |_| Some(64))
            .unwrap_err()
            .contains("invalid size")
    );
    assert!(
        parse_delay_import_table(&bytes, 0, 32, 0x400000, true, |_| Some(64))
            .unwrap_err()
            .contains("zero terminator")
    );

    bytes[64..75].copy_from_slice(b"..\\bad.dll\0");
    assert!(
        parse_delay_import_table(&bytes, 0, 64, 0x400000, true, |_| Some(64))
            .unwrap_err()
            .contains("DLL basename")
    );
}

#[test]
fn automatic_dependency_discovery_excludes_system_names_and_oversized_pe_files() {
    assert!(is_system_import_name("api-ms-win-core-file-l1-1-0.dll"));
    if std::env::var_os("WINDIR").is_some() {
        assert!(is_system_import_name("kernel32.dll"));
    }

    let path = temporary_aex("oversized");
    fs::File::create(&path)
        .unwrap()
        .set_len(MAX_DISCOVERY_FILE_BYTES + 1)
        .unwrap();
    assert!(
        read_bounded_pe(&path)
            .unwrap_err()
            .contains("PE image size")
    );
    fs::remove_file(path).unwrap();
}
