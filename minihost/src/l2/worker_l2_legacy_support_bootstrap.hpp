#pragma once

namespace aexcompat::l2_detail {

// Process-wide legacy Adobe support library initialization and teardown
// (U.dll, dvacore, COR/VAL/PF.dll, BEE BIB resolver, ARE raster painter).
// Extracted out of l2_main_support.inc (#1932).
void initialize_legacy_support_libraries();
bool teardown_cor_birth_sequence() noexcept;

}  // namespace aexcompat::l2_detail
