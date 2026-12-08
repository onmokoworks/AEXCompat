#include "worker_pf_suites_internal.hpp"
#include "worker_callback_diagnostics.hpp"
#include "worker_extended_diag.hpp"
#include "worker_pf_private_callbacks.hpp"
#include "worker_pf_sampling_runtime.hpp"
#include "worker_world_registry.hpp"
#include "worker_world_safety.hpp"

#ifdef _WIN32
#include "worker_active_plugin_context.hpp"
#include <windows.h>
#endif

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <limits>
#include <iostream>
#include <mutex>
#include <stdexcept>
#include <string>
#include <system_error>
#include <thread>
#include <type_traits>
#include <unordered_map>
#include <vector>

using aexcompat::world_safety::DispatchWorldFormat;
using aexcompat::world_safety::DispatchWorldFormatScope;
using aexcompat::world_safety::kEffectWorldSize;
using aexcompat::world_safety::bounded_argb8_world;

namespace {

constexpr int32_t kPfErrInternalStructDamaged = 512;
constexpr int32_t kPfErrBadCallbackParam = 516;
constexpr uint32_t kMaxIterateWorkers = 16;
constexpr uint64_t kParallelIterateMinPixels = 4096;

thread_local int32_t g_iterate_nesting_depth = 0;
// Self-test hook: when >= 0, fail helper-thread creation after spawning this
// many threads so verify_iterate_suites() can deterministically exercise
// thread-creation failure fallback and join-before-return.
int32_t g_iterate_test_fail_spawn_after = -1;

struct IterateNestingGuard {
  int32_t previous{};
  explicit IterateNestingGuard(int32_t next) noexcept
      : previous(g_iterate_nesting_depth) {
    g_iterate_nesting_depth = next;
  }
  ~IterateNestingGuard() noexcept { g_iterate_nesting_depth = previous; }
  IterateNestingGuard(const IterateNestingGuard&) = delete;
  IterateNestingGuard& operator=(const IterateNestingGuard&) = delete;
};

struct WorkerThreadGroup {
  std::atomic<bool>& stop_requested;
  std::vector<std::thread> threads;

  explicit WorkerThreadGroup(std::atomic<bool>& stop) noexcept
      : stop_requested(stop) {}

  void join_all() noexcept {
    for (auto& worker : threads) {
      if (worker.joinable()) worker.join();
    }
    threads.clear();
  }

  ~WorkerThreadGroup() noexcept {
    stop_requested.store(true, std::memory_order_release);
    join_all();
  }

  WorkerThreadGroup(const WorkerThreadGroup&) = delete;
  WorkerThreadGroup& operator=(const WorkerThreadGroup&) = delete;
};

bool compute_walk_byte_span(const unsigned char* base, int32_t rowbytes,
                            int32_t pixel_bytes, const LegacyRect& bounds,
                            uintptr_t& begin_addr, uintptr_t& end_addr) noexcept {
  if (!base || rowbytes <= 0 || pixel_bytes <= 0 ||
      bounds.left < 0 || bounds.top < 0 ||
      bounds.right <= bounds.left || bounds.bottom <= bounds.top) {
    return false;
  }
  const uint64_t row_bytes_u64 = static_cast<uint64_t>(rowbytes);
  const uint64_t min_row_bytes =
      static_cast<uint64_t>(bounds.right) * static_cast<uint64_t>(pixel_bytes);
  if (row_bytes_u64 < min_row_bytes) return false;
  const uint64_t start_offset =
      static_cast<uint64_t>(bounds.top) * row_bytes_u64 +
      static_cast<uint64_t>(bounds.left) * static_cast<uint64_t>(pixel_bytes);
  const uint64_t end_offset =
      static_cast<uint64_t>(bounds.bottom - 1) * row_bytes_u64 + min_row_bytes;
  if (end_offset < start_offset) return false;
  const uintptr_t base_addr = reinterpret_cast<uintptr_t>(base);
  if (start_offset > std::numeric_limits<uintptr_t>::max() - base_addr ||
      end_offset > std::numeric_limits<uintptr_t>::max() - base_addr) {
    return false;
  }
  begin_addr = base_addr + static_cast<uintptr_t>(start_offset);
  end_addr = base_addr + static_cast<uintptr_t>(end_offset);
  return begin_addr < end_addr;
}

bool iterate_buffers_safe_for_parallel(bool has_source,
                                       const unsigned char* source,
                                       int32_t source_rowbytes,
                                       const unsigned char* destination,
                                       int32_t destination_rowbytes,
                                       int32_t pixel_bytes,
                                       const LegacyRect& bounds) noexcept {
  uintptr_t dst_begin{}, dst_end{};
  if (!compute_walk_byte_span(destination, destination_rowbytes, pixel_bytes,
                              bounds, dst_begin, dst_end)) {
    return false;
  }
  if (!has_source) return true;
  if (source == destination && source_rowbytes == destination_rowbytes) {
    return true;
  }
  uintptr_t src_begin{}, src_end{};
  if (!compute_walk_byte_span(source, source_rowbytes, pixel_bytes, bounds,
                              src_begin, src_end)) {
    return false;
  }
  return src_end <= dst_begin || dst_end <= src_begin;
}

uint32_t compute_iterate_worker_count(int32_t rows, int32_t cols) noexcept {
  if (rows < 2 || cols <= 0) return 1;
  const uint64_t total_pixels =
      static_cast<uint64_t>(rows) * static_cast<uint64_t>(cols);
  if (total_pixels < kParallelIterateMinPixels) return 1;
  const uint32_t hw = std::thread::hardware_concurrency();
  if (hw <= 1) return 1;
  return std::min<uint32_t>({hw, kMaxIterateWorkers, static_cast<uint32_t>(rows)});
}

int32_t run_iterate_row_seh(int32_t y, int32_t left, int32_t right,
                            int32_t pixel_bytes, bool has_source,
                            unsigned char* source, int32_t source_rowbytes,
                            unsigned char* destination,
                            int32_t destination_rowbytes, void* refcon,
                            IteratePixelRaw pixel_function) {
#ifdef _WIN32
  constexpr unsigned long kMsvcCppExceptionCode = 0xE06D7363UL;
  __try {
#endif
    unsigned char* dst_row =
        destination + static_cast<std::size_t>(y) * destination_rowbytes;
    unsigned char* src_row = has_source
        ? source + static_cast<std::size_t>(y) * source_rowbytes
        : nullptr;
    for (int32_t x = left; x < right; ++x) {
      const std::size_t x_offset = static_cast<std::size_t>(x) * pixel_bytes;
      void* destination_pixel = dst_row + x_offset;
      void* source_pixel = has_source ? static_cast<void*>(src_row + x_offset)
                                      : destination_pixel;
      const int32_t error =
          pixel_function(refcon, x, y, source_pixel, destination_pixel);
      if (error != 0) return error;
    }
    return 0;
#ifdef _WIN32
  } __except (GetExceptionCode() == kMsvcCppExceptionCode
                  ? EXCEPTION_CONTINUE_SEARCH
                  : EXCEPTION_EXECUTE_HANDLER) {
    return kPfErrInternalStructDamaged;
  }
#endif
}

int32_t run_iterate_row_guarded(int32_t y, int32_t left, int32_t right,
                                int32_t pixel_bytes, bool has_source,
                                unsigned char* source, int32_t source_rowbytes,
                                unsigned char* destination,
                                int32_t destination_rowbytes, void* refcon,
                                IteratePixelRaw pixel_function) noexcept {
  try {
    return run_iterate_row_seh(y, left, right, pixel_bytes, has_source, source,
                               source_rowbytes, destination,
                               destination_rowbytes, refcon, pixel_function);
  } catch (...) {
    return kPfErrInternalStructDamaged;
  }
}
constexpr int32_t kPixelFormatArgb32 = 1650946657;
using aexcompat::world_registry::kPixelFormatArgb64;
using aexcompat::world_registry::kPixelFormatArgb128;
constexpr uint64_t kMaxAsyncReceiptBytes = 64ULL * 1024 * 1024;
constexpr std::size_t kInSize = 408;
constexpr std::size_t kInEffectRef = 184;
constexpr std::size_t kUtilsSize = 552;
constexpr std::size_t kUtilsFill = 72;
constexpr std::size_t kUtilsPremultiply = 96;
constexpr std::size_t kUtilsPremultiplyColor = 104;
constexpr std::size_t kUtilsFill16 = 488;
constexpr std::size_t kUtilsPremultiplyColor16 = 496;

PfHostContext g_pf_host{};
bool g_pf_host_configured{};

int32_t finish_callback(aexcompat::callback_diagnostics::Callback callback, int32_t result,
                        aexcompat::callback_diagnostics::Reason reason =
                            aexcompat::callback_diagnostics::Reason::None) {
  aexcompat::callback_diagnostics::record(callback, result, reason);
  if (aexcompat::l2_detail::extended_diag_enabled()) {
    std::cerr << "extended_diag:"
              << aexcompat::callback_diagnostics::CALLBACK_NAMES[
                     static_cast<std::size_t>(callback)]
              << " -> " << result;
    if (result != 0)
      std::cerr << " ("
                << aexcompat::callback_diagnostics::REASON_NAMES[
                       static_cast<std::size_t>(reason)]
                << ')';
    std::cerr << '\n' << std::flush;
  }
  return result;
}

bool resolve_world(void* world, int32_t pixel_bytes, unsigned char*& pixels,
                   int32_t& rowbytes, int32_t& width, int32_t& height) {
  return g_pf_host_configured && g_pf_host.hooks.resolve_world &&
      g_pf_host.hooks.resolve_world(world, pixel_bytes, pixels, rowbytes, width, height);
}

bool resolve_dispatch_world_format(const void* world, DispatchWorldFormat& result) {
  return g_pf_host_configured && g_pf_host.hooks.resolve_dispatch_world_format &&
      g_pf_host.hooks.resolve_dispatch_world_format(world, result);
}

const char* pixel_format() {
  return g_pf_host_configured && g_pf_host.hooks.pixel_format
      ? g_pf_host.hooks.pixel_format() : "";
}

bool set_pixel_format(const char* value) {
  return g_pf_host_configured && g_pf_host.hooks.set_pixel_format &&
      g_pf_host.hooks.set_pixel_format(value);
}

int32_t acquire_host_suite(const char* name, int32_t version, const void** suite) {
  if (!suite) return kPfErrBadCallbackParam;
  *suite = nullptr;
  return g_pf_host_configured && g_pf_host.hooks.acquire_suite
      ? g_pf_host.hooks.acquire_suite(name, version, suite) : kPfErrBadCallbackParam;
}

int32_t release_host_suite(const char* name, int32_t version) {
  return g_pf_host_configured && g_pf_host.hooks.release_suite
      ? g_pf_host.hooks.release_suite(name, version) : kPfErrBadCallbackParam;
}

bool normalize_legacy_rect(const LegacyRect* requested, int32_t width, int32_t height,
                           LegacyRect& result) {
  if (width <= 0 || height <= 0) return false;
  result = requested ? *requested : LegacyRect{0, 0, width, height};
  return result.left >= 0 && result.top >= 0 && result.right >= result.left &&
      result.bottom >= result.top && result.right <= width && result.bottom <= height;
}

bool clip_legacy_rect(const LegacyRect* requested, int32_t width, int32_t height,
                      LegacyRect& result) {
  if (width <= 0 || height <= 0) return false;
  const LegacyRect candidate = requested ? *requested : LegacyRect{0, 0, width, height};
  result.left = std::clamp(candidate.left, 0, width);
  result.top = std::clamp(candidate.top, 0, height);
  result.right = std::clamp(candidate.right, result.left, width);
  result.bottom = std::clamp(candidate.bottom, result.top, height);
  return true;
}

template <typename T, std::size_t N>
T read(const std::array<std::byte, N>& bytes, std::size_t offset) {
  T value{};
  if (offset > N || sizeof(value) > N - offset) return value;
  std::memcpy(&value, bytes.data() + offset, sizeof(value));
  return value;
}

template <typename T, std::size_t N>
void write(std::array<std::byte, N>& bytes, std::size_t offset, T value) {
  if (offset > N || sizeof(value) > N - offset) return;
  std::memcpy(bytes.data() + offset, &value, sizeof(value));
}

}  // namespace

namespace {

struct ColorValues { double r, g, b; };
struct HlsValues { double h, l, s; };

bool finite3(double a, double b, double c) {
  return std::isfinite(a) && std::isfinite(b) && std::isfinite(c);
}

double color_from_fixed(PfFixed value) {
  return static_cast<double>(value) / 65536.0;
}

HlsValues rgb_to_hls_values(const ColorValues& c) {
  const double hi = (std::max)({c.r, c.g, c.b});
  const double lo = (std::min)({c.r, c.g, c.b});
  const double l = (hi + lo) * 0.5;
  if (hi == lo) return {0.0, l, 0.0};
  const double d = hi - lo;
  const double denominator = l <= 0.5 ? hi + lo : 2.0 - hi - lo;
  const double s = denominator == 0.0 ? 0.0 : d / denominator;
  double h = c.r == hi ? (c.g - c.b) / d
           : c.g == hi ? 2.0 + (c.b - c.r) / d
                        : 4.0 + (c.r - c.g) / d;
  h /= 6.0;
  h -= std::floor(h);
  return {h, l, s};
}

double hls_component(double p, double q, double t) {
  t -= std::floor(t);
  if (t < 1.0 / 6.0) return p + (q - p) * 6.0 * t;
  if (t < 0.5) return q;
  if (t < 2.0 / 3.0) return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
  return p;
}

ColorValues hls_to_rgb_values(const HlsValues& hls) {
  if (hls.s == 0.0) return {hls.l, hls.l, hls.l};
  const double q = hls.l < 0.5 ? hls.l * (1.0 + hls.s)
                               : hls.l + hls.s - hls.l * hls.s;
  const double p = 2.0 * hls.l - q;
  return {hls_component(p, q, hls.h + 1.0 / 3.0), hls_component(p, q, hls.h),
          hls_component(p, q, hls.h - 1.0 / 3.0)};
}

ColorValues rgb_to_yiq_values(const ColorValues& c) {
  return {0.2989 * c.r + 0.5866 * c.g + 0.1144 * c.b,
          0.5959 * c.r - 0.2741 * c.g - 0.3218 * c.b,
          0.2113 * c.r - 0.5227 * c.g + 0.3113 * c.b};
}

ColorValues yiq_to_rgb_values(const ColorValues& c) {
  return {c.r + 0.9562 * c.g + 0.6210 * c.b,
          c.r - 0.2717 * c.g - 0.6485 * c.b,
          c.r - 1.1053 * c.g + 1.7020 * c.b};
}

template <class Pixel> struct ColorPixelTraits;
template <> struct ColorPixelTraits<PfPixel8> {
  static ColorValues read(const PfPixel8& p) {
    return {p.red / 255.0, p.green / 255.0, p.blue / 255.0};
  }
  static void write(PfPixel8& p, const ColorValues& c) {
    auto channel = [](double value) {
      return static_cast<uint8_t>(std::lround(
          (std::max)(0.0, (std::min)(1.0, value)) * 255.0));
    };
    p.red = channel(c.r); p.green = channel(c.g); p.blue = channel(c.b);
  }
  static constexpr double scale = 255.0;
};
template <> struct ColorPixelTraits<PfPixel16> {
  static ColorValues read(const PfPixel16& p) {
    return {p.red / 32768.0, p.green / 32768.0, p.blue / 32768.0};
  }
  static void write(PfPixel16& p, const ColorValues& c) {
    auto channel = [](double value) {
      return static_cast<uint16_t>(std::lround(
          (std::max)(0.0, (std::min)(1.0, value)) * 32768.0));
    };
    p.red = channel(c.r); p.green = channel(c.g); p.blue = channel(c.b);
  }
  static constexpr double scale = 32768.0;
};
template <> struct ColorPixelTraits<PfPixelFloat> {
  static ColorValues read(const PfPixelFloat& p) { return {p.red, p.green, p.blue}; }
  static void write(PfPixelFloat& p, const ColorValues& c) {
    p.red = static_cast<float>(c.r);
    p.green = static_cast<float>(c.g);
    p.blue = static_cast<float>(c.b);
  }
  static constexpr double scale = 1.0;
};

template <class Pixel> int32_t __cdecl color_rgb_to_hls(
    void*, Pixel* rgb, PfFixedTriple out) {
  if (!rgb || !out) return kPfErrBadCallbackParam;
  const ColorValues c = ColorPixelTraits<Pixel>::read(*rgb);
  if (!finite3(c.r, c.g, c.b)) return kPfErrBadCallbackParam;
  const HlsValues hls = rgb_to_hls_values(c);
  if (!finite3(hls.h, hls.l, hls.s)) return kPfErrBadCallbackParam;
  PfFixed result[3]{pf_color_to_fixed(hls.h * 360.0), pf_color_to_fixed(hls.l),
                    pf_color_to_fixed(hls.s)};
  std::memcpy(out, result, sizeof(result));
  return 0;
}

template <class Pixel> int32_t __cdecl color_hls_to_rgb(
    void*, PfFixedTriple in, Pixel* rgb) {
  if (!in || !rgb) return kPfErrBadCallbackParam;
  const HlsValues hls{color_from_fixed(in[0]) / 360.0, color_from_fixed(in[1]),
                      color_from_fixed(in[2])};
  const ColorValues c = hls_to_rgb_values(hls);
  if (!finite3(c.r, c.g, c.b)) return kPfErrBadCallbackParam;
  ColorPixelTraits<Pixel>::write(*rgb, c);
  return 0;
}

template <class Pixel> int32_t __cdecl color_rgb_to_yiq(
    void*, Pixel* rgb, PfFixedTriple out) {
  if (!rgb || !out) return kPfErrBadCallbackParam;
  const ColorValues c = ColorPixelTraits<Pixel>::read(*rgb);
  if (!finite3(c.r, c.g, c.b)) return kPfErrBadCallbackParam;
  const ColorValues yiq = rgb_to_yiq_values(c);
  PfFixed result[3]{pf_color_to_fixed(yiq.r), pf_color_to_fixed(yiq.g),
                    pf_color_to_fixed(yiq.b)};
  std::memcpy(out, result, sizeof(result));
  return 0;
}

template <class Pixel> int32_t __cdecl color_yiq_to_rgb(
    void*, PfFixedTriple in, Pixel* rgb) {
  if (!in || !rgb) return kPfErrBadCallbackParam;
  const ColorValues yiq{color_from_fixed(in[0]), color_from_fixed(in[1]),
                        color_from_fixed(in[2])};
  const ColorValues c = yiq_to_rgb_values(yiq);
  if (!finite3(c.r, c.g, c.b)) return kPfErrBadCallbackParam;
  ColorPixelTraits<Pixel>::write(*rgb, c);
  return 0;
}

template <class Pixel, class Scalar, int Which>
int32_t __cdecl color_scalar(void*, Pixel* rgb, Scalar* out) {
  if (!rgb || !out) return kPfErrBadCallbackParam;
  const ColorValues c = ColorPixelTraits<Pixel>::read(*rgb);
  if (!finite3(c.r, c.g, c.b)) return kPfErrBadCallbackParam;
  const HlsValues hls = rgb_to_hls_values(c);
  const double value = Which == 0 ? rgb_to_yiq_values(c).r
                     : Which == 1 ? hls.h : Which == 2 ? hls.l : hls.s;
  if (!std::isfinite(value)) return kPfErrBadCallbackParam;
  if constexpr (std::is_same_v<Scalar, float>) {
    *out = static_cast<float>(Which == 1 ? value * 360.0 : value);
  } else {
    const double scale = Which == 0 ? 100.0 * ColorPixelTraits<Pixel>::scale
                         : Which == 1 ? 255.0 : ColorPixelTraits<Pixel>::scale;
    *out = static_cast<int32_t>(std::lround(value * scale));
  }
  return 0;
}

}  // namespace

PfFixed pf_color_to_fixed(double value) {
  const double scaled = value * 65536.0;
  if (scaled >= static_cast<double>(INT32_MAX)) return INT32_MAX;
  if (scaled <= static_cast<double>(INT32_MIN)) return INT32_MIN;
  // This follows the SDK macro; unobserved AE tie behavior is not asserted here.
  return static_cast<PfFixed>(scaled + (scaled < 0.0 ? -0.5 : 0.5));
}

#define PF_COLOR_SUITE(P, S) {&color_rgb_to_hls<P>, &color_hls_to_rgb<P>, \
  &color_rgb_to_yiq<P>, &color_yiq_to_rgb<P>, &color_scalar<P, S, 0>, \
  &color_scalar<P, S, 1>, &color_scalar<P, S, 2>, &color_scalar<P, S, 3>}
PfColorCallbacks8 g_color_suite8 = PF_COLOR_SUITE(PfPixel8, int32_t);
PfColorCallbacks16 g_color_suite16 = PF_COLOR_SUITE(PfPixel16, int32_t);
PfColorCallbacksFloat g_color_suite_float = PF_COLOR_SUITE(PfPixelFloat, float);
#undef PF_COLOR_SUITE

static_assert(sizeof(PfColorCallbacks8) == 8 * sizeof(void*));
static_assert(sizeof(PfColorCallbacks16) == 8 * sizeof(void*));
static_assert(sizeof(PfColorCallbacksFloat) == 8 * sizeof(void*));
static_assert(offsetof(PfColorCallbacks8, RGBtoHLS) == 0 * sizeof(void*));
static_assert(offsetof(PfColorCallbacks8, Saturation) == 7 * sizeof(void*));

PfPathPoint eval_pf_cubic(const PfPathCubic& c, double t) {
  auto lerp = [](const PfPathPoint& a, const PfPathPoint& b, double amount) {
    return PfPathPoint{a[0] + (b[0] - a[0]) * amount,
                       a[1] + (b[1] - a[1]) * amount};
  };
  const auto a = lerp(c[0], c[1], t);
  const auto b = lerp(c[1], c[2], t);
  const auto d = lerp(c[2], c[3], t);
  return lerp(lerp(a, b, t), lerp(b, d, t), t);
}

PfPathPoint deriv_pf_cubic(const PfPathCubic& c, double t) {
  const double u = 1.0 - t;
  return {3.0 * (u * u * (c[1][0] - c[0][0]) +
                       2.0 * u * t * (c[2][0] - c[1][0]) +
                       t * t * (c[3][0] - c[2][0])),
          3.0 * (u * u * (c[1][1] - c[0][1]) +
                       2.0 * u * t * (c[2][1] - c[1][1]) +
                       t * t * (c[3][1] - c[2][1]))};
}

double pf_path_point_distance(const PfPathPoint& a, const PfPathPoint& b) {
  return std::hypot(b[0] - a[0], b[1] - a[1]);
}

void append_adaptive_pf_cubic(const PfPathCubic& c, double t0, double t1,
                              double tolerance, int depth,
                              std::vector<double>& parameters,
                              std::vector<PfPathPoint>& points) {
  constexpr int kMaxDepth = 20;
  constexpr std::size_t kMaxPoints = 65537;
  const double chord = pf_path_point_distance(c[0], c[3]);
  const double polygon = pf_path_point_distance(c[0], c[1]) +
      pf_path_point_distance(c[1], c[2]) + pf_path_point_distance(c[2], c[3]);
  if (depth >= kMaxDepth || points.size() >= kMaxPoints ||
      polygon - chord <= tolerance) {
    parameters.push_back(t1);
    points.push_back(c[3]);
    return;
  }
  auto lerp = [](const PfPathPoint& a, const PfPathPoint& b) {
    return PfPathPoint{(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5};
  };
  const auto p01 = lerp(c[0], c[1]);
  const auto p12 = lerp(c[1], c[2]);
  const auto p23 = lerp(c[2], c[3]);
  const auto p012 = lerp(p01, p12);
  const auto p123 = lerp(p12, p23);
  const auto midpoint = lerp(p012, p123);
  const double tm = (t0 + t1) * 0.5;
  append_adaptive_pf_cubic({c[0], p01, p012, midpoint}, t0, tm,
                           tolerance * 0.5, depth + 1, parameters, points);
  append_adaptive_pf_cubic({midpoint, p123, p23, c[3]}, tm, t1,
                           tolerance * 0.5, depth + 1, parameters, points);
}

Iterate8Suite2 g_iterate8_suite2{reinterpret_cast<void*>(&iterate_world8), &iterate_origin8, &iterate_lut8,
    &iterate_origin_non_clip8, &iterate_generic};
Iterate16Suite2 g_iterate16_suite2{&iterate_world16, &iterate_origin16,
    &iterate_origin_non_clip16};
IterateFloatSuite2 g_iterate_float_suite2{&iterate_world_float, &iterate_origin_float,
    &iterate_origin_non_clip_float};
static_assert(sizeof(Iterate8Suite2) == 5 * sizeof(void*));
static_assert(offsetof(Iterate8Suite2, iterate_lut) == 2 * sizeof(void*));
static_assert(offsetof(Iterate8Suite2, iterate_generic) == 4 * sizeof(void*));
static_assert(sizeof(Iterate16Suite2) == 3 * sizeof(void*));
static_assert(sizeof(IterateFloatSuite2) == 3 * sizeof(void*));

void configure_pf_host_context(const PfHostContext& context) {
  g_pf_host = context;
  configure_pf_sampling_runtime({context.hooks.resolve_world,
      context.hooks.acquire_suite, context.hooks.release_suite,
      context.effect_ref, context.batch_sampling_suite,
      &aexcompat::pf_private::gaussian_value,
      &aexcompat::pf_private::blur_straight,
      &aexcompat::pf_private::blur_premultiplied});
  g_pf_host_configured = context.hooks.resolve_world && context.hooks.pixel_format &&
      context.hooks.set_pixel_format && context.hooks.acquire_suite &&
      context.hooks.release_suite && context.hooks.resolve_dispatch_world_format &&
      context.effect_ref && context.batch_sampling_suite;
}

bool pf_host_context_configured() { return g_pf_host_configured; }

int32_t iterate_world_typed(void* in_data, int32_t progress_base, int32_t progress_final,
                            int32_t pixel_bytes, void* source_world, const LegacyRect* area,
                            void* refcon, IteratePixelRaw pixel_function,
                            void* destination_world) {
  unsigned char *source{}, *destination{};
  int32_t source_rowbytes{}, source_width{}, source_height{};
  int32_t destination_rowbytes{}, destination_width{}, destination_height{};
  // A null source world is the documented "iterate over the destination only"
  // mode (the SDK lets the src world be NULL; effects that generate or transform
  // in place pass NULL). Resolve the source only when one was supplied;
  // otherwise bound the walk to the destination and alias each callback's input
  // pixel to the destination pixel it is processing.
  const bool has_source = source_world != nullptr;
  using aexcompat::callback_diagnostics::Callback;
  using aexcompat::callback_diagnostics::Reason;
  if (aexcompat::l2_detail::extended_diag_enabled())
    std::cerr << "extended_diag:iterate_args base=" << progress_base
              << " final=" << progress_final << " bytes=" << pixel_bytes
              << " src=" << (has_source ? 1 : 0) << "\n" << std::flush;
  // On a resolve_world failure the close report only records "missing_world",
  // which does not say which side failed or why bounded_typed_world rejected it
  // (issue #1035). Dump the rejected world's raw fields under extended diag so a
  // trace can tell a depth/rowbytes mismatch from an unregistered world without
  // disassembly. Env-gated, integer-only, path-free.
  const auto diag_unresolved = [pixel_bytes](const char* side, void* world) {
    if (!aexcompat::l2_detail::extended_diag_enabled()) return;
    int32_t flags{}, rowbytes{}, width{}, height{};
    void* pixels{};
    if (world) {
      auto* bytes = static_cast<const std::byte*>(world);
      std::memcpy(&flags, bytes + 16, sizeof(flags));
      std::memcpy(&pixels, bytes + 24, sizeof(pixels));
      std::memcpy(&rowbytes, bytes + 32, sizeof(rowbytes));
      std::memcpy(&width, bytes + 36, sizeof(width));
      std::memcpy(&height, bytes + 40, sizeof(height));
    }
    std::cerr << "extended_diag:iterate_world_unresolved side=" << side
              << " world=" << (world ? 1 : 0) << " pixels=" << (pixels ? 1 : 0)
              << " w=" << width << " h=" << height << " rowbytes=" << rowbytes
              << " flags=" << flags << " pixel_bytes=" << pixel_bytes << "\n"
              << std::flush;
  };
  if (!pixel_function)
    return finish_callback(Callback::Iterate, kPfErrBadCallbackParam,
                           Reason::InvalidArguments);
  if (has_source && !resolve_world(source_world, pixel_bytes, source, source_rowbytes,
                                   source_width, source_height)) {
    diag_unresolved("src", source_world);
    return finish_callback(Callback::Iterate, kPfErrBadCallbackParam,
                           Reason::MissingWorld);
  }
  if (!resolve_world(destination_world, pixel_bytes, destination,
                     destination_rowbytes, destination_width, destination_height)) {
    diag_unresolved("dst", destination_world);
    return finish_callback(Callback::Iterate, kPfErrBadCallbackParam,
                           Reason::MissingWorld);
  }
  const int32_t bound_width = has_source
      ? std::min(source_width, destination_width) : destination_width;
  const int32_t bound_height = has_source
      ? std::min(source_height, destination_height) : destination_height;
  // An area outside the walkable box is clipped to it, not refused (issue
  // #1034): PowerPin hands the full output extent with a smaller intermediate
  // world, Slant an extent one column past its source, and both die on a
  // refusal that AE evidently does not make. Clipping the source walk is also
  // what the utility table's own vocabulary implies the default is - the SDK
  // names a separate `iterate_origin_non_clip_src` slot for not doing it. An
  // empty or inverted intersection writes nothing and succeeds, the same
  // answer PF_COPY gives a wholly-outside rectangle (issue #962); the row
  // loop can still tick progress/abort callbacks for a rect empty in x only,
  // which is what the pre-clip code did for an accepted empty rect too. The
  // walk stays inside both worlds, so the clip loses no bounds protection.
  const LegacyRect requested = area ? *area : LegacyRect{0, 0, bound_width, bound_height};
  LegacyRect bounds{};
  bounds.left = std::max(requested.left, 0);
  bounds.top = std::max(requested.top, 0);
  bounds.right = std::min(requested.right, bound_width);
  bounds.bottom = std::min(requested.bottom, bound_height);
  if (bounds.right < bounds.left) bounds.right = bounds.left;
  if (bounds.bottom < bounds.top) bounds.bottom = bounds.top;
  if (aexcompat::l2_detail::extended_diag_enabled() &&
      (bounds.left != requested.left || bounds.top != requested.top ||
       bounds.right != requested.right || bounds.bottom != requested.bottom))
    std::cerr << "extended_diag:iterate area clipped l=" << requested.left
              << " t=" << requested.top << " r=" << requested.right
              << " b=" << requested.bottom << " bound=" << bound_width << "x"
              << bound_height << " bytes=" << pixel_bytes
              << " src=" << (has_source ? 1 : 0) << "\n" << std::flush;
  IterateAbortCallback abort_callback{};
  IterateProgressCallback progress_callback{};
  void* effect_ref{};
  if (in_data) {
    const auto* bytes = static_cast<const std::byte*>(in_data);
    std::memcpy(&abort_callback, bytes + 24, sizeof(abort_callback));
    std::memcpy(&progress_callback, bytes + 32, sizeof(progress_callback));
    std::memcpy(&effect_ref, bytes + kInEffectRef, sizeof(effect_ref));
  }
  const int32_t rows = bounds.bottom - bounds.top;
  const int32_t cols = bounds.right - bounds.left;
  const bool reverse_progress = progress_final < progress_base;
  const int64_t progress_span = reverse_progress
      ? static_cast<int64_t>(progress_base) - progress_final
      : static_cast<int64_t>(progress_final) - progress_base;
  const int32_t parent_nesting_depth = g_iterate_nesting_depth;
  const uint32_t worker_count =
      (parent_nesting_depth == 0 &&
       progress_span <= std::numeric_limits<int32_t>::max() &&
       iterate_buffers_safe_for_parallel(has_source, source, source_rowbytes,
                                         destination, destination_rowbytes,
                                         pixel_bytes, bounds))
          ? compute_iterate_worker_count(rows, cols)
          : 1U;

  IterateNestingGuard caller_nesting(parent_nesting_depth + 1);

  if (worker_count <= 1U) {
    for (int32_t y = bounds.top; y < bounds.bottom; ++y) {
      for (int32_t x = bounds.left; x < bounds.right; ++x) {
        void* destination_pixel = destination + static_cast<std::size_t>(y) * destination_rowbytes +
            static_cast<std::size_t>(x) * pixel_bytes;
        // With no source world the SDK aliases the input pixel to the destination
        // pixel (in-place destination-only walk), so C/C++ effects that read `in`
        // still get a valid pixel instead of dereferencing null.
        void* source_pixel = has_source
            ? source + static_cast<std::size_t>(y) * source_rowbytes +
                  static_cast<std::size_t>(x) * pixel_bytes
            : destination_pixel;
        const int32_t error = pixel_function(refcon, x, y, source_pixel, destination_pixel);
        if (error != 0)
          return finish_callback(Callback::Iterate, error, Reason::PixelCallback);
      }
      const int32_t completed_rows = y - bounds.top + 1;
      if (progress_span > std::numeric_limits<int32_t>::max())
        return finish_callback(Callback::Iterate, kPfErrBadCallbackParam,
                               Reason::InvalidArguments);
      const int32_t current = static_cast<int32_t>(reverse_progress
          ? progress_span * completed_rows / rows
          : static_cast<int64_t>(progress_base) + progress_span * completed_rows / rows);
      const int32_t callback_total = reverse_progress
          ? static_cast<int32_t>(progress_span)
          : progress_final;
      // progress_base == progress_final == 0 is the SDK's "no progress
      // contribution" idiom (Bevel_Edges and Drop_Shadow iterate that way), and
      // the callback here is the host's own report_progress read back out of
      // in_data. Synthesizing a (0, 0) report would trip that callback's own
      // total<=0 validation and fail the whole iterate with 4 (issue #1054), so
      // only report when there is a progress range to report. A plug-in calling
      // the callback directly still gets the full fail-closed validation.
      if (progress_callback && callback_total > 0) {
        const int32_t error = progress_callback(effect_ref, current, callback_total);
        if (error != 0)
          return finish_callback(Callback::Iterate, error, Reason::ProgressCallback);
      }
      if (completed_rows < rows && abort_callback) {
        const int32_t error = abort_callback(effect_ref);
        if (error != 0)
          return finish_callback(Callback::Iterate, error, Reason::AbortCallback);
      }
    }
    return finish_callback(Callback::Iterate, 0);
  }

  const int32_t callback_total = reverse_progress
      ? static_cast<int32_t>(progress_span)
      : progress_final;
  const auto compute_progress_current =
      [reverse_progress, progress_base, progress_span, rows](int32_t done) {
        return static_cast<int32_t>(reverse_progress
            ? progress_span * done / rows
            : static_cast<int64_t>(progress_base) + progress_span * done / rows);
      };
  const int32_t chunk_rows =
      std::clamp<int32_t>(rows / static_cast<int32_t>(worker_count * 4U), 1, 16);

  std::atomic<int64_t> next_row{bounds.top};
  std::atomic<int32_t> completed_rows{0};
  std::atomic<bool> stop_requested{false};
  std::atomic<bool> has_pixel_error{false};
  std::atomic<int32_t> first_pixel_error{0};
  const int64_t bottom_row = static_cast<int64_t>(bounds.bottom);
  const int64_t chunk_rows_i64 = static_cast<int64_t>(chunk_rows);

  const auto record_pixel_error = [&](int32_t err) noexcept {
    bool expected = false;
    if (has_pixel_error.compare_exchange_strong(expected, true,
                                                std::memory_order_acq_rel)) {
      first_pixel_error.store(err, std::memory_order_release);
    }
    stop_requested.store(true, std::memory_order_release);
  };

#ifdef _WIN32
  const auto* const parent_string_table =
      aexcompat::worker_runtime::active_plugin::string_table;
  const HMODULE parent_effect_module =
      aexcompat::worker_runtime::active_plugin::effect_module;
#endif

  WorkerThreadGroup workers{stop_requested};
  bool can_spawn_workers = true;
  try {
    workers.threads.reserve(worker_count - 1U);
  } catch (...) {
    can_spawn_workers = false;
  }
  for (uint32_t worker_index = 1U;
       can_spawn_workers && worker_index < worker_count; ++worker_index) {
    try {
      if (g_iterate_test_fail_spawn_after >= 0 &&
          static_cast<int32_t>(workers.threads.size()) >=
              g_iterate_test_fail_spawn_after) {
        throw std::system_error(
            std::make_error_code(std::errc::resource_unavailable_try_again),
            "simulated worker thread creation failure");
      }
      workers.threads.emplace_back([&]() noexcept {
        IterateNestingGuard worker_nesting(parent_nesting_depth + 1);
#ifdef _WIN32
        aexcompat::worker_runtime::active_plugin::Scope plugin_scope(
            parent_string_table, parent_effect_module);
#endif
        while (!stop_requested.load(std::memory_order_acquire)) {
          const int64_t row_start =
              next_row.fetch_add(chunk_rows_i64, std::memory_order_relaxed);
          if (row_start >= bottom_row) break;
          const int64_t row_end = std::min(row_start + chunk_rows_i64, bottom_row);
          for (int64_t y = row_start; y < row_end; ++y) {
            if (stop_requested.load(std::memory_order_acquire)) return;
            const int32_t error = run_iterate_row_guarded(
                static_cast<int32_t>(y), bounds.left, bounds.right, pixel_bytes,
                has_source, source, source_rowbytes, destination,
                destination_rowbytes, refcon, pixel_function);
            if (error != 0) {
              record_pixel_error(error);
              return;
            }
            completed_rows.fetch_add(1, std::memory_order_release);
          }
        }
      });
    } catch (...) {
      // Bound worker creation failures cleanly: any threads already spawned
      // continue processing chunks and the calling thread finishes the rest.
      break;
    }
  }

  int32_t last_reported_rows = 0;
  int32_t progress_error = 0;
  int32_t abort_error = 0;

  while (!stop_requested.load(std::memory_order_acquire)) {
    const int64_t row_start =
        next_row.fetch_add(chunk_rows_i64, std::memory_order_relaxed);
    if (row_start >= bottom_row) break;
    const int64_t row_end = std::min(row_start + chunk_rows_i64, bottom_row);
    for (int64_t y = row_start; y < row_end; ++y) {
      if (stop_requested.load(std::memory_order_acquire)) break;
      const int32_t error = run_iterate_row_guarded(
          static_cast<int32_t>(y), bounds.left, bounds.right, pixel_bytes,
          has_source, source, source_rowbytes, destination,
          destination_rowbytes, refcon, pixel_function);
      if (error != 0) {
        record_pixel_error(error);
        break;
      }
      const int32_t done =
          completed_rows.fetch_add(1, std::memory_order_acq_rel) + 1;
      if (stop_requested.load(std::memory_order_acquire)) break;
      if (progress_callback && callback_total > 0) {
        const int32_t report_rows = std::min(done, rows - 1);
        if (report_rows > last_reported_rows) {
          last_reported_rows = report_rows;
          const int32_t err = progress_callback(
              effect_ref, compute_progress_current(report_rows), callback_total);
          if (err != 0) {
            progress_error = err;
            stop_requested.store(true, std::memory_order_release);
            break;
          }
        }
      }
      if (done < rows && abort_callback) {
        const int32_t err = abort_callback(effect_ref);
        if (err != 0) {
          abort_error = err;
          stop_requested.store(true, std::memory_order_release);
          break;
        }
      }
    }
  }

  // Guarantee no worker thread is still executing the callback when returning.
  workers.join_all();

  if (has_pixel_error.load(std::memory_order_acquire)) {
    return finish_callback(Callback::Iterate,
                           first_pixel_error.load(std::memory_order_acquire),
                           Reason::PixelCallback);
  }
  if (progress_error != 0) {
    return finish_callback(Callback::Iterate, progress_error,
                           Reason::ProgressCallback);
  }
  if (abort_error != 0) {
    return finish_callback(Callback::Iterate, abort_error,
                           Reason::AbortCallback);
  }
  if (progress_callback && callback_total > 0 && last_reported_rows < rows) {
    const int32_t err = progress_callback(
        effect_ref, compute_progress_current(rows), callback_total);
    if (err != 0) {
      return finish_callback(Callback::Iterate, err, Reason::ProgressCallback);
    }
  }
  return finish_callback(Callback::Iterate, 0);
}

int32_t __cdecl iterate_world8(void* in_data, int32_t progress_base, int32_t progress_final,
                               void* source_world, const LegacyRect* area, void* refcon,
                               IteratePixel8 pixel_function, void* destination_world) {
  return iterate_world_typed(in_data, progress_base, progress_final, 4, source_world, area,
      refcon, reinterpret_cast<IteratePixelRaw>(pixel_function), destination_world);
}

int32_t __cdecl iterate_world16(void* in_data, int32_t progress_base, int32_t progress_final,
                                void* source_world,
                                const LegacyRect* area, void* refcon,
                                IteratePixelRaw pixel_function, void* destination_world) {
  return iterate_world_typed(in_data, progress_base, progress_final, 8, source_world, area,
      refcon, pixel_function, destination_world);
}

int32_t __cdecl iterate_world_float(void* in_data, int32_t progress_base, int32_t progress_final,
                                    void* source_world,
                                    const LegacyRect* area, void* refcon,
                                    IteratePixelRaw pixel_function, void* destination_world) {
  return iterate_world_typed(in_data, progress_base, progress_final, 16, source_world, area,
      refcon, pixel_function, destination_world);
}

int32_t iterate_origin_typed(int32_t pixel_bytes, bool clip_source, void* source_world,
                             const LegacyRect* area, const void* origin, void* refcon,
                             IteratePixelRaw pixel_function, void* destination_world) {
  unsigned char *source{}, *destination{};
  int32_t source_rowbytes{}, source_width{}, source_height{};
  int32_t destination_rowbytes{}, destination_width{}, destination_height{};
  // A null source world is legal (destination-only mode, issue #219). Leaving
  // source_width/source_height at 0 makes the in-bounds check below fall through
  // to the zero source pixel for every location, matching how out-of-source
  // locations are already handled.
  const bool has_source = source_world != nullptr;
  using aexcompat::callback_diagnostics::Callback;
  using aexcompat::callback_diagnostics::Reason;
  if (!origin || !pixel_function)
    return finish_callback(Callback::IterateOrigin, kPfErrBadCallbackParam,
                           Reason::InvalidArguments);
  if (has_source && !resolve_world(source_world, pixel_bytes, source, source_rowbytes,
                                   source_width, source_height))
    return finish_callback(Callback::IterateOrigin, kPfErrBadCallbackParam,
                           Reason::MissingWorld);
  if (!resolve_world(destination_world, pixel_bytes, destination, destination_rowbytes,
                     destination_width, destination_height))
    return finish_callback(Callback::IterateOrigin, kPfErrBadCallbackParam,
                           Reason::MissingWorld);
  LegacyRect bounds{};
  const int32_t bound_width = clip_source && has_source
      ? std::min(source_width, destination_width) : destination_width;
  const int32_t bound_height = clip_source && has_source
      ? std::min(source_height, destination_height) : destination_height;
  if (!clip_legacy_rect(area, bound_width, bound_height, bounds))
    return finish_callback(Callback::IterateOrigin, kPfErrBadCallbackParam,
                           Reason::InvalidArea);
  int16_t origin_x{}, origin_y{};
  std::memcpy(&origin_x, origin, sizeof(origin_x));
  std::memcpy(&origin_y, static_cast<const std::byte*>(origin) + 2, sizeof(origin_y));
  std::array<unsigned char, 16> zero{};
  for (int32_t y = bounds.top; y < bounds.bottom; ++y) {
    for (int32_t x = bounds.left; x < bounds.right; ++x) {
      void* input = zero.data();
      if (x >= 0 && x < source_width && y >= 0 && y < source_height)
        input = source + static_cast<std::size_t>(y) * source_rowbytes +
            static_cast<std::size_t>(x) * pixel_bytes;
      void* output = destination + static_cast<std::size_t>(y) * destination_rowbytes +
          static_cast<std::size_t>(x) * pixel_bytes;
      const int32_t error = pixel_function(refcon, x + origin_x, y + origin_y, input, output);
      if (error != 0)
        return finish_callback(Callback::IterateOrigin, error, Reason::PixelCallback);
    }
  }
  return finish_callback(Callback::IterateOrigin, 0);
}

int32_t __cdecl iterate_origin8(void*, int32_t, int32_t, void* source_world,
                                const LegacyRect* area, const void* origin, void* refcon,
                                IteratePixelRaw pixel_function, void* destination_world) {
  return iterate_origin_typed(4, true, source_world, area, origin, refcon, pixel_function,
                              destination_world);
}
int32_t __cdecl iterate_origin16(void*, int32_t, int32_t, void* source_world,
                                 const LegacyRect* area, const void* origin, void* refcon,
                                 IteratePixelRaw pixel_function, void* destination_world) {
  return iterate_origin_typed(8, true, source_world, area, origin, refcon, pixel_function,
                              destination_world);
}
int32_t __cdecl iterate_origin_float(void*, int32_t, int32_t, void* source_world,
                                     const LegacyRect* area, const void* origin, void* refcon,
                                     IteratePixelRaw pixel_function, void* destination_world) {
  return iterate_origin_typed(16, true, source_world, area, origin, refcon, pixel_function,
                              destination_world);
}

int32_t __cdecl iterate_lut8(void*, int32_t, int32_t, void* source_world,
                             const LegacyRect* area, unsigned char* alpha_lut,
                             unsigned char* red_lut, unsigned char* green_lut,
                             unsigned char* blue_lut, void* destination_world) {
  unsigned char *source{}, *destination{};
  int32_t source_rowbytes{}, source_width{}, source_height{};
  int32_t destination_rowbytes{}, destination_width{}, destination_height{};
  if (!bounded_argb8_world(source_world, source, source_rowbytes, source_width, source_height) ||
      !bounded_argb8_world(destination_world, destination, destination_rowbytes,
                           destination_width, destination_height)) return kPfErrBadCallbackParam;
  LegacyRect bounds{};
  if (!clip_legacy_rect(area, std::min(source_width, destination_width),
                        std::min(source_height, destination_height), bounds))
    return kPfErrBadCallbackParam;
  unsigned char* tables[4]{alpha_lut, red_lut, green_lut, blue_lut};
  for (int32_t y = bounds.top; y < bounds.bottom; ++y) {
    const auto* source_row = source + static_cast<std::size_t>(y) * source_rowbytes;
    auto* destination_row = destination + static_cast<std::size_t>(y) * destination_rowbytes;
    for (int32_t x = bounds.left; x < bounds.right; ++x) {
      for (int channel = 0; channel < 4; ++channel) {
        const unsigned char value = source_row[static_cast<std::size_t>(x) * 4 + channel];
        destination_row[static_cast<std::size_t>(x) * 4 + channel] =
            tables[channel] ? tables[channel][value] : value;
      }
    }
  }
  return 0;
}

int32_t __cdecl iterate_origin_non_clip8(void* in_data, int32_t progress_base,
                                          int32_t progress_final, void* source_world,
                                          const LegacyRect* area, const void* origin,
                                          void* refcon, IteratePixelRaw pixel_function,
                                          void* destination_world) {
  return iterate_origin_typed(4, false, source_world, area, origin, refcon, pixel_function,
                              destination_world);
}

int32_t __cdecl iterate_origin_non_clip16(void* in_data, int32_t progress_base,
                                           int32_t progress_final, void* source_world,
                                           const LegacyRect* area, const void* origin,
                                           void* refcon, IteratePixelRaw pixel_function,
                                           void* destination_world) {
  return iterate_origin_typed(8, false, source_world, area, origin, refcon, pixel_function,
                              destination_world);
}

int32_t __cdecl iterate_origin_non_clip_float(void* in_data, int32_t progress_base,
                                               int32_t progress_final, void* source_world,
                                               const LegacyRect* area, const void* origin,
                                               void* refcon, IteratePixelRaw pixel_function,
                                               void* destination_world) {
  return iterate_origin_typed(16, false, source_world, area, origin, refcon, pixel_function,
                              destination_world);
}

int32_t __cdecl iterate_generic(int32_t iterations, void* refcon,
                                 IterateGenericCallback callback) {
  constexpr int32_t kOncePerProcessor = -1;
  constexpr int32_t kMaxIterations = 16'777'216;
  if (!callback || (iterations != kOncePerProcessor &&
                    (iterations <= 0 || iterations > kMaxIterations)))
    return finish_callback(aexcompat::callback_diagnostics::Callback::IterateGeneric,
                           kPfErrBadCallbackParam,
                           aexcompat::callback_diagnostics::Reason::InvalidArguments);
  const int32_t actual_iterations = iterations == kOncePerProcessor ? 1 : iterations;
  for (int32_t index = 0; index < actual_iterations; ++index) {
    const int32_t error = callback(refcon, 0, index, actual_iterations);
    if (error != 0)
      return finish_callback(aexcompat::callback_diagnostics::Callback::IterateGeneric,
                             error,
                             aexcompat::callback_diagnostics::Reason::CallbackError);
  }
  return finish_callback(aexcompat::callback_diagnostics::Callback::IterateGeneric, 0);
}

struct IterateInteractionTestState {
  int32_t pixel_calls{};
  int32_t abort_calls{};
  int32_t cancel_on_abort{};
  int32_t pixel_error_call{};
  std::vector<int32_t> progress;
};

IterateInteractionTestState* g_iterate_interaction_test{};

int32_t __cdecl iterate_test_abort(void*) {
  auto& state = *g_iterate_interaction_test;
  ++state.abort_calls;
  return state.abort_calls == state.cancel_on_abort ? 1 : 0;
}

int32_t __cdecl iterate_test_progress(void*, int32_t current, int32_t total) {
  if (total != 14) return 92;
  g_iterate_interaction_test->progress.push_back(current);
  return 0;
}

int32_t __cdecl iterate_test_pixel(void* opaque, int32_t, int32_t, void* input, void* output) {
  auto& state = *static_cast<IterateInteractionTestState*>(opaque);
  ++state.pixel_calls;
  if (state.pixel_calls == state.pixel_error_call) return 73;
  *static_cast<unsigned char*>(output) = *static_cast<unsigned char*>(input);
  return 0;
}

// Destination-only iteration (null source world): the host must alias the
// callback's input pixel to the destination pixel being processed.
int32_t __cdecl iterate_test_null_source_pixel(void* opaque, int32_t, int32_t,
                                               void* input, void* output) {
  auto& state = *static_cast<IterateInteractionTestState*>(opaque);
  ++state.pixel_calls;
  if (input != output) return 74;
  *static_cast<unsigned char*>(output) = 42;
  return 0;
}

bool verify_iterate_suites() {
  std::array<unsigned char, 8> source{{10, 20, 30, 40, 50, 60, 70, 80}};
  std::array<unsigned char, 8> destination{};
  LocalEffectWorld source_world{}, destination_world{};
  source_world.data = source.data();
  source_world.rowbytes = 8;
  source_world.width = 2;
  source_world.height = 1;
  destination_world.data = destination.data();
  destination_world.rowbytes = 8;
  destination_world.width = 2;
  destination_world.height = 1;
  std::array<unsigned char, 256> invert{};
  for (std::size_t index = 0; index < invert.size(); ++index)
    invert[index] = static_cast<unsigned char>(255 - index);
  if (iterate_lut8(nullptr, 0, 1, &source_world, nullptr, nullptr, invert.data(),
                   nullptr, nullptr, &destination_world) != 0 ||
      destination != std::array<unsigned char, 8>{{10, 235, 30, 40, 50, 195, 70, 80}})
    return false;

  // The ordinary LUT walk clips a caller-supplied area to the common source /
  // destination box. Empty intersections succeed without touching output.
  destination.fill(0);
  const LegacyRect oversized_lut{-3, -2, 9, 7};
  if (iterate_lut8(nullptr, 0, 1, &source_world, &oversized_lut, nullptr, invert.data(),
                   nullptr, nullptr, &destination_world) != 0 ||
      destination != std::array<unsigned char, 8>{{10, 235, 30, 40, 50, 195, 70, 80}})
    return false;
  destination.fill(0x5a);
  const LegacyRect outside_lut{5, 5, 9, 9};
  const LegacyRect inverted_lut{2, 1, 0, 0};
  if (iterate_lut8(nullptr, 0, 1, &source_world, &outside_lut, nullptr, invert.data(),
                   nullptr, nullptr, &destination_world) != 0 ||
      iterate_lut8(nullptr, 0, 1, &source_world, &inverted_lut, nullptr, invert.data(),
                   nullptr, nullptr, &destination_world) != 0 ||
      destination != std::array<unsigned char, 8>{{0x5a, 0x5a, 0x5a, 0x5a,
                                                    0x5a, 0x5a, 0x5a, 0x5a}})
    return false;

  // An area past the walkable box is clipped, not refused (issue #1034):
  // the walk covers exactly the intersection, and a wholly-outside or
  // inverted rect walks nothing and succeeds, like PF_COPY (issue #962).
  // Shapes from the corpus: Slant's rect one column past the source,
  // PowerPin's full output extent against a smaller world.
  {
    IterateInteractionTestState clip{};
    const LegacyRect oversized{-3, -2, 9, 7};
    if (iterate_world_typed(nullptr, 0, 1, 4, &source_world, &oversized, &clip,
                            &iterate_test_pixel, &destination_world) != 0 ||
        clip.pixel_calls != 2) return false;
    clip = {};
    const LegacyRect shifted{1, 0, 3, 1};
    if (iterate_world_typed(nullptr, 0, 1, 4, &source_world, &shifted, &clip,
                            &iterate_test_pixel, &destination_world) != 0 ||
        clip.pixel_calls != 1) return false;
    clip = {};
    const LegacyRect outside{5, 5, 9, 9};
    const LegacyRect inverted{2, 1, 0, 0};
    if (iterate_world_typed(nullptr, 0, 1, 4, &source_world, &outside, &clip,
                            &iterate_test_pixel, &destination_world) != 0 ||
        iterate_world_typed(nullptr, 0, 1, 4, &source_world, &inverted, &clip,
                            &iterate_test_pixel, &destination_world) != 0 ||
        clip.pixel_calls != 0) return false;
  }

  struct GenericState { int32_t calls{}, expected{}; } state{};
  const auto generic_callback = [](void* opaque, int32_t thread_index, int32_t index,
                                   int32_t iterations) -> int32_t {
    auto& value = *static_cast<GenericState*>(opaque);
    if (thread_index != 0 || index != value.calls || iterations != value.expected) return 91;
    ++value.calls;
    return 0;
  };
  state.expected = 3;
  if (iterate_generic(3, &state, generic_callback) != 0 || state.calls != 3 ||
      iterate_generic(0, &state, generic_callback) != kPfErrBadCallbackParam ||
      iterate_generic(16'777'217, &state, generic_callback) != kPfErrBadCallbackParam ||
      iterate_generic(1, &state, nullptr) != kPfErrBadCallbackParam) return false;
  state = {};
  state.expected = 1;
  if (iterate_generic(-1, &state, generic_callback) != 0 || state.calls != 1) return false;

  std::array<unsigned char, 12> wider_destination{};
  destination_world.data = wider_destination.data();
  destination_world.rowbytes = 12;
  destination_world.width = 3;
  struct PixelState { int32_t calls{}; bool saw_zero{}; } pixel_state{};
  const auto pixel_callback = [](void* opaque, int32_t, int32_t, void* input,
                                 void* output) -> int32_t {
    auto& value = *static_cast<PixelState*>(opaque);
    const auto* pixel = static_cast<unsigned char*>(input);
    value.saw_zero = value.saw_zero ||
        (pixel[0] == 0 && pixel[1] == 0 && pixel[2] == 0 && pixel[3] == 0);
    std::memcpy(output, input, 4);
    ++value.calls;
    return 0;
  };
  const std::array<int16_t, 2> origin{{0, 0}};
  struct OriginState { int32_t calls{}, first_x{}, last_x{}, y{}; } origin_state{};
  const auto origin_callback = [](void* opaque, int32_t x, int32_t y, void* input,
                                  void* output) -> int32_t {
    auto& value = *static_cast<OriginState*>(opaque);
    if (value.calls == 0) {
      value.first_x = x;
      value.y = y;
    }
    value.last_x = x;
    ++value.calls;
    std::memcpy(output, input, 4);
    return 0;
  };
  const std::array<int16_t, 2> shifted_origin{{7, -3}};
  const LegacyRect oversized_origin{-3, -2, 9, 7};
  if (iterate_origin8(nullptr, 0, 1, &source_world, &oversized_origin,
                      shifted_origin.data(), &origin_state, origin_callback,
                      &destination_world) != 0 ||
      origin_state.calls != 2 || origin_state.first_x != 7 ||
      origin_state.last_x != 8 || origin_state.y != -3) return false;
  origin_state = {};
  const LegacyRect outside_origin{5, 5, 9, 9};
  const LegacyRect inverted_origin{2, 1, 0, 0};
  if (iterate_origin8(nullptr, 0, 1, &source_world, &outside_origin,
                      shifted_origin.data(), &origin_state, origin_callback,
                      &destination_world) != 0 ||
      iterate_origin8(nullptr, 0, 1, &source_world, &inverted_origin,
                      shifted_origin.data(), &origin_state, origin_callback,
                      &destination_world) != 0 ||
      origin_state.calls != 0) return false;

  // The separate non-clip-source slot still walks the whole destination and
  // supplies a zero pixel beyond the source extent.
  if (iterate_origin_non_clip8(nullptr, 0, 1, &source_world, nullptr, origin.data(),
                               &pixel_state, pixel_callback, &destination_world) != 0 ||
      pixel_state.calls != 3 || !pixel_state.saw_zero) return false;
  const auto error_callback = [](void*, int32_t, int32_t, void*, void*) -> int32_t { return 73; };
  if (iterate_origin_non_clip8(nullptr, 0, 1, &source_world, nullptr, origin.data(),
                              nullptr, error_callback, &destination_world) != 73) return false;

  // A null source world walks the destination and supplies the zero source
  // pixel everywhere (issue #219), instead of failing with A_Err_ALLOC.
  PixelState null_origin_state{};
  if (iterate_origin_non_clip8(nullptr, 0, 1, nullptr, nullptr, origin.data(),
                               &null_origin_state, pixel_callback, &destination_world) != 0 ||
      null_origin_state.calls != 3 || !null_origin_state.saw_zero) return false;

  alignas(8) std::array<std::byte, kInSize> input{};
  write(input, 24, &iterate_test_abort);
  write(input, 32, &iterate_test_progress);
  write<void*>(input, kInEffectRef, g_pf_host.effect_ref);
  const LegacyRect four_rows{0, 0, 1, 4};
  for (const int32_t pixel_bytes : {4, 8, 16}) {
    std::array<unsigned char, 64> typed_source{}, typed_destination{};
    LocalEffectWorld typed_source_world{}, typed_destination_world{};
    typed_source_world.data = typed_source.data();
    typed_source_world.rowbytes = pixel_bytes;
    typed_source_world.width = 1;
    typed_source_world.height = 4;
    typed_source_world.world_flags = pixel_bytes == 4 ? 0 : 1;
    typed_destination_world = typed_source_world;
    typed_destination_world.data = typed_destination.data();
    IterateInteractionTestState interaction{};
    g_iterate_interaction_test = &interaction;
    const int32_t result = iterate_world_typed(input.data(), 10, 14, pixel_bytes,
        &typed_source_world, &four_rows, &interaction, &iterate_test_pixel,
        &typed_destination_world);
    if (result != 0 || interaction.pixel_calls != 4 || interaction.abort_calls != 3 ||
        interaction.progress != std::vector<int32_t>({11, 12, 13, 14})) return false;

    interaction = {};
    interaction.cancel_on_abort = 2;
    if (iterate_world_typed(input.data(), 10, 14, pixel_bytes, &typed_source_world, &four_rows,
            &interaction, &iterate_test_pixel, &typed_destination_world) != 1 ||
        interaction.pixel_calls != 2 || interaction.abort_calls != 2 ||
        interaction.progress != std::vector<int32_t>({11, 12})) return false;

    interaction = {};
    interaction.cancel_on_abort = 2;
    interaction.pixel_error_call = 2;
    if (iterate_world_typed(input.data(), 10, 14, pixel_bytes, &typed_source_world, &four_rows,
            &interaction, &iterate_test_pixel, &typed_destination_world) != 73 ||
        interaction.pixel_calls != 2 || interaction.abort_calls != 1 ||
        interaction.progress != std::vector<int32_t>({11})) return false;

    // progress_base == progress_final == 0 is the "no progress contribution"
    // idiom (Bevel_Edges, Drop_Shadow iterate that way): the host must not
    // synthesize a (0, 0) report that its own progress callback rejects as
    // total<=0, and the abort cadence stays unchanged (issue #1054).
    interaction = {};
    if (iterate_world_typed(input.data(), 0, 0, pixel_bytes, &typed_source_world, &four_rows,
            &interaction, &iterate_test_pixel, &typed_destination_world) != 0 ||
        interaction.pixel_calls != 4 || interaction.abort_calls != 3 ||
        !interaction.progress.empty()) return false;
  }

  // A float world that leaves the DEEP bit clear must still resolve for a float
  // iterate (issue #1035): AE builds the video-frame float worlds through its
  // own PPix suite, and those come back with world_flags 0x02000000 (bit 0
  // clear), the exact shape Cartoon's iterateFloat handed the host. The 8-vs-16
  // distinction still rides the DEEP bit, but float acceptance must not, or a
  // valid AE float world fails the callback with missing_world.
  for (const int32_t float_flags : {0, 0x02000000}) {
    std::array<unsigned char, 64> ae_source{}, ae_destination{};
    LocalEffectWorld ae_source_world{}, ae_destination_world{};
    ae_source_world.data = ae_source.data();
    ae_source_world.rowbytes = 16;
    ae_source_world.width = 1;
    ae_source_world.height = 4;
    ae_source_world.world_flags = float_flags;
    ae_destination_world = ae_source_world;
    ae_destination_world.data = ae_destination.data();
    IterateInteractionTestState interaction{};
    g_iterate_interaction_test = &interaction;
    if (iterate_world_typed(input.data(), 10, 14, 16, &ae_source_world, &four_rows,
            &interaction, &iterate_test_pixel, &ae_destination_world) != 0 ||
        interaction.pixel_calls != 4) return false;
  }

  // A null source world selects the documented destination-only walk (issue
  // #219): the host must bound the iteration to the destination, hand the
  // callback a null source pixel, and still report progress. Rejecting this
  // with A_Err_ALLOC surfaced as OutOfMemory in crate-based effects that
  // iterate in place.
  {
    std::array<unsigned char, 16> dst_only_pixels{};
    LocalEffectWorld dst_only_world{};
    dst_only_world.data = dst_only_pixels.data();
    dst_only_world.rowbytes = 4;
    dst_only_world.width = 1;
    dst_only_world.height = 4;
    dst_only_world.world_flags = 0;
    IterateInteractionTestState interaction{};
    g_iterate_interaction_test = &interaction;
    const LegacyRect all_rows{0, 0, 1, 4};
    if (iterate_world_typed(input.data(), 10, 14, 4, nullptr, &all_rows,
            &interaction, &iterate_test_null_source_pixel, &dst_only_world) != 0 ||
        interaction.pixel_calls != 4 || interaction.abort_calls != 3 ||
        interaction.progress != std::vector<int32_t>({11, 12, 13, 14}) ||
        dst_only_pixels != std::array<unsigned char, 16>{{42, 0, 0, 0, 42, 0, 0, 0,
                                                          42, 0, 0, 0, 42, 0, 0, 0}})
      return false;
  }

  // Parallel typed PF_Iterate behavioral verification (issue #1747):
  // 1. All depths (8/16/32-bit) with rowbytes padding & clipped area, each
  //    pixel visited exactly once, padding/outside untouched, monotonic
  //    progress on calling thread only.
  struct ParallelProgressState {
    std::thread::id caller_tid{};
    bool wrong_thread{};
    bool non_monotonic{};
    int32_t last_progress{-1};
    int32_t last_total{};
    int32_t abort_on_call{};
    int32_t abort_calls{};
    int32_t progress_error_on_call{};
    int32_t progress_calls{};
    std::atomic<bool> stop_helpers{false};
  };
  static ParallelProgressState* g_parallel_progress_state{};
  const auto parallel_test_progress = [](void*, int32_t current,
                                         int32_t total) -> int32_t {
    auto& st = *g_parallel_progress_state;
    if (std::this_thread::get_id() != st.caller_tid) st.wrong_thread = true;
    ++st.progress_calls;
    if (st.last_progress > current) st.non_monotonic = true;
    st.last_progress = current;
    st.last_total = total;
    if (st.progress_error_on_call > 0 &&
        st.progress_calls == st.progress_error_on_call) {
      st.stop_helpers.store(true, std::memory_order_release);
      return 91;
    }
    return 0;
  };
  const auto parallel_test_abort = [](void*) -> int32_t {
    auto& st = *g_parallel_progress_state;
    if (std::this_thread::get_id() != st.caller_tid) st.wrong_thread = true;
    ++st.abort_calls;
    if (st.abort_on_call > 0 && st.abort_calls == st.abort_on_call) {
      st.stop_helpers.store(true, std::memory_order_release);
      return 1;
    }
    return 0;
  };
  alignas(8) std::array<std::byte, kInSize> parallel_input{};
  write(parallel_input, 24, static_cast<IterateAbortCallback>(parallel_test_abort));
  write(parallel_input, 32, static_cast<IterateProgressCallback>(parallel_test_progress));
  write<void*>(parallel_input, kInEffectRef, g_pf_host.effect_ref);

  for (const int32_t pixel_bytes : {4, 8, 16}) {
    constexpr int32_t kWidth = 80;
    constexpr int32_t kHeight = 72;
    constexpr int32_t kPadBytes = 32;
    const int32_t rowbytes = kWidth * pixel_bytes + kPadBytes;
    std::vector<unsigned char> src_buf(static_cast<std::size_t>(rowbytes) * kHeight, 0x3C);
    std::vector<unsigned char> dst_buf(static_cast<std::size_t>(rowbytes) * kHeight, 0xA5);
    for (int32_t y = 0; y < kHeight; ++y) {
      for (int32_t x = 0; x < kWidth; ++x) {
        const std::size_t off =
            static_cast<std::size_t>(y) * rowbytes + static_cast<std::size_t>(x) * pixel_bytes;
        src_buf[off] = static_cast<unsigned char>((x * 7 + y * 13) & 0xFF);
        src_buf[off + pixel_bytes - 1] = static_cast<unsigned char>((x ^ y) & 0xFF);
      }
    }
    LocalEffectWorld src_w{}, dst_w{};
    src_w.data = src_buf.data();
    src_w.rowbytes = rowbytes;
    src_w.width = kWidth;
    src_w.height = kHeight;
    src_w.world_flags = pixel_bytes == 4 ? 0 : 1;
    dst_w = src_w;
    dst_w.data = dst_buf.data();

    struct DepthVisitState {
      int32_t pixel_bytes{};
      int32_t width{};
      std::vector<std::atomic<int32_t>> visits;
      std::atomic<int32_t> active{0};
      explicit DepthVisitState(int32_t pb, int32_t w, int32_t h)
          : pixel_bytes(pb), width(w), visits(static_cast<std::size_t>(w) * h) {
        for (auto& v : visits) v.store(0, std::memory_order_relaxed);
      }
    } depth_state{pixel_bytes, kWidth, kHeight};

    const auto depth_cb = [](void* opaque, int32_t x, int32_t y, void* in_px,
                             void* out_px) -> int32_t {
      auto& st = *static_cast<DepthVisitState*>(opaque);
      st.active.fetch_add(1, std::memory_order_acq_rel);
      const std::size_t idx =
          static_cast<std::size_t>(y) * st.width + static_cast<std::size_t>(x);
      st.visits[idx].fetch_add(1, std::memory_order_relaxed);
      const auto* in_bytes = static_cast<const unsigned char*>(in_px);
      auto* out_bytes = static_cast<unsigned char*>(out_px);
      for (int32_t b = 0; b < st.pixel_bytes; ++b) {
        out_bytes[b] = static_cast<unsigned char>(in_bytes[b] ^ 0x5A);
      }
      st.active.fetch_sub(1, std::memory_order_acq_rel);
      return 0;
    };

    ParallelProgressState pstate{};
    pstate.caller_tid = std::this_thread::get_id();
    g_parallel_progress_state = &pstate;
    const LegacyRect clipped_area{-4, -2, 76, 70};
    if (iterate_world_typed(parallel_input.data(), 10, 80, pixel_bytes,
                            &src_w, &clipped_area, &depth_state, depth_cb,
                            &dst_w) != 0)
      return false;
    if (depth_state.active.load(std::memory_order_acquire) != 0 ||
        pstate.wrong_thread || pstate.non_monotonic ||
        pstate.last_progress != 80 || pstate.last_total != 80)
      return false;

    for (int32_t y = 0; y < kHeight; ++y) {
      for (int32_t x = 0; x < kWidth; ++x) {
        const std::size_t idx =
            static_cast<std::size_t>(y) * kWidth + static_cast<std::size_t>(x);
        const std::size_t off =
            static_cast<std::size_t>(y) * rowbytes + static_cast<std::size_t>(x) * pixel_bytes;
        const bool inside = (x < 76 && y < 70);
        if (depth_state.visits[idx].load(std::memory_order_relaxed) != (inside ? 1 : 0))
          return false;
        if (inside) {
          if (dst_buf[off] != static_cast<unsigned char>(src_buf[off] ^ 0x5A) ||
              dst_buf[off + pixel_bytes - 1] !=
                  static_cast<unsigned char>(src_buf[off + pixel_bytes - 1] ^ 0x5A))
            return false;
        } else {
          for (int32_t b = 0; b < pixel_bytes; ++b) {
            if (dst_buf[off + b] != 0xA5) return false;
          }
        }
      }
      const std::size_t pad_off =
          static_cast<std::size_t>(y) * rowbytes + static_cast<std::size_t>(kWidth) * pixel_bytes;
      for (int32_t p = 0; p < kPadBytes; ++p) {
        if (dst_buf[pad_off + p] != 0xA5) return false;
      }
    }
  }

  // 2. Real parallelism check when >= 2 hardware threads are available.
  if (std::thread::hardware_concurrency() >= 2U) {
    constexpr int32_t kDim = 64;
    std::vector<unsigned char> buf(static_cast<std::size_t>(kDim) * kDim * 4, 1);
    LocalEffectWorld world{};
    world.data = buf.data();
    world.rowbytes = kDim * 4;
    world.width = kDim;
    world.height = kDim;
    struct ParallelProofState {
      std::thread::id caller_tid{};
      std::atomic<int32_t> active{0};
      std::atomic<int32_t> max_active{0};
      std::atomic<bool> saw_helper_thread{false};
    } proof{};
    proof.caller_tid = std::this_thread::get_id();
    const auto proof_cb = [](void* opaque, int32_t x, int32_t, void*, void*) -> int32_t {
      auto& st = *static_cast<ParallelProofState*>(opaque);
      const int32_t now = st.active.fetch_add(1, std::memory_order_acq_rel) + 1;
      int32_t prev_max = st.max_active.load(std::memory_order_relaxed);
      while (now > prev_max &&
             !st.max_active.compare_exchange_weak(prev_max, now,
                                                  std::memory_order_relaxed)) {}
      if (std::this_thread::get_id() != st.caller_tid) {
        st.saw_helper_thread.store(true, std::memory_order_release);
      }
      if (x == 0 &&
          (!st.saw_helper_thread.load(std::memory_order_acquire) ||
           st.max_active.load(std::memory_order_acquire) < 2)) {
        const auto deadline =
            std::chrono::steady_clock::now() + std::chrono::milliseconds(500);
        while (std::chrono::steady_clock::now() < deadline &&
               (!st.saw_helper_thread.load(std::memory_order_acquire) ||
                st.max_active.load(std::memory_order_acquire) < 2)) {
          std::this_thread::yield();
        }
      }
      st.active.fetch_sub(1, std::memory_order_acq_rel);
      return 0;
    };
    if (iterate_world_typed(nullptr, 0, 0, 4, nullptr, nullptr, &proof,
                            proof_cb, &world) != 0 ||
        proof.active.load(std::memory_order_acquire) != 0 ||
        !proof.saw_helper_thread.load(std::memory_order_acquire) ||
        proof.max_active.load(std::memory_order_acquire) < 2)
      return false;
  }

  // 3. Serial fallback checks: small region, overlapping buffers, nested call.
  {
    // Small region (< 4096 pixels) stays on calling thread.
    std::vector<unsigned char> small_buf(16 * 16 * 4, 0);
    LocalEffectWorld small_w{};
    small_w.data = small_buf.data();
    small_w.rowbytes = 16 * 4;
    small_w.width = 16;
    small_w.height = 16;
    struct ThreadCheckState {
      std::thread::id expected_tid{};
      std::atomic<bool> saw_other_thread{false};
      std::atomic<int32_t> calls{0};
    } small_st{};
    small_st.expected_tid = std::this_thread::get_id();
    const auto tid_cb = [](void* opaque, int32_t, int32_t, void*, void*) -> int32_t {
      auto& st = *static_cast<ThreadCheckState*>(opaque);
      if (std::this_thread::get_id() != st.expected_tid)
        st.saw_other_thread.store(true, std::memory_order_release);
      st.calls.fetch_add(1, std::memory_order_relaxed);
      return 0;
    };
    if (iterate_world_typed(nullptr, 0, 0, 4, nullptr, nullptr, &small_st,
                            tid_cb, &small_w) != 0 ||
        small_st.saw_other_thread.load(std::memory_order_acquire) ||
        small_st.calls.load(std::memory_order_relaxed) != 256)
      return false;

    // Overlapping non-identical source/destination buffers fall back to serial.
    std::vector<unsigned char> overlap_buf((64 * 64 + 1) * 4, 0);
    LocalEffectWorld ov_src{}, ov_dst{};
    ov_src.data = overlap_buf.data();
    ov_src.rowbytes = 64 * 4;
    ov_src.width = 64;
    ov_src.height = 64;
    ov_dst = ov_src;
    ov_dst.data = overlap_buf.data() + 4;
    ThreadCheckState ov_st{};
    ov_st.expected_tid = std::this_thread::get_id();
    if (iterate_world_typed(nullptr, 0, 0, 4, &ov_src, nullptr, &ov_st,
                            tid_cb, &ov_dst) != 0 ||
        ov_st.saw_other_thread.load(std::memory_order_acquire) ||
        ov_st.calls.load(std::memory_order_relaxed) != 4096)
      return false;

    // Nested iterate_world_typed inside a parallel callback runs serially
    // without deadlock.
    std::vector<unsigned char> outer_buf(64 * 64 * 4, 0);
    std::vector<unsigned char> inner_buf(64 * 64 * 4, 0);
    LocalEffectWorld outer_w{}, inner_w{};
    outer_w.data = outer_buf.data();
    outer_w.rowbytes = 64 * 4;
    outer_w.width = 64;
    outer_w.height = 64;
    inner_w = outer_w;
    inner_w.data = inner_buf.data();
    struct NestedState {
      LocalEffectWorld* inner_world{};
      std::atomic<bool> invoked{false};
      std::atomic<bool> inner_ok{false};
      std::atomic<int32_t> active{0};
    } nested_st{};
    nested_st.inner_world = &inner_w;
    const auto nested_outer_cb = [](void* opaque, int32_t, int32_t, void*,
                                    void*) -> int32_t {
      auto& st = *static_cast<NestedState*>(opaque);
      st.active.fetch_add(1, std::memory_order_acq_rel);
      bool expected = false;
      if (st.invoked.compare_exchange_strong(expected, true,
                                             std::memory_order_acq_rel)) {
        ThreadCheckState inner_check{};
        inner_check.expected_tid = std::this_thread::get_id();
        const auto inner_cb = [](void* inner_opaque, int32_t, int32_t, void*,
                                 void*) -> int32_t {
          auto& check = *static_cast<ThreadCheckState*>(inner_opaque);
          if (std::this_thread::get_id() != check.expected_tid)
            check.saw_other_thread.store(true, std::memory_order_release);
          check.calls.fetch_add(1, std::memory_order_relaxed);
          return 0;
        };
        const int32_t inner_rc = iterate_world_typed(
            nullptr, 0, 0, 4, nullptr, nullptr, &inner_check, inner_cb,
            st.inner_world);
        if (inner_rc == 0 &&
            !inner_check.saw_other_thread.load(std::memory_order_acquire) &&
            inner_check.calls.load(std::memory_order_relaxed) == 4096) {
          st.inner_ok.store(true, std::memory_order_release);
        }
      }
      st.active.fetch_sub(1, std::memory_order_acq_rel);
      return 0;
    };
    if (iterate_world_typed(nullptr, 0, 0, 4, nullptr, nullptr, &nested_st,
                            nested_outer_cb, &outer_w) != 0 ||
        nested_st.active.load(std::memory_order_acquire) != 0 ||
        !nested_st.inner_ok.load(std::memory_order_acquire))
      return false;
  }

  // 4. Error, abort, progress-error, and join-before-return.
  {
    std::vector<unsigned char> buf(64 * 128 * 4, 0);
    LocalEffectWorld w{};
    w.data = buf.data();
    w.rowbytes = 64 * 4;
    w.width = 64;
    w.height = 128;
    struct FailState {
      std::atomic<int32_t> active{0};
      int32_t fail_row{-1};
    } fstate{};
    fstate.fail_row = 20;
    const auto fail_cb = [](void* opaque, int32_t x, int32_t y, void*,
                            void*) -> int32_t {
      auto& st = *static_cast<FailState*>(opaque);
      st.active.fetch_add(1, std::memory_order_acq_rel);
      const int32_t rc = (y == st.fail_row && x == 0) ? 77 : 0;
      st.active.fetch_sub(1, std::memory_order_acq_rel);
      return rc;
    };
    if (iterate_world_typed(nullptr, 0, 0, 4, nullptr, nullptr, &fstate,
                            fail_cb, &w) != 77 ||
        fstate.active.load(std::memory_order_acquire) != 0)
      return false;

    // Abort callback cancellation: hold helper threads on stop_helpers while
    // the calling thread completes a row immediately, guaranteeing done < rows
    // when abort_callback runs regardless of core count or scheduler load.
    fstate.fail_row = -1;
    ParallelProgressState abort_st{};
    abort_st.caller_tid = std::this_thread::get_id();
    abort_st.abort_on_call = 1;
    g_parallel_progress_state = &abort_st;
    const auto deterministic_abort_cb = [](void* opaque, int32_t x, int32_t,
                                           void*, void*) -> int32_t {
      auto& st = *static_cast<FailState*>(opaque);
      st.active.fetch_add(1, std::memory_order_acq_rel);
      auto* pstate = g_parallel_progress_state;
      if (x == 0 && pstate &&
          std::this_thread::get_id() != pstate->caller_tid) {
        const auto deadline =
            std::chrono::steady_clock::now() + std::chrono::milliseconds(2000);
        while (!pstate->stop_helpers.load(std::memory_order_acquire) &&
               std::chrono::steady_clock::now() < deadline) {
          std::this_thread::yield();
        }
      }
      st.active.fetch_sub(1, std::memory_order_acq_rel);
      return 0;
    };
    if (iterate_world_typed(parallel_input.data(), 0, 128, 4, nullptr, nullptr,
                            &fstate, deterministic_abort_cb, &w) != 1 ||
        abort_st.wrong_thread ||
        fstate.active.load(std::memory_order_acquire) != 0)
      return false;

    // Progress callback error.
    ParallelProgressState prog_err_st{};
    prog_err_st.caller_tid = std::this_thread::get_id();
    prog_err_st.progress_error_on_call = 1;
    g_parallel_progress_state = &prog_err_st;
    if (iterate_world_typed(parallel_input.data(), 0, 128, 4, nullptr, nullptr,
                            &fstate, deterministic_abort_cb, &w) != 91 ||
        prog_err_st.wrong_thread ||
        fstate.active.load(std::memory_order_acquire) != 0)
      return false;
  }

  // 5. Thread-creation failure fallback (both 0 spawned and partial pool).
  {
    struct SpawnHookReset {
      ~SpawnHookReset() noexcept { g_iterate_test_fail_spawn_after = -1; }
    } reset_hook;
    std::vector<unsigned char> buf(64 * 64 * 4, 0);
    LocalEffectWorld w{};
    w.data = buf.data();
    w.rowbytes = 64 * 4;
    w.width = 64;
    w.height = 64;
    for (const int32_t fail_after : {0, 1}) {
      g_iterate_test_fail_spawn_after = fail_after;
      std::atomic<int32_t> visits{0};
      std::atomic<int32_t> active{0};
      struct CountState {
        std::atomic<int32_t>* visits{};
        std::atomic<int32_t>* active{};
      } cst{&visits, &active};
      const auto count_cb = [](void* opaque, int32_t, int32_t, void*,
                               void*) -> int32_t {
        auto& st = *static_cast<CountState*>(opaque);
        st.active->fetch_add(1, std::memory_order_acq_rel);
        st.visits->fetch_add(1, std::memory_order_relaxed);
        st.active->fetch_sub(1, std::memory_order_acq_rel);
        return 0;
      };
      if (iterate_world_typed(nullptr, 0, 0, 4, nullptr, nullptr, &cst,
                              count_cb, &w) != 0 ||
          visits.load(std::memory_order_relaxed) != 4096 ||
          active.load(std::memory_order_acquire) != 0)
        return false;
    }
  }

  // 6. C++ exception and (on Windows) SEH exception raised inside a parallel
  //    pixel callback are safely caught, all workers join before return, and
  //    iterate returns an error. Guard the parallel iterate_world_typed path
  //    on hardware_concurrency() >= 2U (since 1-vCPU hosts take the unguarded
  //    serial path), while always verifying run_iterate_row_guarded directly.
  {
    std::vector<unsigned char> buf(64 * 128 * 4, 0);
    LocalEffectWorld w{};
    w.data = buf.data();
    w.rowbytes = 64 * 4;
    w.width = 64;
    w.height = 128;
    std::atomic<int32_t> active{0};
    const auto cpp_throw_cb = [](void* opaque, int32_t x, int32_t y, void*,
                                 void*) -> int32_t {
      auto& act = *static_cast<std::atomic<int32_t>*>(opaque);
      act.fetch_add(1, std::memory_order_acq_rel);
      if (y == 24 && x == 0) {
        act.fetch_sub(1, std::memory_order_acq_rel);
        throw std::runtime_error("simulated callback C++ exception");
      }
      act.fetch_sub(1, std::memory_order_acq_rel);
      return 0;
    };
    if (run_iterate_row_guarded(24, 0, 64, 4, false, nullptr, 0, buf.data(),
                                64 * 4, &active, cpp_throw_cb) !=
            kPfErrInternalStructDamaged ||
        active.load(std::memory_order_acquire) != 0)
      return false;
    if (std::thread::hardware_concurrency() >= 2U) {
      if (iterate_world_typed(nullptr, 0, 0, 4, nullptr, nullptr, &active,
                              cpp_throw_cb, &w) != kPfErrInternalStructDamaged ||
          active.load(std::memory_order_acquire) != 0)
        return false;
    }
  }
#ifdef _WIN32
  {
    std::vector<unsigned char> buf(64 * 128 * 4, 0);
    LocalEffectWorld w{};
    w.data = buf.data();
    w.rowbytes = 64 * 4;
    w.width = 64;
    w.height = 128;
    std::atomic<int32_t> active{0};
    const auto seh_cb = [](void* opaque, int32_t x, int32_t y, void*,
                           void*) -> int32_t {
      auto& act = *static_cast<std::atomic<int32_t>*>(opaque);
      act.fetch_add(1, std::memory_order_acq_rel);
      if (y == 32 && x == 0) {
        act.fetch_sub(1, std::memory_order_acq_rel);
        RaiseException(0xE0001747U, 0, 0, nullptr);
      }
      act.fetch_sub(1, std::memory_order_acq_rel);
      return 0;
    };
    if (run_iterate_row_guarded(32, 0, 64, 4, false, nullptr, 0, buf.data(),
                                64 * 4, &active, seh_cb) !=
            kPfErrInternalStructDamaged ||
        active.load(std::memory_order_acquire) != 0)
      return false;
    if (std::thread::hardware_concurrency() >= 2U) {
      if (iterate_world_typed(nullptr, 0, 0, 4, nullptr, nullptr, &active,
                              seh_cb, &w) != kPfErrInternalStructDamaged ||
          active.load(std::memory_order_acquire) != 0)
        return false;
    }
  }
#endif

  // 7. Cross-thread registered world resolution and foreign world rejection
  //    inside parallel pixel callbacks.
  {
    std::vector<unsigned char> buf(64 * 64 * 4, 0);
    std::vector<unsigned char> reg_buf(4 * 4 * 4, 0x22);
    std::vector<unsigned char> foreign_buf(4 * 4 * 4, 0x33);
    LocalEffectWorld w{}, reg_w{}, foreign_w{};
    w.data = buf.data();
    w.rowbytes = 64 * 4;
    w.width = 64;
    w.height = 64;
    reg_w.data = reg_buf.data();
    reg_w.rowbytes = 4 * 4;
    reg_w.width = 4;
    reg_w.height = 4;
    foreign_w.data = foreign_buf.data();
    foreign_w.rowbytes = 4 * 4;
    foreign_w.width = 4;
    foreign_w.height = 4;

    DispatchWorldFormatScope scope;
    if (!scope.register_world(&reg_w, kPixelFormatArgb32)) return false;
    struct CrossThreadWorldState {
      LocalEffectWorld* reg_world{};
      LocalEffectWorld* foreign_world{};
      std::atomic<bool> failed{false};
      std::atomic<int32_t> checked_rows{0};
    } ct_state{&reg_w, &foreign_w};
    const auto ct_cb = [](void* opaque, int32_t x, int32_t, void*,
                          void*) -> int32_t {
      if (x != 0) return 0;
      auto& st = *static_cast<CrossThreadWorldState*>(opaque);
      DispatchWorldFormat resolved{};
      if (!aexcompat::world_safety::resolve_registered_dispatch_world(
              st.reg_world, resolved) ||
          resolved.pixel_format != kPixelFormatArgb32) {
        st.failed.store(true, std::memory_order_release);
      }
      DispatchWorldFormat foreign_resolved{};
      if (aexcompat::world_safety::resolve_registered_dispatch_world(
              st.foreign_world, foreign_resolved)) {
        st.failed.store(true, std::memory_order_release);
      }
      st.checked_rows.fetch_add(1, std::memory_order_relaxed);
      return 0;
    };
    if (iterate_world_typed(nullptr, 0, 0, 4, nullptr, nullptr, &ct_state,
                            ct_cb, &w) != 0 ||
        ct_state.failed.load(std::memory_order_acquire) ||
        ct_state.checked_rows.load(std::memory_order_relaxed) != 64)
      return false;
  }

  g_parallel_progress_state = nullptr;
  g_iterate_interaction_test = nullptr;
  return true;
}
