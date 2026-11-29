use aex_abi::x86_64_windows as abi;

use crate::backend::{ExecutionTrace, GuestCensus};
use crate::gpu_lifecycle::{
    GpuRenderDiagnostic, LifecycleCall, LifecycleFailure, LifecycleReply, RenderBackendRequest,
    run_smart_lifecycle,
};
use crate::pixel::FramePixelFormat;

use super::ClassicHost;
use super::abi_constants::{
    CMD_GPU_DEVICE_SETDOWN, CMD_GPU_DEVICE_SETUP, CMD_SMART_PRE_RENDER, CMD_SMART_RENDER,
    CMD_SMART_RENDER_GPU, LAYER_ORIGIN_X_OFFSET, LAYER_ORIGIN_Y_OFFSET, MAX_RENDER_HEIGHT,
    MAX_RENDER_WIDTH, OUTPUT_GUARD_BYTES, OUTPUT_GUARD_PATTERN,
    PRE_CALLBACKS_GUID_MIX_IN_PTR_OFFSET, read_i32, read_u64, write_i16, write_i32, write_rect,
    write_rect_values, write_u32, write_u64,
};
use super::diagnostics::{ClassicError, apply_runtime_end_failure};

impl ClassicHost {
    pub(super) fn render_smart(
        &mut self,
        params: u64,
        input_param: u64,
        output_world: u64,
        width: u32,
        height: u32,
        format: FramePixelFormat,
        output_request: [i32; 4],
        census_enabled: bool,
        trace_enabled: bool,
        backend: RenderBackendRequest,
    ) -> Result<(i32, Option<GuestCensus>, Vec<ExecutionTrace>), ClassicError> {
        let input_world = input_param + abi::PARAM_U_OFFSET as u64;
        let mut current_time = [0u8; 4];
        let mut current_time_scale = [0u8; 4];
        self.engine.read(
            self.input + abi::IN_CURRENT_TIME_OFFSET as u64,
            &mut current_time,
        )?;
        self.engine.read(
            self.input + abi::IN_TIME_SCALE_OFFSET as u64,
            &mut current_time_scale,
        )?;
        self.engine.configure_smart_render(
            input_world,
            output_world,
            width,
            height,
            format.pf_pixel_format(),
            i32::from_le_bytes(current_time),
            u32::from_le_bytes(current_time_scale),
        );
        let result = self.render_smart_configured(
            output_world,
            params,
            width,
            height,
            format,
            output_request,
            census_enabled,
            trace_enabled,
            backend,
        );
        // PF Smart Render plug-ins in the frozen corpus commonly retain a
        // checked-out host world until the selector returns. The world is
        // host-owned, so selector-scope cleanup is the ownership boundary.
        self.engine.finish_smart_checkout_scope();
        result
    }

    fn render_smart_configured(
        &mut self,
        output_world: u64,
        params: u64,
        width: u32,
        height: u32,
        format: FramePixelFormat,
        output_request: [i32; 4],
        census_enabled: bool,
        trace_enabled: bool,
        backend: RenderBackendRequest,
    ) -> Result<(i32, Option<GuestCensus>, Vec<ExecutionTrace>), ClassicError> {
        let mut empty_output = false;
        let mut traces = Vec::new();
        let pre_input = self.engine.allocate(abi::PF_PRE_RENDER_INPUT_SIZE, 8)?;
        let pre_output = self.engine.allocate(abi::PF_PRE_RENDER_OUTPUT_SIZE, 8)?;
        let pre_callbacks = self.engine.allocate(abi::PF_PRE_RENDER_CALLBACKS_SIZE, 8)?;
        let pre_extra = self.engine.allocate(abi::PF_PRE_RENDER_EXTRA_SIZE, 8)?;
        let mut pre_input_bytes = vec![0u8; abi::PF_PRE_RENDER_INPUT_SIZE];
        write_rect_values(
            &mut pre_input_bytes,
            abi::PRE_INPUT_OUTPUT_REQUEST_OFFSET,
            output_request,
        );
        write_i16(
            &mut pre_input_bytes,
            abi::PRE_INPUT_BITDEPTH_OFFSET,
            format.bit_depth(),
        );
        self.engine
            .write(pre_output, &vec![0u8; abi::PF_PRE_RENDER_OUTPUT_SIZE])?;
        let mut pre_callbacks_bytes = vec![0u8; abi::PF_PRE_RENDER_CALLBACKS_SIZE];
        write_u64(
            &mut pre_callbacks_bytes,
            abi::PRE_CALLBACKS_CHECKOUT_LAYER_OFFSET,
            self.engine.pre_checkout_layer_callback_address(),
        );
        write_u64(
            &mut pre_callbacks_bytes,
            PRE_CALLBACKS_GUID_MIX_IN_PTR_OFFSET,
            self.engine.noop_callback_address(),
        );
        self.engine.write(pre_callbacks, &pre_callbacks_bytes)?;
        let mut pre_extra_bytes = vec![0u8; abi::PF_PRE_RENDER_EXTRA_SIZE];
        write_u64(&mut pre_extra_bytes, abi::PRE_EXTRA_INPUT_OFFSET, pre_input);
        write_u64(
            &mut pre_extra_bytes,
            abi::PRE_EXTRA_OUTPUT_OFFSET,
            pre_output,
        );
        write_u64(
            &mut pre_extra_bytes,
            abi::PRE_EXTRA_CALLBACKS_OFFSET,
            pre_callbacks,
        );
        self.engine.write(pre_extra, &pre_extra_bytes)?;
        let mut pre_output_bytes = vec![0u8; abi::PF_PRE_RENDER_OUTPUT_SIZE];
        let smart_input = self.engine.allocate(abi::PF_SMART_RENDER_INPUT_SIZE, 8)?;
        let smart_callbacks = self
            .engine
            .allocate(abi::PF_SMART_RENDER_CALLBACKS_SIZE, 8)?;
        let smart_extra = self.engine.allocate(abi::PF_SMART_RENDER_EXTRA_SIZE, 8)?;
        let mut smart_callbacks_bytes = vec![0u8; abi::PF_SMART_RENDER_CALLBACKS_SIZE];
        write_u64(
            &mut smart_callbacks_bytes,
            abi::SMART_CALLBACKS_CHECKOUT_LAYER_PIXELS_OFFSET,
            self.engine.checkout_layer_pixels_callback_address(),
        );
        write_u64(
            &mut smart_callbacks_bytes,
            abi::SMART_CALLBACKS_CHECKIN_LAYER_PIXELS_OFFSET,
            self.engine.checkin_layer_pixels_callback_address(),
        );
        write_u64(
            &mut smart_callbacks_bytes,
            abi::SMART_CALLBACKS_CHECKOUT_OUTPUT_OFFSET,
            self.engine.checkout_output_callback_address(),
        );
        self.engine.write(smart_callbacks, &smart_callbacks_bytes)?;
        let mut smart_extra_bytes = vec![0u8; abi::PF_SMART_RENDER_EXTRA_SIZE];
        write_u64(
            &mut smart_extra_bytes,
            abi::SMART_EXTRA_INPUT_OFFSET,
            smart_input,
        );
        write_u64(
            &mut smart_extra_bytes,
            abi::SMART_EXTRA_CALLBACKS_OFFSET,
            smart_callbacks,
        );
        self.engine.write(smart_extra, &smart_extra_bytes)?;

        let gpu_buffers = if backend.is_gpu() {
            Some((
                self.engine
                    .allocate(abi::PF_GPU_DEVICE_SETUP_INPUT_SIZE, 8)?,
                self.engine
                    .allocate(abi::PF_GPU_DEVICE_SETUP_OUTPUT_SIZE, 8)?,
                self.engine
                    .allocate(abi::PF_GPU_DEVICE_SETUP_EXTRA_SIZE, 8)?,
                self.engine
                    .allocate(abi::PF_GPU_DEVICE_SETDOWN_INPUT_SIZE, 8)?,
                self.engine
                    .allocate(abi::PF_GPU_DEVICE_SETDOWN_EXTRA_SIZE, 8)?,
            ))
        } else {
            None
        };

        let mut runtime_started = false;
        let mut transport_prepared = false;
        let mut transport_finished = false;
        let mut transport_prepare_error = None;
        let mut transport_cleanup_error = None;
        if let Some(runtime_backend) = backend.runtime_backend() {
            let device_index = backend
                .device_index()
                .expect("GPU runtime request carries a device index");
            if let Err(source) = self.engine.begin_gpu_runtime(runtime_backend, device_index) {
                let mut diagnostic = GpuRenderDiagnostic::pending(backend);
                diagnostic.runtime_begin_error = Some(source.to_string());
                diagnostic.device_suite = Some(self.engine.gpu_suite_evidence());
                diagnostic.opencl = Some(self.engine.opencl_bridge_evidence());
                diagnostic.wgpu = self.engine.wgpu_runtime_evidence();
                diagnostic.cleanup_complete = !self.engine.gpu_runtime_active();
                self.last_gpu_diagnostic = diagnostic;
                return Err(ClassicError::Guest(source));
            }
            runtime_started = true;
        }

        let mut execution = run_smart_lifecycle(
            backend,
            abi::PF_GPU_FRAMEWORK_OPENCL as i32,
            abi::PF_RENDER_OUTPUT_FLAG_GPU_RENDER_POSSIBLE as u16,
            |call| -> Result<LifecycleReply<Option<GuestCensus>, ClassicError>, ClassicError> {
                match call {
                    LifecycleCall::Setup {
                        framework,
                        device_index,
                    } => {
                        let (
                            setup_input,
                            setup_output,
                            setup_extra,
                            _setdown_input,
                            _setdown_extra,
                        ) = gpu_buffers.expect("GPU lifecycle allocated setup buffers");
                        let mut input_bytes = vec![0u8; abi::PF_GPU_DEVICE_SETUP_INPUT_SIZE];
                        write_i32(
                            &mut input_bytes,
                            abi::GPU_SETUP_INPUT_WHAT_GPU_OFFSET,
                            framework,
                        );
                        write_u32(
                            &mut input_bytes,
                            abi::GPU_SETUP_INPUT_DEVICE_INDEX_OFFSET,
                            device_index,
                        );
                        self.engine.write(setup_input, &input_bytes)?;
                        self.engine.write(
                            setup_output,
                            &vec![0u8; abi::PF_GPU_DEVICE_SETUP_OUTPUT_SIZE],
                        )?;
                        let mut extra_bytes = vec![0u8; abi::PF_GPU_DEVICE_SETUP_EXTRA_SIZE];
                        write_u64(
                            &mut extra_bytes,
                            abi::GPU_SETUP_EXTRA_INPUT_OFFSET,
                            setup_input,
                        );
                        write_u64(
                            &mut extra_bytes,
                            abi::GPU_SETUP_EXTRA_OUTPUT_OFFSET,
                            setup_output,
                        );
                        self.engine.write(setup_extra, &extra_bytes)?;
                        let (return_value, trace) = self.call_with_optional_trace(
                            "GPU_DEVICE_SETUP",
                            [
                                CMD_GPU_DEVICE_SETUP,
                                self.input,
                                self.output,
                                params,
                                0,
                                setup_extra,
                            ],
                            trace_enabled,
                        )?;
                        traces.extend(trace);
                        let error = return_value as i32;
                        let gpu_data = if error == 0 {
                            self.read_guest_u64(
                                setup_output + abi::GPU_SETUP_OUTPUT_GPU_DATA_OFFSET as u64,
                            )
                            .map_err(ClassicError::from)
                        } else {
                            Ok(0)
                        };
                        Ok(LifecycleReply::Setup { error, gpu_data })
                    }
                    LifecycleCall::PreRender { context } => {
                        if let Some(context) = context {
                            write_u64(
                                &mut pre_input_bytes,
                                abi::PRE_INPUT_GPU_DATA_OFFSET,
                                context.gpu_data,
                            );
                            write_i32(
                                &mut pre_input_bytes,
                                abi::PRE_INPUT_WHAT_GPU_OFFSET,
                                context.framework,
                            );
                            write_u32(
                                &mut pre_input_bytes,
                                abi::PRE_INPUT_DEVICE_INDEX_OFFSET,
                                context.device_index,
                            );
                        }
                        self.engine.write(pre_input, &pre_input_bytes)?;
                        let (return_value, trace) = self.call_with_optional_trace(
                            "SMART_PRE_RENDER",
                            [
                                CMD_SMART_PRE_RENDER,
                                self.input,
                                self.output,
                                params,
                                0,
                                pre_extra,
                            ],
                            trace_enabled,
                        )?;
                        traces.extend(trace);
                        self.engine.read(pre_output, &mut pre_output_bytes)?;
                        let output_flags = u16::from_le_bytes(
                            pre_output_bytes[abi::PRE_OUTPUT_FLAGS_OFFSET
                                ..abi::PRE_OUTPUT_FLAGS_OFFSET + abi::PRE_OUTPUT_FLAGS_SIZE]
                                .try_into()
                                .expect("PF_PreRenderOutput flags are two bytes"),
                        );
                        if return_value as i32 == 0
                            && crate::geometry::SESSION.get().is_some_and(|g| g.negotiate)
                        {
                            let rect = std::array::from_fn::<_, 4, _>(|i| {
                                read_i32(
                                    &pre_output_bytes,
                                    abi::PRE_OUTPUT_RESULT_RECT_OFFSET + i * 4,
                                )
                            });
                            let maximum = std::array::from_fn::<_, 4, _>(|i| {
                                read_i32(
                                    &pre_output_bytes,
                                    abi::PRE_OUTPUT_MAX_RESULT_RECT_OFFSET + i * 4,
                                )
                            });
                            let w = i64::from(rect[2]) - i64::from(rect[0]);
                            let h = i64::from(rect[3]) - i64::from(rect[1]);
                            // AE_Effect.h PF_PreRenderOutput: result is actual output, max is a bound.
                            // Reject invalid bounds as a HOST limitation, never a plugin PF_Err.
                            if w < 0
                                || h < 0
                                || w > i64::from(MAX_RENDER_WIDTH)
                                || h > i64::from(MAX_RENDER_HEIGHT)
                                || rect[0] == i32::MIN
                                || rect[1] == i32::MIN
                                || (w > 0
                                    && h > 0
                                    && (rect[0] < maximum[0]
                                        || rect[1] < maximum[1]
                                        || rect[2] > maximum[2]
                                        || rect[3] > maximum[3]))
                            {
                                return Err(ClassicError::Input(format!(
                                    "output bounds unsupported: result={rect:?} max={maximum:?}"
                                )));
                            }
                            empty_output = w == 0 || h == 0;
                            let w = if empty_output { 0 } else { w as u32 };
                            let h = if empty_output { 0 } else { h as u32 };
                            let stride = w * format.bytes_per_pixel() as u32
                                + crate::geometry::SESSION.get().unwrap().pad;
                            let size = stride as usize * h as usize;
                            let needed = size + OUTPUT_GUARD_BYTES * 2;
                            let base = match self.negotiated_buffer {
                                Some((base, capacity)) if capacity >= needed => base,
                                _ => {
                                    // Geometric growth bounds cumulative retained storage while
                                    // reusing the allocation on ordinary resident frames.
                                    let capacity = needed.next_power_of_two();
                                    let base = self.engine.allocate(capacity, 64)?;
                                    self.negotiated_buffer = Some((base, capacity));
                                    base
                                }
                            };
                            self.engine
                                .write(base, &vec![OUTPUT_GUARD_PATTERN; OUTPUT_GUARD_BYTES])?;
                            self.engine
                                .write(base + OUTPUT_GUARD_BYTES as u64, &vec![0; size])?;
                            self.engine.write(
                                base + OUTPUT_GUARD_BYTES as u64 + size as u64,
                                &vec![OUTPUT_GUARD_PATTERN; OUTPUT_GUARD_BYTES],
                            )?;
                            let mut world = vec![0; abi::PF_LAYER_DEF_SIZE];
                            self.engine.read(output_world, &mut world)?;
                            write_u64(
                                &mut world,
                                abi::LAYER_DATA_OFFSET,
                                base + OUTPUT_GUARD_BYTES as u64,
                            );
                            write_i32(&mut world, abi::LAYER_WIDTH_OFFSET, w as i32);
                            write_i32(&mut world, abi::LAYER_HEIGHT_OFFSET, h as i32);
                            write_i32(&mut world, abi::LAYER_ROWBYTES_OFFSET, stride as i32);
                            write_rect(&mut world, abi::LAYER_EXTENT_HINT_OFFSET, w, h);
                            write_i32(&mut world, LAYER_ORIGIN_X_OFFSET, rect[0]);
                            write_i32(&mut world, LAYER_ORIGIN_Y_OFFSET, rect[1]);
                            self.expected_output_header = Some(world.clone());
                            self.engine.write(output_world, &world)?;
                            let mut input = vec![0; abi::PF_IN_DATA_SIZE];
                            self.engine.read(self.input, &mut input)?;
                            let origin = if crate::geometry::SESSION.get().is_some_and(|g| g.crop) {
                                *crate::geometry::CHECKOUT_ORIGIN.lock().unwrap()
                            } else {
                                [0, 0]
                            };
                            write_i32(
                                &mut input,
                                abi::IN_OUTPUT_ORIGIN_X_OFFSET,
                                origin[0].checked_sub(rect[0]).ok_or_else(|| {
                                    ClassicError::Input("output origin overflow".into())
                                })?,
                            );
                            write_i32(
                                &mut input,
                                abi::IN_OUTPUT_ORIGIN_Y_OFFSET,
                                origin[1].checked_sub(rect[1]).ok_or_else(|| {
                                    ClassicError::Input("output origin overflow".into())
                                })?,
                            );
                            self.engine.write(self.input, &input)?;
                            eprintln!(
                                "F52C_NEGOTIATED result={rect:?} max={maximum:?} flags={output_flags}"
                            );
                        }
                        Ok(LifecycleReply::PreRender {
                            error: return_value as i32,
                            output_flags,
                        })
                    }
                    LifecycleCall::RenderCpu | LifecycleCall::RenderGpu { .. } => {
                        if empty_output {
                            return Ok(LifecycleReply::Render {
                                error: 0,
                                output: None,
                            });
                        }
                        let context = match call {
                            LifecycleCall::RenderGpu { context } => Some(context),
                            LifecycleCall::RenderCpu => None,
                            _ => unreachable!(),
                        };
                        let mut smart_input_bytes = vec![0u8; abi::PF_SMART_RENDER_INPUT_SIZE];
                        write_i16(
                            &mut smart_input_bytes,
                            abi::SMART_INPUT_BITDEPTH_OFFSET,
                            format.bit_depth(),
                        );
                        write_u64(
                            &mut smart_input_bytes,
                            abi::SMART_INPUT_PRE_RENDER_DATA_OFFSET,
                            read_u64(&pre_output_bytes, abi::PRE_OUTPUT_PRE_RENDER_DATA_OFFSET),
                        );
                        if let Some(context) = context {
                            write_u64(
                                &mut smart_input_bytes,
                                abi::SMART_INPUT_GPU_DATA_OFFSET,
                                context.gpu_data,
                            );
                            write_i32(
                                &mut smart_input_bytes,
                                abi::SMART_INPUT_WHAT_GPU_OFFSET,
                                context.framework,
                            );
                            write_u32(
                                &mut smart_input_bytes,
                                abi::SMART_INPUT_DEVICE_INDEX_OFFSET,
                                context.device_index,
                            );
                        }
                        self.engine.write(smart_input, &smart_input_bytes)?;
                        if census_enabled {
                            self.engine.begin_block_census()?;
                        }
                        let (selector_name, selector) = if context.is_some() {
                            ("SMART_RENDER_GPU", CMD_SMART_RENDER_GPU)
                        } else {
                            ("SMART_RENDER", CMD_SMART_RENDER)
                        };
                        if context.is_some() {
                            match self.engine.prepare_gpu_render_transport() {
                                Ok(()) => transport_prepared = true,
                                Err(source) => {
                                    transport_prepare_error = Some(source.to_string());
                                    return Err(ClassicError::Guest(source));
                                }
                            }
                        }
                        let render_result = self.call_with_optional_trace(
                            selector_name,
                            [selector, self.input, self.output, params, 0, smart_extra],
                            trace_enabled,
                        );
                        let transport_result = if context.is_some() {
                            match self.engine.finish_gpu_render_transport() {
                                Ok(()) => {
                                    transport_finished = true;
                                    Ok(())
                                }
                                Err(source) => {
                                    transport_cleanup_error = Some(source.to_string());
                                    Err(ClassicError::Guest(source))
                                }
                            }
                        } else {
                            Ok(())
                        };
                        let census_result = if census_enabled {
                            self.engine
                                .finish_block_census(u64::from(width) * u64::from(height))
                                .map(Some)
                                .map_err(ClassicError::from)
                        } else {
                            Ok(None)
                        };
                        let (return_value, trace) = render_result?;
                        traces.extend(trace);
                        if return_value as i32 != 0 {
                            return Ok(LifecycleReply::Render {
                                error: return_value as i32,
                                output: census_result.ok().flatten(),
                            });
                        }
                        let census = census_result?;
                        transport_result?;
                        Ok(LifecycleReply::Render {
                            error: return_value as i32,
                            output: census,
                        })
                    }
                    LifecycleCall::Setdown { context } => {
                        let (
                            _setup_input,
                            _setup_output,
                            _setup_extra,
                            setdown_input,
                            setdown_extra,
                        ) = gpu_buffers.expect("GPU lifecycle allocated setdown buffers");
                        let mut input_bytes = vec![0u8; abi::PF_GPU_DEVICE_SETDOWN_INPUT_SIZE];
                        write_u64(
                            &mut input_bytes,
                            abi::GPU_SETDOWN_INPUT_GPU_DATA_OFFSET,
                            context.gpu_data,
                        );
                        write_i32(
                            &mut input_bytes,
                            abi::GPU_SETDOWN_INPUT_WHAT_GPU_OFFSET,
                            context.framework,
                        );
                        write_u32(
                            &mut input_bytes,
                            abi::GPU_SETDOWN_INPUT_DEVICE_INDEX_OFFSET,
                            context.device_index,
                        );
                        self.engine.write(setdown_input, &input_bytes)?;
                        let mut extra_bytes = vec![0u8; abi::PF_GPU_DEVICE_SETDOWN_EXTRA_SIZE];
                        write_u64(
                            &mut extra_bytes,
                            abi::GPU_SETDOWN_EXTRA_INPUT_OFFSET,
                            setdown_input,
                        );
                        self.engine.write(setdown_extra, &extra_bytes)?;
                        let (return_value, trace) = self.call_with_optional_trace(
                            "GPU_DEVICE_SETDOWN",
                            [
                                CMD_GPU_DEVICE_SETDOWN,
                                self.input,
                                self.output,
                                params,
                                0,
                                setdown_extra,
                            ],
                            trace_enabled,
                        )?;
                        traces.extend(trace);
                        Ok(LifecycleReply::Setdown {
                            error: return_value as i32,
                        })
                    }
                }
            },
        );
        let mut runtime_end_error = None;
        if runtime_started && let Err(source) = self.engine.end_gpu_runtime() {
            runtime_end_error = Some(source.to_string());
            apply_runtime_end_failure(
                &mut execution.result,
                backend
                    .runtime_backend()
                    .expect("started GPU request has a runtime backend"),
                source,
            );
        }
        if backend.is_gpu() {
            execution.diagnostic.runtime_backend = if runtime_started {
                backend.runtime_backend()
            } else {
                None
            };
            execution.diagnostic.runtime_started = runtime_started;
            execution.diagnostic.transport_prepared = transport_prepared;
            execution.diagnostic.transport_finished = transport_finished;
            execution.diagnostic.runtime_ended = !self.engine.gpu_runtime_active();
            execution.diagnostic.transport_prepare_error = transport_prepare_error;
            execution.diagnostic.transport_cleanup_error = transport_cleanup_error;
            execution.diagnostic.runtime_end_error = runtime_end_error;
            let device_suite = self.engine.gpu_suite_evidence();
            let opencl = self.engine.opencl_bridge_evidence();
            let wgpu = self.engine.wgpu_runtime_evidence();
            execution
                .diagnostic
                .finish_runtime_evidence(device_suite, opencl, wgpu);
        }
        self.last_gpu_diagnostic = execution.diagnostic;
        match execution.result {
            Ok(census) => Ok((0, census, traces)),
            Err(LifecycleFailure::Dispatch { selector, source }) => Err(match source {
                ClassicError::Guest(source) => ClassicError::SelectorGuest { selector, source },
                source => source,
            }),
            Err(LifecycleFailure::Selector {
                selector: "SMART_RENDER",
                error,
            }) => {
                let callbacks = self.engine.smart_callback_counts();
                let result_rect = [
                    read_i32(&pre_output_bytes, abi::PRE_OUTPUT_RESULT_RECT_OFFSET),
                    read_i32(&pre_output_bytes, abi::PRE_OUTPUT_RESULT_RECT_OFFSET + 4),
                    read_i32(&pre_output_bytes, abi::PRE_OUTPUT_RESULT_RECT_OFFSET + 8),
                    read_i32(&pre_output_bytes, abi::PRE_OUTPUT_RESULT_RECT_OFFSET + 12),
                ];
                Err(ClassicError::Input(format!(
                    "SMART_RENDER returned {error}; callbacks pre/checkout/output={callbacks:?}, result_rect={result_rect:?}, suite requests={:?}, handle allocations={:?}",
                    self.engine.suite_requests(),
                    self.engine.handle_allocations()
                )))
            }
            Err(LifecycleFailure::Selector { selector, error }) => {
                Err(ClassicError::Selector { selector, error })
            }
            Err(LifecycleFailure::GpuRenderNotPossible) => Err(ClassicError::Input(
                "SMART_PRE_RENDER did not set GPU_RENDER_POSSIBLE for the explicit OpenCL request"
                    .into(),
            )),
            Err(LifecycleFailure::InternalContract(message)) => Err(ClassicError::Input(format!(
                "internal GPU lifecycle contract failure: {message}"
            ))),
        }
    }
}
