cmake_minimum_required(VERSION 3.20)

# Pin the MSVC diagnostic language before the compiler is probed (issue #657).
#
# With the Ninja generator, header dependencies are recovered by matching cl's
# `/showIncludes` lines against the `msvc_deps_prefix` CMake captured while
# probing the compiler. That prefix is localized: a configure run whose cl
# speaks Japanese records those bytes, and a later build whose cl speaks
# English (or the same words under a different console codepage) matches
# nothing. Ninja then records ZERO header dependencies per object and reports
# "no work to do" forever, so a header edit never rebuilds its dependents.
# The build directory keeps accumulating objects compiled against older
# headers while looking up to date, and the linked worker mixes them.
#
# That is not hypothetical: it produced a worker whose GLOBAL_SETUP dispatch
# access-violated for every AEX, and AviUtl2 registered zero filters (#651).
# `ninja -t deps` on that directory reported `#deps 0` for every object,
# including the ones rebuilt the same day.
#
# Setting VSLANG here fixes the language CMake probes; the launcher below fixes
# the language the build itself emits. Both are needed - they are separate
# processes with separate environments, and the failure is exactly the two
# disagreeing. An operator who has already chosen a language is left alone.
set(AEXCOMPAT_VSLANG "$ENV{VSLANG}")
string(STRIP "${AEXCOMPAT_VSLANG}" AEXCOMPAT_VSLANG)
# An operator's own value is honored, but only when it is a bare LCID: it is
# forwarded into every compile below, so anything else is replaced rather than
# passed through.
if(NOT AEXCOMPAT_VSLANG MATCHES "^[0-9]+$")
  set(AEXCOMPAT_VSLANG 1033)
endif()
set(ENV{VSLANG} "${AEXCOMPAT_VSLANG}")

project(AEXCompatMinihost LANGUAGES CXX)

# The build-time half of the pin: every compile runs through `cmake -E env`, so
# cl emits the same language whatever shell drives ninja. Without this, the
# prefix agrees only as long as configure and build happen to share a console.
#
# A launcher the operator already chose (ccache and friends) wins: replacing it
# would silently disable their tooling, and only this generator+compiler pair
# has the localization hazard to begin with.
#
# `AEXCOMPAT_COMPILE_CACHE` names a compiler cache (sccache, ccache) to run
# inside that pin rather than instead of it. CI passes it because the runner
# starts from a clean machine every run, so all 244 translation units here
# compile from scratch even on a branch that never touched minihost/src
# (#1501). Setting CMAKE_CXX_COMPILER_LAUNCHER from the command line would
# reach the same launcher slot, but it would take the VSLANG pin with it and
# bring back the #713/#708 locale corruption.
#
# The cache goes last so cl still sees the pinned environment: the chain runs
# `cmake -E env VSLANG=... <cache> cl ...`, and the cache inherits VSLANG from
# the environment `cmake -E env` just set. On a cache hit the stored stdout is
# replayed, so ninja still reads the `/showIncludes` notes it builds
# `deps = msvc` from. That is the property #942 found broken and this tree does
# not reproduce; `tools/verify-minihost-build-deps.ps1` is what decides, and it
# runs against this build directory in CI right after the build.
set(AEXCOMPAT_COMPILE_CACHE "" CACHE STRING
    "Compiler cache to run each compile through (e.g. sccache). Empty disables it.")
option(AEXCOMPAT_BUILD_TESTS
    "Build minihost standalone selftests and test fixtures" ON)
set(AEXCOMPAT_ENABLE_PCH "AUTO" CACHE STRING
    "Enable Precompiled Headers for aex_worker_runtime_core (AUTO, ON, OFF). AUTO enables PCH when AEXCOMPAT_COMPILE_CACHE is empty.")
set_property(CACHE AEXCOMPAT_ENABLE_PCH PROPERTY STRINGS AUTO ON OFF)

string(STRIP "${AEXCOMPAT_ENABLE_PCH}" AEXCOMPAT_ENABLE_PCH_NORMALIZED)
string(TOUPPER "${AEXCOMPAT_ENABLE_PCH_NORMALIZED}" AEXCOMPAT_ENABLE_PCH_NORMALIZED)
if(AEXCOMPAT_ENABLE_PCH_NORMALIZED STREQUAL "ON")
  set(AEXCOMPAT_USE_PCH ON)
elseif(AEXCOMPAT_ENABLE_PCH_NORMALIZED STREQUAL "OFF")
  set(AEXCOMPAT_USE_PCH OFF)
elseif(AEXCOMPAT_ENABLE_PCH_NORMALIZED STREQUAL "AUTO")
  if(AEXCOMPAT_COMPILE_CACHE)
    set(AEXCOMPAT_USE_PCH OFF)
  else()
    set(AEXCOMPAT_USE_PCH ON)
  endif()
else()
  message(FATAL_ERROR
    "Invalid AEXCOMPAT_ENABLE_PCH='${AEXCOMPAT_ENABLE_PCH}'. Expected AUTO, ON, or OFF.")
endif()
message(STATUS "aex_worker_runtime_core PCH: ${AEXCOMPAT_USE_PCH} (AEXCOMPAT_ENABLE_PCH=${AEXCOMPAT_ENABLE_PCH_NORMALIZED})")
if(MSVC AND CMAKE_GENERATOR MATCHES "Ninja" AND NOT CMAKE_CXX_COMPILER_LAUNCHER)
  set(CMAKE_CXX_COMPILER_LAUNCHER
      "${CMAKE_COMMAND}" -E env "VSLANG=${AEXCOMPAT_VSLANG}")
  if(AEXCOMPAT_COMPILE_CACHE)
    find_program(AEXCOMPAT_COMPILE_CACHE_PROGRAM "${AEXCOMPAT_COMPILE_CACHE}")
    # Fail rather than build uncached: a caller who asked for a cache and
    # silently did not get one would read the timings as "caching does not help
    # here" and draw the wrong conclusion.
    if(NOT AEXCOMPAT_COMPILE_CACHE_PROGRAM)
      message(FATAL_ERROR
              "AEXCOMPAT_COMPILE_CACHE=${AEXCOMPAT_COMPILE_CACHE} was not found on PATH")
    endif()
    list(APPEND CMAKE_CXX_COMPILER_LAUNCHER "${AEXCOMPAT_COMPILE_CACHE_PROGRAM}")
    message(STATUS "minihost compiles run through ${AEXCOMPAT_COMPILE_CACHE_PROGRAM}")
  endif()
elseif(AEXCOMPAT_COMPILE_CACHE)
  # The launcher slot is the only way in, and it exists only for Ninja/Makefile
  # generators. Saying so beats a silent no-op that looks like a cold cache.
  message(WARNING
          "AEXCOMPAT_COMPILE_CACHE=${AEXCOMPAT_COMPILE_CACHE} is ignored: it needs the "
          "Ninja generator with MSVC and an unset CMAKE_CXX_COMPILER_LAUNCHER")
endif()

# Read every source as UTF-8 instead of as the operator's code page (issue
# #713).
#
# Without this, cl reads a source with no BOM as the current code page. On a
# Japanese-locale Windows that is cp932, where 0x81-0x9F and 0xE0-0xFC are lead
# bytes: a UTF-8 character whose last byte is one of those, sitting immediately
# before a bare LF, pairs with the newline. The line comment then runs into the
# next line and the declaration there disappears. That removed a `constexpr`
# from worker_smart_dispatch.cpp and broke this build on a clean checkout
# (#708) - invisibly, because a CRLF working copy absorbs the lead byte and
# still ends the line, and because no CI job builds minihost.
#
# `/utf-8` also sets the execution charset. Nothing in `minihost/src` has a
# non-ASCII string or character literal - every non-ASCII byte is inside a
# comment - so no emitted bytes change; only how the compiler reads the file
# does. It also retires the C4819 warnings those comments produce.
if(MSVC)
  add_compile_options(/utf-8)
endif()

# Build provenance embedded in every worker (issue #649).
#
# The broker admits a locally built worker by comparing `minihost/src` mtimes
# against the worker's own. That comparison needs the sources to be present, so
# a worker shipped beside the plugin - with no repository around it - can only
# ever come back "indeterminate" and is refused. Recording what the worker was
# built from, in the worker, gives the broker something to judge that survives
# leaving the build tree behind.
#
# Resolved at configure time, so `CMAKE_CONFIGURE_DEPENDS` below re-runs it when
# HEAD moves - the same contract `guest/crates/aex-guest-worker/build.rs` gets
# from `cargo:rerun-if-changed`.
set(AEXCOMPAT_REPOSITORY_ROOT "${CMAKE_CURRENT_SOURCE_DIR}/..")
# `-DAEXCOMPAT_BUILD_REVISION=` as well as the environment variable, so pinning
# a release build does not depend on which one the operator reaches for.
if(NOT DEFINED AEXCOMPAT_BUILD_REVISION)
  set(AEXCOMPAT_BUILD_REVISION "$ENV{AEXCOMPAT_BUILD_REVISION}")
endif()
string(STRIP "${AEXCOMPAT_BUILD_REVISION}" AEXCOMPAT_BUILD_REVISION)
set(AEXCOMPAT_BUILD_DIRTY "0")

find_package(Git QUIET)
if(GIT_FOUND)
  if(AEXCOMPAT_BUILD_REVISION STREQUAL "")
    execute_process(
      COMMAND "${GIT_EXECUTABLE}" rev-parse --short=12 HEAD
      WORKING_DIRECTORY "${AEXCOMPAT_REPOSITORY_ROOT}"
      OUTPUT_VARIABLE AEXCOMPAT_BUILD_REVISION
      OUTPUT_STRIP_TRAILING_WHITESPACE
      ERROR_QUIET)
  endif()
  # Asked unconditionally, including when the revision was pinned: a pinned
  # revision does not make the tree clean, and the broker's own build script
  # asks unconditionally too. Recording "clean" on either side while the other
  # records "dirty" is the two halves disagreeing about the same tree.
  # Fails closed: a `git status` that could not run records dirty. Reading a
  # failed query as "clean" would let a modified tree assert an identity it has
  # not earned, and the broker's build script fails closed the same way.
  execute_process(
    COMMAND "${GIT_EXECUTABLE}" status --porcelain --untracked-files=no
    WORKING_DIRECTORY "${AEXCOMPAT_REPOSITORY_ROOT}"
    OUTPUT_VARIABLE AEXCOMPAT_GIT_STATUS
    RESULT_VARIABLE AEXCOMPAT_GIT_STATUS_RESULT
    OUTPUT_STRIP_TRAILING_WHITESPACE
    ERROR_QUIET)
  if(NOT AEXCOMPAT_GIT_STATUS_RESULT EQUAL 0 OR NOT AEXCOMPAT_GIT_STATUS STREQUAL "")
    set(AEXCOMPAT_BUILD_DIRTY "1")
  endif()
  # Re-configure when HEAD moves, so the worker's revision does not silently
  # fall behind the broker's. The branch ref matters most: committing on the
  # current branch rewrites `refs/heads/<branch>` and leaves `.git/HEAD`
  # untouched, so watching HEAD alone would miss every ordinary commit.
  execute_process(
    COMMAND "${GIT_EXECUTABLE}" symbolic-ref -q HEAD
    WORKING_DIRECTORY "${AEXCOMPAT_REPOSITORY_ROOT}"
    OUTPUT_VARIABLE AEXCOMPAT_GIT_BRANCH_REF
    OUTPUT_STRIP_TRAILING_WHITESPACE
    ERROR_QUIET)
  foreach(AEXCOMPAT_GIT_REF HEAD packed-refs "${AEXCOMPAT_GIT_BRANCH_REF}")
    if(AEXCOMPAT_GIT_REF STREQUAL "")
      continue()
    endif()
    execute_process(
      COMMAND "${GIT_EXECUTABLE}" rev-parse --git-path "${AEXCOMPAT_GIT_REF}"
      WORKING_DIRECTORY "${AEXCOMPAT_REPOSITORY_ROOT}"
      OUTPUT_VARIABLE AEXCOMPAT_GIT_REF_PATH
      OUTPUT_STRIP_TRAILING_WHITESPACE
      ERROR_QUIET)
    if(AEXCOMPAT_GIT_REF_PATH STREQUAL "")
      continue()
    endif()
    # `--git-path` answers relative to the repository root, while `if(EXISTS)`
    # resolves against the cmake process's own directory. Anchor it, or a
    # configure run started from anywhere else registers no dependency at all
    # and the revision then never refreshes.
    if(NOT IS_ABSOLUTE "${AEXCOMPAT_GIT_REF_PATH}")
      set(AEXCOMPAT_GIT_REF_PATH
          "${AEXCOMPAT_REPOSITORY_ROOT}/${AEXCOMPAT_GIT_REF_PATH}")
    endif()
    if(EXISTS "${AEXCOMPAT_GIT_REF_PATH}")
      set_property(DIRECTORY APPEND PROPERTY
        CMAKE_CONFIGURE_DEPENDS "${AEXCOMPAT_GIT_REF_PATH}")
    endif()
  endforeach()
endif()
# An unknown revision is not a failure: a source archive with no git around it
# still builds, and the broker treats "unknown" as "cannot identify" rather than
# as a match.
if(AEXCOMPAT_BUILD_REVISION STREQUAL "")
  set(AEXCOMPAT_BUILD_REVISION "unknown")
endif()
configure_file(
  "${CMAKE_CURRENT_SOURCE_DIR}/src/worker_build_provenance.hpp.in"
  "${CMAKE_CURRENT_BINARY_DIR}/worker_build_provenance.hpp"
  @ONLY)

add_library(aexcompat_trace_writer STATIC
  ../instruments/common/trace_writer.cpp
)
target_compile_features(aexcompat_trace_writer PUBLIC cxx_std_17)
target_include_directories(aexcompat_trace_writer PUBLIC
  ../instruments/common
)

set(AEXCOMPAT_MINIHOST_INCLUDE_DIRS
    src
    src/aegp
    src/pf
    src/smart
    src/gpu
    src/render
    src/params
    src/suites
    src/l2)

set(AEXCOMPAT_MINIHOST_CORE_SOURCES
    src/aex_string_table_impl.cpp
    src/l2_cli_dispatch.cpp
    src/l2_main.cpp
    src/native_stdout_guard.cpp
    src/runtime_module_audit.cpp
    src/strict_json.cpp
    src/worker_active_plugin_context.cpp
    src/worker_early_mode_bridge.cpp
    src/worker_effect_bootstrap.cpp
    src/worker_entry_admission.cpp
    src/worker_entry_bootstrap.cpp
    src/worker_entry_wiring.cpp
    src/worker_fixed_selftest_routing.cpp
    src/worker_invocation_orchestration.cpp
    src/worker_minidump_runtime.cpp
    src/worker_openmp_policy.cpp
    src/worker_report.cpp
    src/worker_request_parser.cpp
    src/worker_runtime_admission.cpp
    src/worker_selector_dispatch.cpp
    src/worker_selftest_dispatch.cpp
    src/worker_session.cpp
    src/worker_system_sound_suppression.cpp)

set(AEXCOMPAT_MINIHOST_AEGP_SOURCES
    src/aegp/worker_aegp_async_layer_runtime.cpp
    src/aegp/worker_aegp_command_suites.cpp
    src/aegp/worker_aegp_compat_selftests.cpp
    src/aegp/worker_aegp_compute_cache.cpp
    src/aegp/worker_aegp_entry_guard.cpp
    src/aegp/worker_aegp_external_render_runtime.cpp
    src/aegp/worker_aegp_host_selftests.cpp
    src/aegp/worker_aegp_init_execution.cpp
    src/aegp/worker_aegp_init_orchestration.cpp
    src/aegp/worker_aegp_init_report.cpp
    src/aegp/worker_aegp_init_runtime.cpp
    src/aegp/worker_aegp_item_render_runtime.cpp
    src/aegp/worker_aegp_layer_render_runtime.cpp
    src/aegp/worker_aegp_persistent_data_suite.cpp
    src/aegp/worker_aegp_pf_interface_suite.cpp
    src/aegp/worker_aegp_render_options.cpp
    src/aegp/worker_aegp_render_queue_suite.cpp
    src/aegp/worker_aegp_render_selftests.cpp
    src/aegp/worker_aegp_scene.cpp
    src/aegp/worker_aegp_scene_model.cpp
    src/aegp/worker_aegp_scene_runtime.cpp
    src/aegp/worker_aegp_scene_selftests.cpp
    src/aegp/worker_aegp_scene_streams.cpp
    src/aegp/worker_aegp_scene_transaction.cpp
    src/aegp/worker_aegp_staged_item_runtime.cpp
    src/aegp/worker_aegp_timeline_probe.cpp
    src/aegp/worker_aegp_utility_suite.cpp
    src/aegp/worker_aegp_world_selftests.cpp)

set(AEXCOMPAT_MINIHOST_PF_SOURCES
    src/pf/pf_cache_on_load_suite.cpp
    src/pf/worker_pf_adv_time_suite.cpp
    src/pf/worker_pf_ae_channel_runtime.cpp
    src/pf/worker_pf_ansi_runtime.cpp
    src/pf/worker_pf_color_selftests.cpp
    src/pf/worker_pf_effect_sequence_selftests.cpp
    src/pf/worker_pf_gaussian_kernel.cpp
    src/pf/worker_pf_helper_runtime.cpp
    src/pf/worker_pf_param_suites.cpp
    src/pf/worker_pf_path_runtime.cpp
    src/pf/worker_pf_path_selftests.cpp
    src/pf/worker_pf_pixel_data_suite.cpp
    src/pf/worker_pf_pixel_format_registry.cpp
    src/pf/worker_pf_private_callbacks.cpp
    src/pf/worker_pf_private_effect_suite.cpp
    src/pf/worker_pf_progress_info.cpp
    src/pf/worker_pf_sampling_runtime.cpp
    src/pf/worker_pf_state_runtime.cpp
    src/pf/worker_pf_suites.cpp
    src/pf/worker_pf_world_facade.cpp
    src/pf/worker_pf_world_suite.cpp
    src/pf/worker_pf_world_transform_runtime.cpp
    src/pf/worker_pf_world_transform_selftests.cpp)

set(AEXCOMPAT_MINIHOST_SMART_SOURCES
    src/smart/worker_smart_dispatch.cpp
    src/smart/worker_smart_execution.cpp
    src/smart/worker_smart_finalize.cpp
    src/smart/worker_smart_finalize_selftest.cpp
    src/smart/worker_smart_pr_gpu_host.cpp
    src/smart/worker_smart_render_runtime.cpp
    src/smart/worker_smart_report.cpp
    src/smart/worker_smart_runtime.cpp
    src/smart/worker_smart_setup.cpp
    src/smart/worker_smart_video_frames.cpp)

set(AEXCOMPAT_MINIHOST_GPU_SOURCES
    src/gpu/gpu_cuda_backend.cpp
    src/gpu/gpu_device_info_registry.cpp
    src/gpu/gpu_directx_backend.cpp
    src/gpu/gpu_memory_world_transport.cpp
    src/gpu/gpu_opencl_backend.cpp)

set(AEXCOMPAT_MINIHOST_RENDER_SOURCES
    src/render/render_lifecycle.cpp
    src/render/render_pixel_buffer.cpp
    src/render/render_pixel_transport.cpp
    src/render/render_subsystem.cpp
    src/render/worker_audio_execution.cpp
    src/render/worker_audio_session.cpp
    src/render/worker_classic_execution.cpp
    src/render/worker_classic_render_runtime.cpp
    src/render/worker_classic_report.cpp
    src/render/worker_classic_runtime.cpp
    src/render/worker_color_settings_runtime.cpp
    src/render/worker_color_settings_selftests.cpp
    src/render/worker_mask_keyframe_callbacks.cpp
    src/render/worker_mask_runtime.cpp
    src/render/worker_mask_runtime_callbacks.cpp
    src/render/worker_mask_selftests.cpp
    src/render/worker_mask_suite_tables.cpp
    src/render/worker_render_receipts.cpp
    src/render/worker_render_report.cpp
    src/render/worker_render_session.cpp
    src/render/worker_world_registry.cpp
    src/render/worker_world_safety.cpp)

set(AEXCOMPAT_MINIHOST_PARAMS_SOURCES
    src/params/parameter_animation_transport.cpp
    src/params/worker_custom_selftest_routing.cpp
    src/params/worker_param_checkout_runtime.cpp
    src/params/worker_parameter_default_selftest.cpp
    src/params/worker_parameter_execution.cpp
    src/params/worker_parameter_runtime.cpp
    src/params/worker_parameter_selftest_routing.cpp
    src/params/worker_parameter_selftests.cpp
    src/params/worker_ui_event_execution.cpp
    src/params/worker_ui_event_report.cpp)

set(AEXCOMPAT_MINIHOST_SUITES_SOURCES
    src/suites/extended_inter_memory.cpp
    src/suites/host_audio_runtime.cpp
    src/suites/suite_lease_tracker.cpp
    src/suites/worker_aefx_ace_suite.cpp
    src/suites/worker_bee_scene_facade.cpp
    src/suites/worker_cluster_effect_state.cpp
    src/suites/worker_cluster_manifest.cpp
    src/suites/worker_companion_manifest.cpp
    src/suites/worker_companion_runtime.cpp
    src/suites/worker_compute_cache_suite.cpp
    src/suites/worker_cor_ace_profile.cpp
    src/suites/worker_drawbot_runtime.cpp
    src/suites/worker_dynamic_suite_registry.cpp
    src/suites/worker_flt_blur_suite.cpp
    src/suites/worker_handle_runtime.cpp
    src/suites/worker_host_guard_selftests.cpp
    src/suites/worker_host_suite_catalog.cpp
    src/suites/worker_host_suite_router.cpp
    src/suites/worker_host_suite_wiring.cpp
    src/suites/worker_memory_fill_selftest.cpp
    src/suites/worker_suite_abi.cpp
    src/suites/worker_suite_call_slot_probe.cpp
    src/suites/worker_suite_registry.cpp)

set(AEXCOMPAT_MINIHOST_L2_SOURCES
    src/l2/l2_mode_execution.cpp
    src/l2/worker_l2_callback_selftests.cpp
    src/l2/worker_l2_discovery_session.cpp
    src/l2/worker_l2_entrypoint.cpp
    src/l2/worker_l2_legacy_support_bootstrap.cpp
    src/l2/worker_l2_payload_parsers.cpp
    src/l2/worker_l2_render_abi.cpp
    src/l2/worker_l2_render_runners.cpp
    src/l2/worker_l2_shared_helpers.cpp)

set(AEXCOMPAT_WORKER_RUNTIME_CORE_SOURCES
    ${AEXCOMPAT_MINIHOST_CORE_SOURCES}
    ${AEXCOMPAT_MINIHOST_AEGP_SOURCES}
    ${AEXCOMPAT_MINIHOST_PF_SOURCES}
    ${AEXCOMPAT_MINIHOST_SMART_SOURCES}
    ${AEXCOMPAT_MINIHOST_GPU_SOURCES}
    ${AEXCOMPAT_MINIHOST_RENDER_SOURCES}
    ${AEXCOMPAT_MINIHOST_PARAMS_SOURCES}
    ${AEXCOMPAT_MINIHOST_SUITES_SOURCES}
    ${AEXCOMPAT_MINIHOST_L2_SOURCES})

set_source_files_properties(src/aegp/worker_aegp_compute_cache.cpp
  PROPERTIES COMPILE_OPTIONS "/EHsc")
set_source_files_properties(src/l2_main.cpp PROPERTIES OBJECT_DEPENDS
  "${CMAKE_CURRENT_SOURCE_DIR}/src/l2_main_support.inc;${CMAKE_CURRENT_SOURCE_DIR}/src/l2_main_entry.inc")

# Keep a recorded "clean" honest. A configure run only re-runs when something in
# `CMAKE_CONFIGURE_DEPENDS` changes, so without this an edit after a clean
# configure leaves the worker asserting the commit it no longer matches - and
# that assertion is what admits it where no sources are present to check.
#
# Registered only when the tree was clean: a dirty build already records `1`, and
# a stale `1` can only over-restrict. So the reconfigure cost falls on clean
# builds - the release case, where being right is the point - and not on the
# edit-build loop, which is dirty by definition.
if(AEXCOMPAT_BUILD_DIRTY STREQUAL "0")
  foreach(AEXCOMPAT_PROVENANCE_SOURCE ${AEXCOMPAT_WORKER_RUNTIME_CORE_SOURCES})
    set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS
      "${CMAKE_CURRENT_SOURCE_DIR}/${AEXCOMPAT_PROVENANCE_SOURCE}")
  endforeach()
endif()

add_library(aex_worker_runtime_core OBJECT
  ${AEXCOMPAT_WORKER_RUNTIME_CORE_SOURCES}
  src/worker_target_kind.cpp
  src/worker_build_provenance.cpp)
target_compile_features(aex_worker_runtime_core PRIVATE cxx_std_17)
# Where the configured provenance header lands. Object-library sources are all
# linked into every worker, so each one carries the marker.
target_include_directories(aex_worker_runtime_core PRIVATE
  "${CMAKE_CURRENT_BINARY_DIR}"
  ${AEXCOMPAT_MINIHOST_INCLUDE_DIRS})
target_compile_definitions(aex_worker_runtime_core PRIVATE UNICODE _UNICODE WIN32_LEAN_AND_MEAN NOMINMAX AEXCOMPAT_COMPILE_AEGP_SCENE_CALLBACKS=1)
target_link_libraries(aex_worker_runtime_core PRIVATE aexcompat_trace_writer)
if(AEXCOMPAT_USE_PCH)
  target_precompile_headers(aex_worker_runtime_core PRIVATE
    <windows.h>
    <algorithm>
    <array>
    <atomic>
    <cctype>
    <cmath>
    <cstddef>
    <cstdint>
    <cstdio>
    <cstdlib>
    <cstring>
    <filesystem>
    <fstream>
    <functional>
    <limits>
    <map>
    <memory>
    <mutex>
    <optional>
    <sstream>
    <string>
    <string_view>
    <unordered_map>
    <utility>
    <vector>
  )
endif()

# One worker executable, one link step (issue #1495). It used to be three --
# aex_l2_worker, aex_render_worker, aex_smart_worker -- differing only by the
# Kind their five-line entry passed in. Building one of those targets
# recompiled the shared object but relinked only that target, so the other two
# silently stayed on the previous build and a sweep measured old code on the
# routes it did not name. Selecting the route at runtime removes the way to
# express a half-built set.
add_executable(aex_worker src/worker_main_entry.cpp $<TARGET_OBJECTS:aex_worker_runtime_core>)
target_compile_features(aex_worker PRIVATE cxx_std_17)
target_include_directories(aex_worker PRIVATE ${AEXCOMPAT_MINIHOST_INCLUDE_DIRS})
target_compile_definitions(aex_worker PRIVATE UNICODE _UNICODE WIN32_LEAN_AND_MEAN NOMINMAX)
target_link_libraries(aex_worker PRIVATE bcrypt aexcompat_trace_writer)

if(AEXCOMPAT_BUILD_TESTS)
  set_source_files_properties(
    ../tests/native/worker_aegp_compute_cache_selftest.cpp
    PROPERTIES COMPILE_OPTIONS "/EHsc")

  # Static archive over the core objects so standalone selftest / probe targets
  # link only the core objects they reference without recompiling minihost/src
  # per target (issue #1916). `aex_worker` still consumes
  # $<TARGET_OBJECTS:aex_worker_runtime_core> directly so every core object is
  # unconditionally linked into the worker binary.
  add_library(aex_worker_runtime_core_lib STATIC
    $<TARGET_OBJECTS:aex_worker_runtime_core>)
  target_link_libraries(aex_worker_runtime_core_lib PUBLIC
    bcrypt aexcompat_trace_writer)

  add_library(worker_unhandled_thread_fault_fixture SHARED
    ../tests/native/worker_unhandled_thread_fault_fixture.cpp)
  target_compile_features(worker_unhandled_thread_fault_fixture PRIVATE cxx_std_17)
  target_compile_definitions(worker_unhandled_thread_fault_fixture PRIVATE
    UNICODE _UNICODE WIN32_LEAN_AND_MEAN NOMINMAX)
  add_dependencies(aex_worker worker_unhandled_thread_fault_fixture)
  add_library(worker_discovery_handle_fixture MODULE
    ../tests/native/worker_discovery_handle_fixture.cpp
    ../tests/native/worker_discovery_handle_fixture.rc)
  target_compile_features(worker_discovery_handle_fixture PRIVATE cxx_std_17)
  target_include_directories(worker_discovery_handle_fixture PRIVATE ${AEXCOMPAT_MINIHOST_INCLUDE_DIRS})
  set_target_properties(worker_discovery_handle_fixture PROPERTIES PREFIX "" SUFFIX ".aex")
  add_dependencies(aex_worker worker_discovery_handle_fixture)

function(aexcompat_add_native_selftest target_name source_file)
  cmake_parse_arguments(PARSE_ARGV 2 ARG
    "NO_CORE_LIB;UNDEBUG;NO_WIN32_DEFS"
    ""
    "EXTRA_SOURCES;INCLUDE_DIRS;LINK_LIBRARIES;DEPENDS")
  if(ARG_UNPARSED_ARGUMENTS)
    message(FATAL_ERROR
      "aexcompat_add_native_selftest(${target_name}): unexpected arguments: ${ARG_UNPARSED_ARGUMENTS}")
  endif()
  if(ARG_KEYWORDS_MISSING_VALUES)
    message(FATAL_ERROR
      "aexcompat_add_native_selftest(${target_name}): keywords missing values: ${ARG_KEYWORDS_MISSING_VALUES}")
  endif()
  add_executable(${target_name} "${source_file}" ${ARG_EXTRA_SOURCES})
  target_compile_features(${target_name} PRIVATE cxx_std_17)
  target_include_directories(${target_name} PRIVATE ${AEXCOMPAT_MINIHOST_INCLUDE_DIRS} ${ARG_INCLUDE_DIRS})
  if(NOT ARG_NO_WIN32_DEFS)
    target_compile_definitions(${target_name} PRIVATE
      UNICODE _UNICODE WIN32_LEAN_AND_MEAN NOMINMAX)
  endif()
  if(ARG_UNDEBUG)
    target_compile_options(${target_name} PRIVATE /UNDEBUG)
  endif()
  if(NOT ARG_NO_CORE_LIB)
    target_link_libraries(${target_name} PRIVATE aex_worker_runtime_core_lib)
  endif()
  if(ARG_LINK_LIBRARIES)
    target_link_libraries(${target_name} PRIVATE ${ARG_LINK_LIBRARIES})
  endif()
  if(ARG_DEPENDS)
    add_dependencies(${target_name} ${ARG_DEPENDS})
  endif()
endfunction()

set(AEXCOMPAT_BUNDLED_SELFTEST_SOURCES)

function(aexcompat_add_bundled_selftest suite_name source_file)
  cmake_parse_arguments(PARSE_ARGV 2 ARG
    "UNDEBUG;NO_WIN32_DEFS"
    ""
    "")
  if(ARG_UNPARSED_ARGUMENTS)
    message(FATAL_ERROR
      "aexcompat_add_bundled_selftest(${suite_name}): unexpected arguments: ${ARG_UNPARSED_ARGUMENTS}")
  endif()
  if(ARG_KEYWORDS_MISSING_VALUES)
    message(FATAL_ERROR
      "aexcompat_add_bundled_selftest(${suite_name}): keywords missing values: ${ARG_KEYWORDS_MISSING_VALUES}")
  endif()
  set(_defs "AEXCOMPAT_SELFTEST_ENTRY=selftest_${suite_name}")
  if(NOT ARG_NO_WIN32_DEFS)
    list(APPEND _defs UNICODE _UNICODE WIN32_LEAN_AND_MEAN NOMINMAX)
  endif()
  set_source_files_properties("${source_file}" PROPERTIES
    COMPILE_DEFINITIONS "${_defs}")
  if(ARG_UNDEBUG)
    set_source_files_properties("${source_file}" PROPERTIES
      COMPILE_OPTIONS "/UNDEBUG")
  endif()
  list(APPEND AEXCOMPAT_BUNDLED_SELFTEST_SOURCES "${source_file}")
  set(AEXCOMPAT_BUNDLED_SELFTEST_SOURCES "${AEXCOMPAT_BUNDLED_SELFTEST_SOURCES}" PARENT_SCOPE)
endfunction()

aexcompat_add_bundled_selftest(worker_report_json_selftest
  ../tests/native/worker_report_json_selftest.cpp
  NO_WIN32_DEFS)

aexcompat_add_bundled_selftest(l2_mode_execution_selftest
  ../tests/native/l2_mode_execution_selftest.cpp
  NO_WIN32_DEFS UNDEBUG)

aexcompat_add_bundled_selftest(worker_temporal_checkout_report_selftest
  ../tests/native/worker_temporal_checkout_report_selftest.cpp
  NO_WIN32_DEFS)

aexcompat_add_bundled_selftest(worker_pf_ansi_diagnostics_selftest
  ../tests/native/worker_pf_ansi_diagnostics_selftest.cpp)

aexcompat_add_bundled_selftest(worker_classic_suite_report_selftest
  ../tests/native/worker_classic_suite_report_selftest.cpp)

aexcompat_add_bundled_selftest(worker_cluster_effect_state_selftest
  ../tests/native/worker_cluster_effect_state_selftest.cpp)

aexcompat_add_bundled_selftest(worker_suite_registry_selftest
  ../tests/native/worker_suite_registry_selftest.cpp)

aexcompat_add_native_selftest(worker_aegp_compute_cache_selftest
  ../tests/native/worker_aegp_compute_cache_selftest.cpp
  UNDEBUG)

add_library(worker_session_detach_fixture SHARED
  ../tests/native/worker_session_detach_fixture.cpp)
add_library(worker_independent_case_fixture MODULE
  ../tests/native/worker_independent_case_fixture.cpp
  ../tests/native/worker_discovery_handle_fixture.rc)
target_include_directories(worker_independent_case_fixture PRIVATE ${AEXCOMPAT_MINIHOST_INCLUDE_DIRS})
target_compile_features(worker_independent_case_fixture PRIVATE cxx_std_17)
set_target_properties(worker_independent_case_fixture PROPERTIES PREFIX "" SUFFIX ".aex")
add_library(worker_independent_smart_fixture MODULE
  ../tests/native/worker_independent_case_fixture.cpp
  ../tests/native/worker_discovery_handle_fixture.rc)
target_include_directories(worker_independent_smart_fixture PRIVATE ${AEXCOMPAT_MINIHOST_INCLUDE_DIRS})
target_compile_features(worker_independent_smart_fixture PRIVATE cxx_std_17)
target_compile_definitions(worker_independent_smart_fixture PRIVATE INDEPENDENT_SMART_FIXTURE)
set_target_properties(worker_independent_smart_fixture PROPERTIES PREFIX "" SUFFIX ".aex")
target_compile_features(worker_session_detach_fixture PRIVATE cxx_std_17)
target_compile_definitions(worker_session_detach_fixture PRIVATE
  UNICODE _UNICODE WIN32_LEAN_AND_MEAN NOMINMAX)

aexcompat_add_native_selftest(worker_session_contained_exit_selftest
  ../tests/native/worker_session_contained_exit_selftest.cpp
  UNDEBUG)

aexcompat_add_bundled_selftest(worker_aegp_scene_model_selftest
  ../tests/native/worker_aegp_scene_model_selftest.cpp
  UNDEBUG)

aexcompat_add_native_selftest(worker_aegp_entry_guard_selftest
  ../tests/native/worker_aegp_entry_guard_selftest.cpp
  UNDEBUG)

aexcompat_add_bundled_selftest(aex_string_table_selftest
  ../tests/native/aex_string_table_selftest.cpp)

aexcompat_add_bundled_selftest(worker_active_plugin_context_selftest
  ../tests/native/worker_active_plugin_context_selftest.cpp)

aexcompat_add_bundled_selftest(extended_inter_memory_selftest
  ../tests/native/extended_inter_memory_selftest.cpp
  NO_WIN32_DEFS)

aexcompat_add_native_selftest(worker_param_checkout_time_selftest
  ../tests/native/worker_param_checkout_time_selftest.cpp)

aexcompat_add_native_selftest(worker_pf_sampling_wiring_selftest
  ../tests/native/worker_pf_sampling_wiring_selftest.cpp)

aexcompat_add_bundled_selftest(worker_cross_thread_dispatch_world_selftest
  ../tests/native/worker_cross_thread_dispatch_world_selftest.cpp)

aexcompat_add_bundled_selftest(worker_pf_bad_callback_param_selftest
  ../tests/native/worker_pf_bad_callback_param_selftest.cpp)

aexcompat_add_native_selftest(worker_aegp_pf_matte_selftest
  ../tests/native/worker_aegp_pf_matte_selftest.cpp)

aexcompat_add_native_selftest(worker_legacy_new_world_flags_selftest
  ../tests/native/worker_legacy_new_world_flags_selftest.cpp)

aexcompat_add_native_selftest(worker_world_reclamation_selftest
  ../tests/native/worker_world_reclamation_selftest.cpp)

aexcompat_add_bundled_selftest(worker_classic_execution_selftest
  ../tests/native/worker_classic_execution_selftest.cpp)

aexcompat_add_bundled_selftest(worker_output_coverage_selftest
  ../tests/native/worker_output_coverage_selftest.cpp)

aexcompat_add_bundled_selftest(host_audio_runtime_selftest
  ../tests/native/host_audio_runtime_selftest.cpp)

aexcompat_add_bundled_selftest(worker_effect_bootstrap_timing_selftest
  ../tests/native/worker_effect_bootstrap_timing_selftest.cpp)

aexcompat_add_bundled_selftest(worker_render_lifecycle_selftest
  ../tests/native/worker_render_lifecycle_selftest.cpp)

aexcompat_add_bundled_selftest(worker_classic_runtime_selftest
  ../tests/native/worker_classic_runtime_selftest.cpp)

aexcompat_add_native_selftest(worker_handle_runtime_selftest
  ../tests/native/worker_handle_runtime_selftest.cpp)

aexcompat_add_bundled_selftest(worker_openmp_policy_selftest
  ../tests/native/worker_openmp_policy_selftest.cpp)

aexcompat_add_bundled_selftest(worker_legacy_support_init_selftest
  ../tests/native/worker_legacy_support_init_selftest.cpp)

aexcompat_add_bundled_selftest(worker_dvacore_main_thread_selftest
  ../tests/native/worker_dvacore_main_thread_selftest.cpp
  NO_WIN32_DEFS)

aexcompat_add_bundled_selftest(worker_bee_bib_installer_selftest
  ../tests/native/worker_bee_bib_installer_selftest.cpp)

aexcompat_add_bundled_selftest(worker_sweetpea_bootstrap_selftest
  ../tests/native/worker_sweetpea_bootstrap_selftest.cpp)

aexcompat_add_bundled_selftest(worker_aegp_init_runtime_selftest
  ../tests/native/worker_aegp_init_runtime_selftest.cpp)

aexcompat_add_bundled_selftest(worker_aegp_register_suite_selftest
  ../tests/native/worker_aegp_register_suite_selftest.cpp
  UNDEBUG)

add_library(worker_dynamic_suite_companion_fixture SHARED
  ../tests/native/worker_dynamic_suite_companion_fixture.cpp)
add_library(worker_dynamic_suite_consumer_fixture SHARED
  ../tests/native/worker_dynamic_suite_consumer_fixture.cpp)
target_compile_features(worker_dynamic_suite_companion_fixture PRIVATE cxx_std_17)
target_compile_features(worker_dynamic_suite_consumer_fixture PRIVATE cxx_std_17)
target_compile_definitions(worker_dynamic_suite_companion_fixture PRIVATE
  UNICODE _UNICODE WIN32_LEAN_AND_MEAN NOMINMAX)
target_compile_definitions(worker_dynamic_suite_consumer_fixture PRIVATE
  UNICODE _UNICODE WIN32_LEAN_AND_MEAN NOMINMAX)
target_include_directories(worker_dynamic_suite_companion_fixture PRIVATE
  ../tests/native)
target_include_directories(worker_dynamic_suite_consumer_fixture PRIVATE
  ../tests/native)
aexcompat_add_native_selftest(worker_dynamic_suite_registry_selftest
  ../tests/native/worker_dynamic_suite_registry_selftest.cpp
  UNDEBUG
  INCLUDE_DIRS ../tests/native
  DEPENDS worker_dynamic_suite_companion_fixture worker_dynamic_suite_consumer_fixture)

aexcompat_add_bundled_selftest(worker_companion_manifest_selftest
  ../tests/native/worker_companion_manifest_selftest.cpp
  UNDEBUG)

add_executable(aex_native_selftests
  ../tests/native/aex_native_selftests_main.cpp
  ${AEXCOMPAT_BUNDLED_SELFTEST_SOURCES})
target_compile_features(aex_native_selftests PRIVATE cxx_std_17)
target_include_directories(aex_native_selftests PRIVATE ${AEXCOMPAT_MINIHOST_INCLUDE_DIRS})
target_link_libraries(aex_native_selftests PRIVATE aex_worker_runtime_core_lib)

aexcompat_add_native_selftest(worker_cluster_manifest_path_probe
  ../tests/native/worker_cluster_manifest_path_probe.cpp)

foreach(count 1025 1623 4096 4097)
  add_library(worker_many_parameters_${count} MODULE
    ../tests/native/worker_many_parameters_fixture.cpp
    ../tests/native/worker_discovery_handle_fixture.rc)
  target_include_directories(worker_many_parameters_${count} PRIVATE ${AEXCOMPAT_MINIHOST_INCLUDE_DIRS})
  target_compile_features(worker_many_parameters_${count} PRIVATE cxx_std_17)
  target_compile_definitions(worker_many_parameters_${count} PRIVATE MANY_PARAMETER_COUNT=${count})
  set_target_properties(worker_many_parameters_${count} PROPERTIES PREFIX "" SUFFIX ".aex")
endforeach()

add_library(worker_declared_defaults_fixture MODULE ../tests/native/worker_declared_defaults_fixture.cpp ../tests/native/worker_discovery_handle_fixture.rc)
target_include_directories(worker_declared_defaults_fixture PRIVATE ${AEXCOMPAT_MINIHOST_INCLUDE_DIRS})
target_compile_features(worker_declared_defaults_fixture PRIVATE cxx_std_17)
set_target_properties(worker_declared_defaults_fixture PROPERTIES PREFIX "" SUFFIX ".aex")

add_library(worker_non_smart_fixture MODULE ../tests/native/worker_non_smart_fixture.cpp ../tests/native/worker_discovery_handle_fixture.rc)
target_include_directories(worker_non_smart_fixture PRIVATE ${AEXCOMPAT_MINIHOST_INCLUDE_DIRS})
target_compile_features(worker_non_smart_fixture PRIVATE cxx_std_17)
set_target_properties(worker_non_smart_fixture PROPERTIES PREFIX "" SUFFIX ".aex")
add_library(worker_non_smart_params_error_fixture MODULE ../tests/native/worker_non_smart_fixture.cpp ../tests/native/worker_discovery_handle_fixture.rc)
target_include_directories(worker_non_smart_params_error_fixture PRIVATE ${AEXCOMPAT_MINIHOST_INCLUDE_DIRS})
target_compile_features(worker_non_smart_params_error_fixture PRIVATE cxx_std_17)
target_compile_definitions(worker_non_smart_params_error_fixture PRIVATE AEXCOMPAT_FIXTURE_PARAMS_ERROR=4)
set_target_properties(worker_non_smart_params_error_fixture PROPERTIES PREFIX "" SUFFIX ".aex")
endif()
