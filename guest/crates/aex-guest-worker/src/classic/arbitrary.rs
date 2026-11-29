use aex_abi::x86_64_windows as abi;

use super::ClassicHost;
use super::abi_constants::{
    ARBITRARY_COPY_FUNC, ARBITRARY_DEFAULT_HANDLE_OFFSET, ARBITRARY_DISPOSE_FUNC,
    ARBITRARY_EXTRA_BYTES, ARBITRARY_EXTRA_DESTINATION_CELL_OFFSET,
    ARBITRARY_EXTRA_DESTINATION_POINTER_OFFSET, ARBITRARY_EXTRA_HANDLE_OFFSET,
    ARBITRARY_EXTRA_ID_OFFSET, ARBITRARY_EXTRA_REFCON_OFFSET, ARBITRARY_REFCON_OFFSET,
    ARBITRARY_VALUE_HANDLE_OFFSET, CMD_ARBITRARY_CALLBACK, PARAM_ARBITRARY_DATA, read_i16,
    read_u64, write_i16, write_i32, write_u64,
};
use super::diagnostics::{ClassicError, combine_failures, selector_guest_error};
/// A private copy of an arbitrary parameter's default, made through
/// `PF_Arbitrary_COPY_FUNC` for one render and disposed through
/// `PF_Arbitrary_DISPOSE_FUNC` when that render ends.
#[derive(Clone, Copy, Debug)]
pub(super) struct ArbitraryValue {
    pub(super) id: i16,
    pub(super) refcon: u64,
    pub(super) handle: u64,
    /// Guest address of the `PF_ParamDef` whose value slot holds `handle`.
    pub(super) definition: u64,
}

impl ClassicHost {
    fn arbitrary_extra(&mut self) -> Result<u64, ClassicError> {
        if let Some(extra) = self.arbitrary_extra {
            return Ok(extra);
        }
        let extra = self.engine.allocate(ARBITRARY_EXTRA_BYTES, 8)?;
        self.arbitrary_extra = Some(extra);
        Ok(extra)
    }

    /// Issues one `PF_Cmd_ARBITRARY_CALLBACK` with a freshly zeroed
    /// `PF_ArbParamsExtra` and returns the plug-in's error code.
    pub(super) fn call_arbitrary_callback(
        &mut self,
        which_function: i32,
        id: i16,
        refcon: u64,
        payload: &[(usize, u64)],
    ) -> Result<i32, ClassicError> {
        let extra = self.arbitrary_extra()?;
        let mut bytes = vec![0u8; ARBITRARY_EXTRA_BYTES];
        write_i32(
            &mut bytes,
            abi::ARB_EXTRA_WHICH_FUNCTION_OFFSET,
            which_function,
        );
        write_i16(&mut bytes, ARBITRARY_EXTRA_ID_OFFSET, id);
        write_u64(&mut bytes, ARBITRARY_EXTRA_REFCON_OFFSET, refcon);
        for (offset, value) in payload {
            write_u64(&mut bytes, *offset, *value);
        }
        self.engine.write(extra, &bytes)?;
        let error = self
            .engine
            .call_selector_win64(
                self.entry,
                [CMD_ARBITRARY_CALLBACK, self.input, self.output, 0, 0, extra],
            )
            .map_err(|source| selector_guest_error("ARBITRARY_CALLBACK", source))?;
        Ok(error as i32)
    }

    /// `PF_Arbitrary_COPY_FUNC`: duplicates `source` into a handle the render
    /// owns. A null or aliased destination is a contract failure, not a value.
    pub(super) fn copy_arbitrary_default(
        &mut self,
        id: i16,
        refcon: u64,
        source: u64,
    ) -> Result<u64, ClassicError> {
        let destination_cell =
            self.arbitrary_extra()? + ARBITRARY_EXTRA_DESTINATION_CELL_OFFSET as u64;
        let error = self.call_arbitrary_callback(
            ARBITRARY_COPY_FUNC,
            id,
            refcon,
            &[
                (ARBITRARY_EXTRA_HANDLE_OFFSET, source),
                (ARBITRARY_EXTRA_DESTINATION_POINTER_OFFSET, destination_cell),
            ],
        )?;
        if error != 0 {
            return Err(ClassicError::Arbitrary {
                operation: "COPY",
                id,
                message: format!("ARBITRARY_CALLBACK returned {error}"),
            });
        }
        let destination = self.read_guest_u64(destination_cell)?;
        if destination == 0 {
            return Err(ClassicError::Arbitrary {
                operation: "COPY",
                id,
                message: "plug-in returned a null destination handle".into(),
            });
        }
        if destination == source {
            return Err(ClassicError::Arbitrary {
                operation: "COPY",
                id,
                message: "plug-in returned the source handle instead of a copy".into(),
            });
        }
        Ok(destination)
    }

    /// `PF_Arbitrary_DISPOSE_FUNC` for one handle.
    fn dispose_arbitrary_handle(
        &mut self,
        id: i16,
        refcon: u64,
        handle: u64,
    ) -> Result<(), ClassicError> {
        let error = self.call_arbitrary_callback(
            ARBITRARY_DISPOSE_FUNC,
            id,
            refcon,
            &[(ARBITRARY_EXTRA_HANDLE_OFFSET, handle)],
        )?;
        if error != 0 {
            return Err(ClassicError::Arbitrary {
                operation: "DISPOSE",
                id,
                message: format!("ARBITRARY_CALLBACK returned {error}"),
            });
        }
        Ok(())
    }

    /// Disposes every render-owned value copy. Each slot is released exactly
    /// once whether or not its DISPOSE succeeds, and every failure is
    /// returned, in slot order, for the caller to record or report.
    pub(super) fn dispose_arbitrary_values(&mut self) -> Vec<ClassicError> {
        let mut failures = Vec::new();
        for value in std::mem::take(&mut self.arbitrary_values) {
            if let Err(error) = self.dispose_arbitrary_handle(value.id, value.refcon, value.handle)
            {
                failures.push(error);
            }
            if let Err(error) = self.engine.write_u64(
                value.definition + (abi::PARAM_U_OFFSET + ARBITRARY_VALUE_HANDLE_OFFSET) as u64,
                0,
            ) {
                failures.push(ClassicError::Guest(error));
            }
        }
        failures
    }

    /// Disposes every captured arbitrary default (minihost
    /// `dispose_arbitrary_defaults`): all slots are visited, each default slot
    /// is nulled whether or not its DISPOSE succeeded so it is never disposed
    /// twice, and the failures are reported together.
    pub(super) fn dispose_arbitrary_defaults(&mut self) -> Result<(), ClassicError> {
        let union = abi::PARAM_U_OFFSET;
        let owned = self
            .engine
            .parameters()
            .iter()
            .enumerate()
            .filter(|(_, parameter)| parameter.param_type == PARAM_ARBITRARY_DATA)
            .map(|(index, parameter)| {
                (
                    index,
                    read_i16(&parameter.bytes, union),
                    read_u64(&parameter.bytes, union + ARBITRARY_DEFAULT_HANDLE_OFFSET),
                    read_u64(&parameter.bytes, union + ARBITRARY_REFCON_OFFSET),
                )
            })
            .collect::<Vec<_>>();
        let mut failures = Vec::new();
        for (index, id, handle, refcon) in owned {
            if handle == 0 {
                continue;
            }
            if let Err(error) = self.dispose_arbitrary_handle(id, refcon, handle) {
                failures.push(error);
            }
            if let Some(parameter) = self.engine.parameters_mut().get_mut(index) {
                write_u64(
                    &mut parameter.bytes,
                    union + ARBITRARY_DEFAULT_HANDLE_OFFSET,
                    0,
                );
            }
        }
        combine_failures(failures)
    }
}
