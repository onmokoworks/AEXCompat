// Self-test for the Sweet Pea bootstrap decision (issue #1279): U.dll's own
// `U_SP_Birth` is preferred over starting ae_sweetpea directly, because only
// that path registers the host plug-in whose Startup message makes
// `U_SP_GetSPBasicSuite` stop answering 11. The decision is asked on every
// suite acquire (the suite resolver is not cached), so what it must pin is
// how often it lets an attempt through: once per attempt key, never again
// after a failure on that same key, and re-entrantly safe because the attempt
// is recorded before the call. Teardown has to unwind through whichever layer
// actually started Sweet Pea, on the mapping it started, and through neither
// when this process never started it.
//
// This covers the pure decision only; the glue in
// worker_host_suite_wiring.cpp that feeds it GetModuleHandleW/GetProcAddress
// and calls U_SP_Birth is exercised by the real worker.
#include "worker_pica_component_lock.hpp"
#include "worker_sweetpea_bootstrap.hpp"

#include <atomic>
#include <cstddef>
#include <cstdio>
#include <string>
#include <thread>
#include <utility>
#include <vector>

namespace {

namespace sweetpea = aexcompat::worker_runtime::sweetpea_bootstrap;

using sweetpea::Decision;
using sweetpea::State;

const char* name(Decision decision) {
  switch (decision) {
    case Decision::AlreadyBootstrappedThroughU: return "already_through_u";
    case Decision::CallUSpBirth: return "call_u_sp_birth";
    case Decision::StartDirectly: return "start_directly";
    case Decision::Nothing: return "nothing";
  }
  return "?";
}

struct Failures {
  std::vector<std::string> messages;

  void expect(const char* label, Decision expected, Decision actual) {
    if (expected == actual) return;
    messages.push_back(std::string(label) + ":expected=" + name(expected) +
                       ":actual=" + name(actual));
  }
  void expect(const char* label, unsigned long expected,
              unsigned long actual) {
    if (expected == actual) return;
    messages.push_back(std::string(label) +
                       ":expected=" + std::to_string(expected) +
                       ":actual=" + std::to_string(actual));
  }
  void expect(const char* label, const void* expected, const void* actual) {
    if (expected == actual) return;
    messages.push_back(std::string(label) +
                       (expected ? ":expected=module" : ":expected=null") +
                       (actual ? ":actual=module" : ":actual=null"));
  }
  void expect(const char* label, bool expected, bool actual) {
    if (expected == actual) return;
    messages.push_back(std::string(label) +
                       (expected ? ":expected=true:actual=false"
                                 : ":expected=false:actual=true"));
  }
};

// Drives the decision the way ensure_sweetpea_started does: record the
// attempt first, then apply the outcome. `asks` is how many suite acquires
// arrive; the counters in State say how many attempts they produced.
void drive(State& state, HMODULE u_module, bool u_sp_birth_exported,
           HMODULE sweetpea_module, const std::wstring& directory,
           bool u_succeeds, bool direct_succeeds, int asks) {
  for (int index = 0; index < asks; ++index) {
    switch (sweetpea::decide(state, u_module, u_sp_birth_exported,
                             sweetpea_module, directory)) {
      case Decision::AlreadyBootstrappedThroughU:
      case Decision::Nothing:
        break;
      case Decision::CallUSpBirth:
        sweetpea::begin_u_sp_birth(state, u_module);
        sweetpea::finish_u_sp_birth(state, u_module, u_succeeds);
        break;
      case Decision::StartDirectly:
        sweetpea::begin_direct_attempt(state, directory);
        sweetpea::note_direct_module(state, sweetpea_module);
        // A start that succeeded initialized SP too. The case where the
        // two differ (SPInit ok, SPStartupPlugins failed) is driven
        // explicitly below rather than through this helper, because it
        // is the one the teardown debt turns on.
        sweetpea::finish_direct_start(state, direct_succeeds,
                                      direct_succeeds);
        break;
    }
  }
}

}  // namespace

#ifdef AEXCOMPAT_SELFTEST_ENTRY
int AEXCOMPAT_SELFTEST_ENTRY()
#else
int main()
#endif
{
  // Fake mappings: only identity matters to the latch.
  alignas(16) static unsigned char first_mapping[16]{};
  alignas(16) static unsigned char second_mapping[16]{};
  alignas(16) static unsigned char sp_mapping[16]{};
  const HMODULE first = reinterpret_cast<HMODULE>(first_mapping);
  const HMODULE second = reinterpret_cast<HMODULE>(second_mapping);
  const HMODULE sweetpea_module = reinterpret_cast<HMODULE>(sp_mapping);
  const std::wstring dir_a = L"a";
  const std::wstring dir_b = L"b";

  Failures failures;
  std::size_t checks = 0;
  const auto check = [&](auto&&... args) {
    ++checks;
    failures.expect(std::forward<decltype(args)>(args)...);
  };

  // A closure with U.dll takes U's bootstrap, and ten acquires produce one
  // attempt, not ten.
  {
    State state;
    check("u_dll_present_prefers_u_sp_birth", Decision::CallUSpBirth,
          sweetpea::decide(state, first, true, sweetpea_module, dir_a));
    drive(state, first, true, sweetpea_module, dir_a, true, true, 10);
    check("u_bootstrap_is_attempted_once", 1UL,
          static_cast<unsigned long>(state.u_attempts));
    check("u_bootstrap_never_starts_sweetpea_directly", 0UL,
          static_cast<unsigned long>(state.direct_attempts));
    check("u_bootstrap_is_done", Decision::AlreadyBootstrappedThroughU,
          sweetpea::decide(state, first, true, sweetpea_module, dir_a));
    // A member without U.dll afterwards must not start Sweet Pea again, and
    // neither must a second U.dll mapping or a different directory.
    check("absent_member_after_u_bootstrap",
          Decision::AlreadyBootstrappedThroughU,
          sweetpea::decide(state, nullptr, false, nullptr, dir_b));
    check("second_mapping_after_u_bootstrap",
          Decision::AlreadyBootstrappedThroughU,
          sweetpea::decide(state, second, true, sweetpea_module, dir_b));
    check("teardown_runs_on_the_bootstrapped_mapping",
          static_cast<const void*>(first),
          static_cast<const void*>(sweetpea::teardown_u_module(state)));
    check("u_bootstrap_does_not_tear_down_ae_sweetpea", false,
          sweetpea::teardown_sweetpea_directly(state));
  }

  // No U.dll in the closure: the direct ae_sweetpea start is what is left,
  // and it too is attempted once however many acquires arrive.
  {
    State state;
    check("no_u_dll_starts_directly", Decision::StartDirectly,
          sweetpea::decide(state, nullptr, false, sweetpea_module, dir_a));
    drive(state, nullptr, false, sweetpea_module, dir_a, true, true, 10);
    check("direct_start_is_attempted_once", 1UL,
          static_cast<unsigned long>(state.direct_attempts));
    check("direct_start_tears_down_through_sweetpea", true,
          sweetpea::teardown_sweetpea_directly(state));
    check("direct_start_has_no_u_teardown_module",
          static_cast<const void*>(nullptr),
          static_cast<const void*>(sweetpea::teardown_u_module(state)));
    // A later member from another directory must not restart it.
    check("started_sweetpea_is_not_restarted_for_a_new_member",
          Decision::Nothing,
          sweetpea::decide(state, nullptr, false, sweetpea_module, dir_b));
    // The member that finally maps U.dll still runs U's bootstrap: the
    // direct start left the adapter unregistered, which is the whole point.
    check("later_u_dll_member_still_births", Decision::CallUSpBirth,
          sweetpea::decide(state, first, true, sweetpea_module, dir_a));
    drive(state, first, true, sweetpea_module, dir_a, true, true, 5);
    check("late_u_bootstrap_is_attempted_once", 1UL,
          static_cast<unsigned long>(state.u_attempts));
    check("late_u_bootstrap_switches_teardown",
          static_cast<const void*>(first),
          static_cast<const void*>(sweetpea::teardown_u_module(state)));
    // The SPInit this process ran is still owed its SPTerm: U starting on
    // top does not unwind it.
    check("late_u_bootstrap_keeps_the_sweetpea_teardown", true,
          sweetpea::teardown_sweetpea_directly(state));
  }

  // Sweet Pea never started: teardown must touch neither layer, because
  // ae_sweetpea can be mapped by a closure this host never started.
  {
    State state;
    check("unstarted_has_no_u_teardown_module",
          static_cast<const void*>(nullptr),
          static_cast<const void*>(sweetpea::teardown_u_module(state)));
    check("unstarted_does_not_tear_down_ae_sweetpea", false,
          sweetpea::teardown_sweetpea_directly(state));
    drive(state, nullptr, false, sweetpea_module, dir_a, true, false, 3);
    check("failed_direct_start_still_tears_down_nothing", false,
          sweetpea::teardown_sweetpea_directly(state));
    // An SPInit that succeeded is owed its SPTerm even when the
    // SPStartupPlugins after it failed.
    State half;
    sweetpea::begin_direct_attempt(half, dir_a);
    sweetpea::note_direct_module(half, sweetpea_module);
    sweetpea::finish_direct_start(half, /*initialized=*/true, /*started=*/false);
    check("a_started_spinit_is_torn_down_even_if_startup_failed", true,
          sweetpea::teardown_sweetpea_directly(half));
    // ...but it must not be started a second time: `SPInit` is
    // reference-counted, and a second one would make the number of
    // `SPTerm` calls owed at teardown uncountable.
    check("a_half_started_sweetpea_is_not_started_again",
          Decision::Nothing,
          sweetpea::decide(half, nullptr, false, sweetpea_module, dir_b));
    drive(half, nullptr, false, sweetpea_module, dir_b, true, false, 5);
    check("a_half_started_sweetpea_runs_no_second_spinit", 1UL,
          static_cast<unsigned long>(half.direct_attempts));
    // U's bootstrap on top is still wanted: it is what registers the
    // adapter, and it does not run a second SPInit of its own.
    check("a_half_started_sweetpea_still_takes_u", Decision::CallUSpBirth,
          sweetpea::decide(half, first, true, sweetpea_module, dir_b));
  }

  // The wiring decides on the mapping it can see (null when ae_sweetpea is not
  // mapped yet) and records the handle the load produced. The key must settle
  // on the recorded handle, not on the one the decision saw.
  {
    State state;
    check("unmapped_sweetpea_is_asked", Decision::StartDirectly,
          sweetpea::decide(state, nullptr, false, nullptr, dir_a));
    sweetpea::begin_direct_attempt(state, dir_a);
    sweetpea::note_direct_module(state, sweetpea_module);
    sweetpea::finish_direct_start(state, false, false);
    check("the_loaded_handle_becomes_the_key", Decision::Nothing,
          sweetpea::decide(state, nullptr, false, sweetpea_module, dir_a));
    check("another_directory_is_still_asked", Decision::StartDirectly,
          sweetpea::decide(state, nullptr, false, sweetpea_module, dir_b));
  }

  // A U.dll mapping without the export never blocks the direct start.
  {
    State state;
    check("u_dll_without_the_export_starts_directly", Decision::StartDirectly,
          sweetpea::decide(state, first, false, sweetpea_module, dir_a));
  }

  // A failed U_SP_Birth is recorded against its mapping and not retried on
  // it, but the direct start still happens and a later mapping is asked.
  {
    State state;
    drive(state, first, true, sweetpea_module, dir_a, false, true, 10);
    check("failed_u_bootstrap_is_attempted_once", 1UL,
          static_cast<unsigned long>(state.u_attempts));
    check("failed_u_bootstrap_falls_back_to_one_direct_start", 1UL,
          static_cast<unsigned long>(state.direct_attempts));
    check("failed_mapping_is_not_retried", Decision::Nothing,
          sweetpea::decide(state, first, true, sweetpea_module, dir_a));
    check("a_different_mapping_is_still_tried", Decision::CallUSpBirth,
          sweetpea::decide(state, second, true, sweetpea_module, dir_a));
    check("failed_u_bootstrap_does_not_claim_teardown",
          static_cast<const void*>(nullptr),
          static_cast<const void*>(sweetpea::teardown_u_module(state)));
  }

  // A failing direct start is not retried on the same attempt key: the
  // decision is asked on every suite acquire, so retrying there would re-run
  // LoadLibraryEx and SPInit per acquire. A newly mapped ae_sweetpea, or a
  // member admitted from a different directory (the sealed load resolves from
  // that directory), is a different key and is asked.
  {
    State state;
    // The load never found ae_sweetpea, so no SPInit ran and the retry
    // on a new key is still open.
    drive(state, nullptr, false, nullptr, dir_a, true, false, 10);
    check("failed_direct_start_is_attempted_once_per_key", 1UL,
          static_cast<unsigned long>(state.direct_attempts));
    check("failed_direct_start_is_not_retried_on_the_same_key",
          Decision::Nothing,
          sweetpea::decide(state, nullptr, false, nullptr, dir_a));
    check("a_member_from_another_directory_is_asked", Decision::StartDirectly,
          sweetpea::decide(state, nullptr, false, nullptr, dir_b));
    drive(state, nullptr, false, nullptr, dir_b, true, false, 4);
    check("the_new_directory_is_also_attempted_once", 2UL,
          static_cast<unsigned long>(state.direct_attempts));
    check("a_newly_mapped_sweetpea_is_asked", Decision::StartDirectly,
          sweetpea::decide(state, nullptr, false, sweetpea_module, dir_b));
  }

  // Re-entrancy: U_SP_Birth ends in SPStartupPlugins, which can acquire a
  // suite and re-enter the decision before the call returns. Because the
  // attempt is recorded first, that inner ask must not start a second
  // bootstrap.
  {
    State state;
    check("reentrant_ask_before_the_call", Decision::CallUSpBirth,
          sweetpea::decide(state, first, true, sweetpea_module, dir_a));
    sweetpea::begin_u_sp_birth(state, first);
    // Not StartDirectly: U's own SPInit is still in flight inside that call.
    check("reentrant_ask_during_the_call", Decision::Nothing,
          sweetpea::decide(state, first, true, sweetpea_module, dir_a));
    sweetpea::finish_u_sp_birth(state, first, true);
    check("reentrancy_leaves_one_u_attempt", 1UL,
          static_cast<unsigned long>(state.u_attempts));
    check("reentrancy_starts_no_direct_bootstrap", 0UL,
          static_cast<unsigned long>(state.direct_attempts));
  }

  // Same for the direct start: a suite acquire from inside SPStartupPlugins
  // must not be answered with "start it again".
  {
    State state;
    sweetpea::begin_direct_attempt(state, dir_a);
    sweetpea::note_direct_module(state, sweetpea_module);
    check("reentrant_ask_during_the_direct_call", Decision::Nothing,
          sweetpea::decide(state, nullptr, false, sweetpea_module, dir_a));
    // Not even U's bootstrap, which would run SPInit underneath the one that
    // has not returned yet.
    check("reentrant_ask_during_the_direct_call_with_u", Decision::Nothing,
          sweetpea::decide(state, first, true, sweetpea_module, dir_a));
    sweetpea::finish_direct_start(state, true, true);
    check("u_bootstrap_resumes_after_the_direct_call", Decision::CallUSpBirth,
          sweetpea::decide(state, first, true, sweetpea_module, dir_a));
    check("direct_reentrancy_leaves_one_attempt", 1UL,
          static_cast<unsigned long>(state.direct_attempts));
  }

  // Bravo load coordination: the first caller opens the in-flight attempt and
  // blocks in its loader while a second caller enters through the released
  // component mutex. The second caller must observe InFlight (not Absent or a
  // second load), and the first must prefer the mapping observed after it
  // reacquires the lock over its loader's stale answer.
  {
    namespace pica = aexcompat::worker_runtime::pica_component_lock;
    std::recursive_mutex mutex;
    std::unique_lock<std::recursive_mutex> lock(mutex);
    pica::LoadState state;
    check("bravo_first_caller_starts_load", true,
          pica::decide(state, false) == pica::LoadDecision::StartLoad);
    pica::begin_load(state);
    std::atomic<bool> second_saw_in_flight{false};
    const HMODULE loaded = pica::load_outside_component_lock(
        lock,
        [&] {
          std::thread reentrant([&] {
            std::lock_guard<std::recursive_mutex> other_thread_lock(mutex);
            second_saw_in_flight.store(
                pica::decide(state, true) == pica::LoadDecision::InFlight,
                std::memory_order_release);
          });
          reentrant.join();
          return first;
        },
        [&] { return second; },
        [&](HMODULE) { pica::finish_load(state); });
    check("bravo_second_caller_saw_in_flight", true,
          second_saw_in_flight.load(std::memory_order_acquire));
    check("bravo_reobserves_mapping_after_load", static_cast<const void*>(second),
          static_cast<const void*>(loaded));
    check("bravo_load_is_attempted_once", 1UL,
          static_cast<unsigned long>(state.attempts));
    check("bravo_failed_key_becomes_absent_not_retry", true,
          pica::decide(state, false) == pica::LoadDecision::Absent);
    check("bravo_initiator_reacquires_after_load", true, lock.owns_lock());
  }

  // The same coordinator drives ae_sweetpea, with Sweet Pea's mapping-and-
  // directory keyed state. Its re-entrant caller must see Nothing while the
  // load is in flight, then exactly one direct start consumes the re-observed
  // mapping.
  {
    namespace pica = aexcompat::worker_runtime::pica_component_lock;
    std::recursive_mutex mutex;
    std::unique_lock<std::recursive_mutex> lock(mutex);
    State state;
    sweetpea::begin_direct_attempt(state, dir_a);
    std::atomic<bool> second_saw_nothing{false};
    const HMODULE loaded = pica::load_outside_component_lock(
        lock,
        [&] {
          std::thread reentrant([&] {
            std::lock_guard<std::recursive_mutex> other_thread_lock(mutex);
            second_saw_nothing.store(
                sweetpea::decide(state, nullptr, false, nullptr, dir_a) ==
                    Decision::Nothing,
                std::memory_order_release);
          });
          reentrant.join();
          return first;
        },
        [&] { return sweetpea_module; },
        [](HMODULE) {});
    sweetpea::note_direct_module(state, loaded);
    sweetpea::finish_direct_start(state, true, true);
    check("sweetpea_second_caller_saw_nothing", true,
          second_saw_nothing.load(std::memory_order_acquire));
    check("sweetpea_reobserves_mapping_after_load",
          static_cast<const void*>(sweetpea_module),
          static_cast<const void*>(loaded));
    check("sweetpea_records_reobserved_mapping",
          static_cast<const void*>(sweetpea_module),
          static_cast<const void*>(state.attempted_sweetpea_module));
    check("sweetpea_load_and_start_are_attempted_once", 1UL,
          static_cast<unsigned long>(state.direct_attempts));
  }

  std::string joined;
  for (const auto& message : failures.messages) {
    if (!joined.empty()) joined += ",";
    joined += "\"" + message + "\"";
  }
  std::printf(
      "{\"worker_sweetpea_bootstrap_selftest\":\"%s\",\"checks\":%zu,"
      "\"failures\":[%s]}\n",
      failures.messages.empty() ? "passed" : "failed", checks,
      joined.c_str());
  return failures.messages.empty() ? 0 : 1;
}
