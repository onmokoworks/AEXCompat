#pragma once

namespace aexcompat::pf_world_transform {

bool verify_legacy_fill_matte_callbacks();
bool verify_world_transform_blend();
bool verify_world_transform_convolve();
bool verify_bad_callback_param_contract();
bool verify_copy_world_clipping();
bool verify_copy_cpu_oracle();
bool verify_copy_foreign_world_gate();
bool verify_transform_world_foreign_operand(bool admitted);
bool verify_world_transform_affine();
bool verify_world_transform_transfer_mask();
bool verify_world_transform_composite_rect();

}  // namespace aexcompat::pf_world_transform
