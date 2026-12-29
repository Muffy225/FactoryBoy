/*
 * FactoryBoy pure transition engine - C ABI version 1 implementation.
 *
 * Pure C++20: no STL containers, no allocation, no exceptions, no RTTI,
 * no I/O, no globals, no clock, and no IDs. Compiled with
 * -fno-exceptions -fno-rtti.
 */
#include "factoryboy_engine.h"

#include <cstddef>
#include <cstdint>
#include <type_traits>

/* Compile-time ABI layout checks: C++ layout must stay in lockstep with Rust. */
static_assert(sizeof(fb_transition_input) == 32,
              "fb_transition_input must be 32 bytes");
static_assert(sizeof(fb_transition_output) == 20,
              "fb_transition_output must be 20 bytes");

static_assert(offsetof(fb_transition_input, abi_version) == 0, "abi_version offset");
static_assert(offsetof(fb_transition_input, current_status) == 4, "current_status offset");
static_assert(offsetof(fb_transition_input, current_cycle_no) == 8, "current_cycle_no offset");
static_assert(offsetof(fb_transition_input, expected_status) == 12, "expected_status offset");
static_assert(offsetof(fb_transition_input, expected_cycle_no) == 16, "expected_cycle_no offset");
static_assert(offsetof(fb_transition_input, event_type) == 20, "event_type offset");
static_assert(offsetof(fb_transition_input, actor_role) == 24, "actor_role offset");
static_assert(offsetof(fb_transition_input, reopen_reason) == 28, "reopen_reason offset");

static_assert(offsetof(fb_transition_output, decision) == 0, "decision offset");
static_assert(offsetof(fb_transition_output, next_status) == 4, "next_status offset");
static_assert(offsetof(fb_transition_output, next_cycle_no) == 8, "next_cycle_no offset");
static_assert(offsetof(fb_transition_output, cycle_increment) == 12, "cycle_increment offset");
static_assert(offsetof(fb_transition_output, normalized_reason) == 16, "normalized_reason offset");

static_assert(std::is_same<decltype(fb_transition_input::abi_version), uint32_t>::value,
              "abi_version must be uint32_t");
static_assert(std::is_same<decltype(fb_transition_input::current_status), int32_t>::value,
              "int32_t fields required");
static_assert(std::is_same<decltype(fb_transition_output::decision), int32_t>::value,
              "int32_t fields required");

namespace {

inline void zero_output(fb_transition_output *out) noexcept {
    out->decision = 0;
    out->next_status = 0;
    out->next_cycle_no = 0;
    out->cycle_increment = 0;
    out->normalized_reason = 0;
}

inline bool status_in_range(int32_t status) noexcept {
    return status >= FB_STATUS_NONE && status <= FB_STATUS_REOPENED;
}

/* Input-shape validation only; independent of current vs expected matching. */
inline bool is_valid_input(const fb_transition_input &in) noexcept {
    if (in.abi_version != FB_ENGINE_ABI_VERSION) {
        return false;
    }
    if (!status_in_range(in.current_status) || !status_in_range(in.expected_status)) {
        return false;
    }
    if (in.current_status == FB_STATUS_NONE) {
        if (in.current_cycle_no != 0) {
            return false;
        }
    } else if (in.current_cycle_no < 1) {
        return false;
    }
    if (in.expected_status == FB_STATUS_NONE) {
        if (in.expected_cycle_no != 0) {
            return false;
        }
    } else if (in.expected_cycle_no < 1) {
        return false;
    }
    if (in.event_type < FB_EVENT_CREATE || in.event_type > FB_EVENT_REOPEN) {
        return false;
    }
    if (in.actor_role < FB_ROLE_OPERATOR_REPORTER || in.actor_role > FB_ROLE_OWNER_MANAGER) {
        return false;
    }
    if (in.reopen_reason < FB_REASON_NONE || in.reopen_reason > FB_REASON_RECURRENCE) {
        return false;
    }
    /* Reason shape: only Reopen may carry a reason, and only one of two. */
    if (in.event_type == FB_EVENT_REOPEN) {
        if (in.reopen_reason != FB_REASON_FAILED_VERIFICATION &&
            in.reopen_reason != FB_REASON_RECURRENCE) {
            return false;
        }
    } else if (in.reopen_reason != FB_REASON_NONE) {
        return false;
    }
    return true;
}

/*
 * Cycle arithmetic: cycle_no increments by one only on entry to Reopened.
 * Computed in unsigned space so an out-of-range caller cannot trigger signed
 * overflow UB; practical cycles are far below INT32_MAX.
 */
inline int32_t incremented_cycle(int32_t current_cycle_no) noexcept {
    const uint32_t next = static_cast<uint32_t>(current_cycle_no) + 1u;
    return static_cast<int32_t>(next);
}

struct StructuralResult {
    bool structural_ok;
    int32_t next_status;
    int32_t next_cycle_no;
    int32_t cycle_increment;
    int32_t normalized_reason;
    int32_t allowed_role_a;
    int32_t allowed_role_b; /* 0 means "no second allowed role" */
};

/*
 * Structural transition matrix (status x event x reason pairing).
 * Role authorization is checked separately, after structure succeeds.
 */
inline StructuralResult evaluate_structure(const fb_transition_input &in) noexcept {
    StructuralResult result{
        false,
        FB_STATUS_NONE,
        in.current_cycle_no,
        0,
        FB_REASON_NONE,
        0,
        0,
    };

    switch (in.event_type) {
        case FB_EVENT_CREATE:
            if (in.current_status == FB_STATUS_NONE) {
                result.structural_ok = true;
                result.next_status = FB_STATUS_NEW;
                result.next_cycle_no = 1;
                result.cycle_increment = 1;
                result.normalized_reason = FB_REASON_NONE;
                result.allowed_role_a = FB_ROLE_OPERATOR_REPORTER;
            }
            break;

        case FB_EVENT_ACKNOWLEDGE:
            if (in.current_status == FB_STATUS_NEW ||
                in.current_status == FB_STATUS_REOPENED) {
                result.structural_ok = true;
                result.next_status = FB_STATUS_ACKNOWLEDGED;
                result.next_cycle_no = in.current_cycle_no;
                result.cycle_increment = 0;
                result.normalized_reason = FB_REASON_NONE;
                result.allowed_role_a = FB_ROLE_SUPERVISOR_TECHNICIAN;
            }
            break;

        case FB_EVENT_RESOLVE:
            if (in.current_status == FB_STATUS_ACKNOWLEDGED) {
                result.structural_ok = true;
                result.next_status = FB_STATUS_RESOLVED;
                result.next_cycle_no = in.current_cycle_no;
                result.cycle_increment = 0;
                result.normalized_reason = FB_REASON_NONE;
                result.allowed_role_a = FB_ROLE_SUPERVISOR_TECHNICIAN;
            }
            break;

        case FB_EVENT_VERIFY:
            if (in.current_status == FB_STATUS_RESOLVED) {
                result.structural_ok = true;
                result.next_status = FB_STATUS_VERIFIED;
                result.next_cycle_no = in.current_cycle_no;
                result.cycle_increment = 0;
                result.normalized_reason = FB_REASON_NONE;
                result.allowed_role_a = FB_ROLE_OPERATOR_REPORTER;
                result.allowed_role_b = FB_ROLE_OWNER_MANAGER;
            }
            break;

        case FB_EVENT_STILL_DOWN:
            if (in.current_status == FB_STATUS_RESOLVED) {
                result.structural_ok = true;
                result.next_status = FB_STATUS_REOPENED;
                result.next_cycle_no = incremented_cycle(in.current_cycle_no);
                result.cycle_increment = 1;
                result.normalized_reason = FB_REASON_STILL_DOWN;
                result.allowed_role_a = FB_ROLE_OPERATOR_REPORTER;
            }
            break;

        case FB_EVENT_REOPEN:
            if ((in.current_status == FB_STATUS_RESOLVED &&
                 in.reopen_reason == FB_REASON_FAILED_VERIFICATION) ||
                (in.current_status == FB_STATUS_VERIFIED &&
                 in.reopen_reason == FB_REASON_RECURRENCE)) {
                result.structural_ok = true;
                result.next_status = FB_STATUS_REOPENED;
                result.next_cycle_no = incremented_cycle(in.current_cycle_no);
                result.cycle_increment = 1;
                result.normalized_reason = in.reopen_reason;
                result.allowed_role_a = FB_ROLE_OWNER_MANAGER;
            }
            break;

        default:
            break;
    }

    return result;
}

inline bool role_allowed(const StructuralResult &result, int32_t actor_role) noexcept {
    return actor_role == result.allowed_role_a ||
           (result.allowed_role_b != 0 && actor_role == result.allowed_role_b);
}

} /* namespace */

extern "C" {

uint32_t fb_engine_abi_version(void) {
    return FB_ENGINE_ABI_VERSION;
}

int32_t fb_validate_transition(const fb_transition_input *in,
                               fb_transition_output *out) {
    if (out != nullptr) {
        zero_output(out);
    }
    if (in == nullptr || out == nullptr) {
        if (out != nullptr) {
            out->decision = FB_DECISION_INVALID_INPUT;
        }
        return FB_DECISION_INVALID_INPUT;
    }

    if (!is_valid_input(*in)) {
        out->decision = FB_DECISION_INVALID_INPUT;
        return FB_DECISION_INVALID_INPUT;
    }

    if (in->current_status != in->expected_status ||
        in->current_cycle_no != in->expected_cycle_no) {
        out->decision = FB_DECISION_STALE_STATE;
        return FB_DECISION_STALE_STATE;
    }

    const StructuralResult structural = evaluate_structure(*in);
    if (!structural.structural_ok) {
        out->decision = FB_DECISION_INVALID_TRANSITION;
        return FB_DECISION_INVALID_TRANSITION;
    }

    if (!role_allowed(structural, in->actor_role)) {
        out->decision = FB_DECISION_ROLE_NOT_ALLOWED;
        return FB_DECISION_ROLE_NOT_ALLOWED;
    }

    out->decision = FB_DECISION_ALLOWED;
    out->next_status = structural.next_status;
    out->next_cycle_no = structural.next_cycle_no;
    out->cycle_increment = structural.cycle_increment;
    out->normalized_reason = structural.normalized_reason;
    return FB_DECISION_ALLOWED;
}

} /* extern "C" */
