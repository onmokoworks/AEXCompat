#pragma once

#include <cstdint>

#include "worker_effect_bootstrap.hpp"

// Build the production callback table in l2_main. The extracted behavioral
// probes use this same wiring, not a separately configured test table.
aexcompat::worker_runtime::effect_bootstrap::AbiHooks make_bootstrap_abi_hooks();

namespace aexcompat::l2_detail {
struct LegacyRect { int32_t left, top, right, bottom; };
}  // namespace aexcompat::l2_detail
