#pragma once

namespace aexcompat::l2_detail {

// Behavioral probes of the installed production utility/inter callback tables.
bool verify_production_utility_callback_table();
bool verify_production_iterate_utility_callbacks();
bool verify_production_composite_rect_callback();
bool verify_production_gaussian_kernel_callback();
bool verify_redundant_param_checkin();
bool verify_checkout_param_beyond_table();
bool verify_pf_private_callbacks();

}  // namespace aexcompat::l2_detail
