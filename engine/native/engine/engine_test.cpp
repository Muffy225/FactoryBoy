/*
 * Native tests for the FactoryBoy pure transition engine (C ABI v1).
 *
 * No external test framework. Exits 0 when every check passes, non-zero on
 * any failure, and prints a summary count.
 */
#include "factoryboy_engine.h"

#include <cstdint>
#include <cstdio>

namespace {

int g_checks = 0;
int g_failures = 0;

void record_failure(const char *label, int line) {
    ++g_failures;
    if (g_failures <= 25) {
        std::printf("FAIL [%s] line %d\n", label, line);
    }
}

void print_output(const char *prefix, const fb_transition_output &out) {
    std::printf(
        "%s decision=%d next_status=%d next_cycle_no=%d cycle_increment=%d normalized_reason=%d\n",
        prefix,
        static_cast<int>(out.decision),
        static_cast<int>(out.next_status),
        static_cast<int>(out.next_cycle_no),
        static_cast<int>(out.cycle_increment),
        static_cast<int>(out.normalized_reason));
}

void print_input(const fb_transition_input &in) {
    std::printf(
        "  input abi=%u current=(%d,%d) expected=(%d,%d) event=%d role=%d reason=%d\n",
        static_cast<unsigned>(in.abi_version),
        static_cast<int>(in.current_status),
        static_cast<int>(in.current_cycle_no),
        static_cast<int>(in.expected_status),
        static_cast<int>(in.expected_cycle_no),
        static_cast<int>(in.event_type),
        static_cast<int>(in.actor_role),
        static_cast<int>(in.reopen_reason));
}

fb_transition_input make_input(uint32_t abi_version,
                               int32_t current_status,
                               int32_t current_cycle_no,
                               int32_t expected_status,
                               int32_t expected_cycle_no,
                               int32_t event_type,
                               int32_t actor_role,
                               int32_t reopen_reason) {
    fb_transition_input in{};
    in.abi_version = abi_version;
    in.current_status = current_status;
    in.current_cycle_no = current_cycle_no;
    in.expected_status = expected_status;
    in.expected_cycle_no = expected_cycle_no;
    in.event_type = event_type;
    in.actor_role = actor_role;
    in.reopen_reason = reopen_reason;
    return in;
}

fb_transition_input valid_input(int32_t current_status,
                                int32_t current_cycle_no,
                                int32_t event_type,
                                int32_t actor_role,
                                int32_t reopen_reason) {
    return make_input(FB_ENGINE_ABI_VERSION,
                      current_status,
                      current_cycle_no,
                      current_status,
                      current_cycle_no,
                      event_type,
                      actor_role,
                      reopen_reason);
}

fb_transition_output junk_output() {
    fb_transition_output out{};
    out.decision = 99;
    out.next_status = -7;
    out.next_cycle_no = 12345;
    out.cycle_increment = 77;
    out.normalized_reason = -3;
    return out;
}

fb_transition_output allowed_output(int32_t next_status,
                                    int32_t next_cycle_no,
                                    int32_t cycle_increment,
                                    int32_t normalized_reason) {
    fb_transition_output out{};
    out.decision = FB_DECISION_ALLOWED;
    out.next_status = next_status;
    out.next_cycle_no = next_cycle_no;
    out.cycle_increment = cycle_increment;
    out.normalized_reason = normalized_reason;
    return out;
}

fb_transition_output rejected_output(int32_t decision) {
    fb_transition_output out{};
    out.decision = decision;
    return out;
}

bool outputs_equal(const fb_transition_output &a, const fb_transition_output &b) {
    return a.decision == b.decision &&
           a.next_status == b.next_status &&
           a.next_cycle_no == b.next_cycle_no &&
           a.cycle_increment == b.cycle_increment &&
           a.normalized_reason == b.normalized_reason;
}

/* Calls the ABI with a junk-filled output buffer and checks every field. */
void expect_transition(const fb_transition_input &in,
                       const fb_transition_output &expected,
                       const char *label,
                       int line) {
    fb_transition_output out = junk_output();
    const int32_t rc = fb_validate_transition(&in, &out);
    ++g_checks;
    if (rc != expected.decision || !outputs_equal(out, expected)) {
        ++g_failures;
        if (g_failures <= 25) {
            std::printf("FAIL [%s] line %d: return=%d\n", label, line, static_cast<int>(rc));
            print_input(in);
            print_output("  expected", expected);
            print_output("  actual  ", out);
        }
    }
}

/*
 * Independent oracle for the exhaustive matrix.
 *
 * Instead of mirroring the C++ switch, the allowed rules live in a flat table
 * derived from docs/mvp-scope.md. Validation order is spelled out separately.
 */
struct OracleRule {
    int32_t from_status;
    int32_t event_type;
    int32_t input_reason;
    int32_t next_status;
    int32_t cycle_delta;
    int32_t normalized_reason;
    int32_t role_a;
    int32_t role_b; /* -1 means no second allowed role */
};

constexpr int32_t kNoSecondRole = -1;

const OracleRule kOracleRules[] = {
    {FB_STATUS_NONE, FB_EVENT_CREATE, FB_REASON_NONE, FB_STATUS_NEW, 1, FB_REASON_NONE,
     FB_ROLE_OPERATOR_REPORTER, kNoSecondRole},
    {FB_STATUS_NEW, FB_EVENT_ACKNOWLEDGE, FB_REASON_NONE, FB_STATUS_ACKNOWLEDGED, 0, FB_REASON_NONE,
     FB_ROLE_SUPERVISOR_TECHNICIAN, kNoSecondRole},
    {FB_STATUS_REOPENED, FB_EVENT_ACKNOWLEDGE, FB_REASON_NONE, FB_STATUS_ACKNOWLEDGED, 0, FB_REASON_NONE,
     FB_ROLE_SUPERVISOR_TECHNICIAN, kNoSecondRole},
    {FB_STATUS_ACKNOWLEDGED, FB_EVENT_RESOLVE, FB_REASON_NONE, FB_STATUS_RESOLVED, 0, FB_REASON_NONE,
     FB_ROLE_SUPERVISOR_TECHNICIAN, kNoSecondRole},
    {FB_STATUS_RESOLVED, FB_EVENT_VERIFY, FB_REASON_NONE, FB_STATUS_VERIFIED, 0, FB_REASON_NONE,
     FB_ROLE_OPERATOR_REPORTER, FB_ROLE_OWNER_MANAGER},
    {FB_STATUS_RESOLVED, FB_EVENT_STILL_DOWN, FB_REASON_NONE, FB_STATUS_REOPENED, 1, FB_REASON_STILL_DOWN,
     FB_ROLE_OPERATOR_REPORTER, kNoSecondRole},
    {FB_STATUS_RESOLVED, FB_EVENT_REOPEN, FB_REASON_FAILED_VERIFICATION, FB_STATUS_REOPENED, 1,
     FB_REASON_FAILED_VERIFICATION, FB_ROLE_OWNER_MANAGER, kNoSecondRole},
    {FB_STATUS_VERIFIED, FB_EVENT_REOPEN, FB_REASON_RECURRENCE, FB_STATUS_REOPENED, 1, FB_REASON_RECURRENCE,
     FB_ROLE_OWNER_MANAGER, kNoSecondRole},
};

bool oracle_status_ok(int32_t status) {
    return status >= FB_STATUS_NONE && status <= FB_STATUS_REOPENED;
}

bool oracle_cycle_pair_ok(int32_t status, int32_t cycle_no) {
    return status == FB_STATUS_NONE ? cycle_no == 0 : cycle_no >= 1;
}

bool oracle_input_valid(const fb_transition_input &in) {
    if (in.abi_version != FB_ENGINE_ABI_VERSION) {
        return false;
    }
    if (!oracle_status_ok(in.current_status) || !oracle_status_ok(in.expected_status)) {
        return false;
    }
    if (!oracle_cycle_pair_ok(in.current_status, in.current_cycle_no) ||
        !oracle_cycle_pair_ok(in.expected_status, in.expected_cycle_no)) {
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
    if (in.event_type == FB_EVENT_REOPEN) {
        return in.reopen_reason == FB_REASON_FAILED_VERIFICATION ||
               in.reopen_reason == FB_REASON_RECURRENCE;
    }
    return in.reopen_reason == FB_REASON_NONE;
}

fb_transition_output oracle_evaluate(const fb_transition_input &in) {
    fb_transition_output out{};
    if (!oracle_input_valid(in)) {
        out.decision = FB_DECISION_INVALID_INPUT;
        return out;
    }
    if (in.current_status != in.expected_status ||
        in.current_cycle_no != in.expected_cycle_no) {
        out.decision = FB_DECISION_STALE_STATE;
        return out;
    }

    const OracleRule *matched = nullptr;
    for (const OracleRule &rule : kOracleRules) {
        if (rule.from_status == in.current_status &&
            rule.event_type == in.event_type &&
            rule.input_reason == in.reopen_reason) {
            matched = &rule;
            break;
        }
    }
    if (matched == nullptr) {
        out.decision = FB_DECISION_INVALID_TRANSITION;
        return out;
    }
    if (in.actor_role != matched->role_a &&
        (matched->role_b == kNoSecondRole || in.actor_role != matched->role_b)) {
        out.decision = FB_DECISION_ROLE_NOT_ALLOWED;
        return out;
    }

    out.decision = FB_DECISION_ALLOWED;
    out.next_status = matched->next_status;
    out.next_cycle_no = in.current_cycle_no + matched->cycle_delta;
    out.cycle_increment = matched->cycle_delta;
    out.normalized_reason = matched->normalized_reason;
    return out;
}

struct StatusCycleCase {
    int32_t status;
    int32_t cycle_no;
};

const StatusCycleCase kStatusCycleCases[] = {
    {FB_STATUS_NONE, 0},
    {FB_STATUS_NEW, 1},
    {FB_STATUS_NEW, 2},
    {FB_STATUS_ACKNOWLEDGED, 1},
    {FB_STATUS_ACKNOWLEDGED, 2},
    {FB_STATUS_RESOLVED, 1},
    {FB_STATUS_RESOLVED, 2},
    {FB_STATUS_VERIFIED, 1},
    {FB_STATUS_VERIFIED, 2},
    {FB_STATUS_REOPENED, 1},
    {FB_STATUS_REOPENED, 2},
};

void test_abi_version() {
    ++g_checks;
    if (fb_engine_abi_version() != 1u || FB_ENGINE_ABI_VERSION != 1u) {
        record_failure("abi_version", __LINE__);
    }
}

void test_exhaustive_matrix() {
    for (const StatusCycleCase &current : kStatusCycleCases) {
        for (const StatusCycleCase &expected : kStatusCycleCases) {
            for (int32_t event_type = FB_EVENT_CREATE; event_type <= FB_EVENT_REOPEN; ++event_type) {
                for (int32_t role = FB_ROLE_OPERATOR_REPORTER; role <= FB_ROLE_OWNER_MANAGER; ++role) {
                    for (int32_t reason = FB_REASON_NONE; reason <= FB_REASON_RECURRENCE; ++reason) {
                        const fb_transition_input in = make_input(
                            FB_ENGINE_ABI_VERSION,
                            current.status,
                            current.cycle_no,
                            expected.status,
                            expected.cycle_no,
                            event_type,
                            role,
                            reason);
                        expect_transition(in, oracle_evaluate(in), "exhaustive matrix", __LINE__);
                    }
                }
            }
        }
    }
}

void test_canonical_happy_path() {
    // Creation: NONE/0 -> New, cycle 1.
    expect_transition(
        valid_input(FB_STATUS_NONE, 0, FB_EVENT_CREATE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        allowed_output(FB_STATUS_NEW, 1, 1, FB_REASON_NONE),
        "create ticket",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_NEW, 1, FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        allowed_output(FB_STATUS_ACKNOWLEDGED, 1, 0, FB_REASON_NONE),
        "new -> acknowledged",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_ACKNOWLEDGED, 1, FB_EVENT_RESOLVE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        allowed_output(FB_STATUS_RESOLVED, 1, 0, FB_REASON_NONE),
        "acknowledged -> resolved",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_VERIFY, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        allowed_output(FB_STATUS_VERIFIED, 1, 0, FB_REASON_NONE),
        "resolved -> verified (operator)",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_VERIFY, FB_ROLE_OWNER_MANAGER, FB_REASON_NONE),
        allowed_output(FB_STATUS_VERIFIED, 1, 0, FB_REASON_NONE),
        "resolved -> verified (owner)",
        __LINE__);
}

void test_still_down_and_fresh_ack() {
    // Resolved cycle 1 --Still Down--> Reopened cycle 2, normalized reason still_down.
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_STILL_DOWN, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        allowed_output(FB_STATUS_REOPENED, 2, 1, FB_REASON_STILL_DOWN),
        "still down cycle increment",
        __LINE__);
    // Fresh acknowledgement is required and keeps cycle 2.
    expect_transition(
        valid_input(FB_STATUS_REOPENED, 2, FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        allowed_output(FB_STATUS_ACKNOWLEDGED, 2, 0, FB_REASON_NONE),
        "fresh ack on reused reopened",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_ACKNOWLEDGED, 2, FB_EVENT_RESOLVE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        allowed_output(FB_STATUS_RESOLVED, 2, 0, FB_REASON_NONE),
        "resolve cycle 2",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 2, FB_EVENT_VERIFY, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        allowed_output(FB_STATUS_VERIFIED, 2, 0, FB_REASON_NONE),
        "verify cycle 2",
        __LINE__);
    // Old-cycle expectation is stale.
    expect_transition(
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_REOPENED, 2,
                   FB_STATUS_REOPENED, 1,
                   FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_STALE_STATE),
        "stale cycle on reopened ack",
        __LINE__);
    // Default role table: owner/manager may not use Still Down.
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_STILL_DOWN, FB_ROLE_OWNER_MANAGER, FB_REASON_NONE),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "owner still down not allowed",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_STILL_DOWN, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "supervisor still down not allowed",
        __LINE__);
}

void test_failed_verification_reopen() {
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_REOPEN, FB_ROLE_OWNER_MANAGER, FB_REASON_FAILED_VERIFICATION),
        allowed_output(FB_STATUS_REOPENED, 2, 1, FB_REASON_FAILED_VERIFICATION),
        "failed verification reopen",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_REOPENED, 2, FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        allowed_output(FB_STATUS_ACKNOWLEDGED, 2, 0, FB_REASON_NONE),
        "ack after failed verification reopen",
        __LINE__);
    // Structure succeeds for Resolved + failed_verification, so wrong role is reported.
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_REOPEN, FB_ROLE_OPERATOR_REPORTER, FB_REASON_FAILED_VERIFICATION),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "operator cannot reopen failed verification",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_REOPEN, FB_ROLE_OWNER_MANAGER, FB_REASON_RECURRENCE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "resolved + recurrence invalid",
        __LINE__);
    // Reason shape violations are input errors, not invalid transitions.
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_REOPEN, FB_ROLE_OWNER_MANAGER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_INPUT),
        "reopen without reason",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_REOPEN, FB_ROLE_OWNER_MANAGER, FB_REASON_STILL_DOWN),
        rejected_output(FB_DECISION_INVALID_INPUT),
        "reopen with still_down reason rejected as input",
        __LINE__);
}

void test_recurrence_reopen() {
    expect_transition(
        valid_input(FB_STATUS_VERIFIED, 1, FB_EVENT_REOPEN, FB_ROLE_OWNER_MANAGER, FB_REASON_RECURRENCE),
        allowed_output(FB_STATUS_REOPENED, 2, 1, FB_REASON_RECURRENCE),
        "recurrence reopen from verified",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_VERIFIED, 1, FB_EVENT_REOPEN, FB_ROLE_OWNER_MANAGER, FB_REASON_FAILED_VERIFICATION),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "verified + failed verification invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_VERIFIED, 1, FB_EVENT_REOPEN, FB_ROLE_OPERATOR_REPORTER, FB_REASON_RECURRENCE),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "operator cannot reopen recurrence",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_VERIFIED, 1, FB_EVENT_REOPEN, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_RECURRENCE),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "supervisor cannot reopen recurrence",
        __LINE__);
    // Reopened from recurrence still needs fresh acknowledgement and cannot skip states.
    expect_transition(
        valid_input(FB_STATUS_REOPENED, 2, FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        allowed_output(FB_STATUS_ACKNOWLEDGED, 2, 0, FB_REASON_NONE),
        "fresh ack after recurrence",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_REOPENED, 2, FB_EVENT_VERIFY, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "verify from reopened invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_REOPENED, 2, FB_EVENT_RESOLVE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "reopened -> resolved invalid",
        __LINE__);
}

void test_documented_disallowed_transitions() {
    // Direct skips and out-of-order events.
    expect_transition(
        valid_input(FB_STATUS_NEW, 1, FB_EVENT_RESOLVE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "new -> resolved invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_ACKNOWLEDGED, 1, FB_EVENT_VERIFY, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "acknowledged -> verified invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_RESOLVE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "resolved -> resolved invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_VERIFIED, 1, FB_EVENT_STILL_DOWN, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "still down from verified invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_VERIFIED, 1, FB_EVENT_RESOLVE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "verified -> resolved invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_ACKNOWLEDGED, 1, FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "double acknowledge invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_NEW, 1, FB_EVENT_VERIFY, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "new -> verified invalid",
        __LINE__);
    // Creation is only legal from NONE.
    expect_transition(
        valid_input(FB_STATUS_NEW, 1, FB_EVENT_CREATE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "create when already new invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_REOPENED, 2, FB_EVENT_CREATE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "create when reopened invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_VERIFIED, 1, FB_EVENT_CREATE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "create when verified invalid",
        __LINE__);
    // Lifecycle events are not legal from NONE.
    expect_transition(
        valid_input(FB_STATUS_NONE, 0, FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "ack from none invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_NONE, 0, FB_EVENT_RESOLVE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "resolve from none invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_NONE, 0, FB_EVENT_VERIFY, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "verify from none invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_NONE, 0, FB_EVENT_STILL_DOWN, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "still down from none invalid",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_NONE, 0, FB_EVENT_REOPEN, FB_ROLE_OWNER_MANAGER, FB_REASON_RECURRENCE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "reopen from none invalid",
        __LINE__);
    // Structural failure is reported before role failure.
    expect_transition(
        valid_input(FB_STATUS_NEW, 1, FB_EVENT_RESOLVE, FB_ROLE_OWNER_MANAGER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "structure precedes role",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_ACKNOWLEDGED, 1, FB_EVENT_VERIFY, FB_ROLE_OWNER_MANAGER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        "structure precedes role (verify)",
        __LINE__);
}

void test_role_not_allowed() {
    expect_transition(
        valid_input(FB_STATUS_NONE, 0, FB_EVENT_CREATE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "create by supervisor",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_NONE, 0, FB_EVENT_CREATE, FB_ROLE_OWNER_MANAGER, FB_REASON_NONE),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "create by owner",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_NEW, 1, FB_EVENT_ACKNOWLEDGE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "ack by operator",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_NEW, 1, FB_EVENT_ACKNOWLEDGE, FB_ROLE_OWNER_MANAGER, FB_REASON_NONE),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "ack by owner",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_REOPENED, 2, FB_EVENT_ACKNOWLEDGE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "reopened ack by operator",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_ACKNOWLEDGED, 1, FB_EVENT_RESOLVE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "resolve by operator",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_ACKNOWLEDGED, 1, FB_EVENT_RESOLVE, FB_ROLE_OWNER_MANAGER, FB_REASON_NONE),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "resolve by owner",
        __LINE__);
    expect_transition(
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_VERIFY, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
        "verify by supervisor",
        __LINE__);
}

void test_stale_state() {
    // Expected status differs from current.
    expect_transition(
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_NEW, 1,
                   FB_STATUS_ACKNOWLEDGED, 1,
                   FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_STALE_STATE),
        "stale status",
        __LINE__);
    // Expected cycle differs from current.
    expect_transition(
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_ACKNOWLEDGED, 1,
                   FB_STATUS_ACKNOWLEDGED, 2,
                   FB_EVENT_RESOLVE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_STALE_STATE),
        "stale cycle",
        __LINE__);
    expect_transition(
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_RESOLVED, 1,
                   FB_STATUS_RESOLVED, 2,
                   FB_EVENT_VERIFY, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_STALE_STATE),
        "stale cycle verify",
        __LINE__);
    // Stale check precedes structural validation.
    expect_transition(
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_NEW, 1,
                   FB_STATUS_RESOLVED, 1,
                   FB_EVENT_VERIFY, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_STALE_STATE),
        "stale before structure",
        __LINE__);
    expect_transition(
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_NEW, 1,
                   FB_STATUS_NEW, 2,
                   FB_EVENT_CREATE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_STALE_STATE),
        "stale cycle before structure",
        __LINE__);
}

void test_null_pointers() {
    fb_transition_output out = junk_output();
    const int32_t rc = fb_validate_transition(nullptr, &out);
    ++g_checks;
    if (rc != FB_DECISION_INVALID_INPUT ||
        !outputs_equal(out, rejected_output(FB_DECISION_INVALID_INPUT))) {
        ++g_failures;
        if (g_failures <= 25) {
            std::printf("FAIL [null input] line %d\n", __LINE__);
            print_output("  actual", out);
        }
    }

    const fb_transition_input in =
        valid_input(FB_STATUS_NEW, 1, FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE);
    ++g_checks;
    if (fb_validate_transition(&in, nullptr) != FB_DECISION_INVALID_INPUT) {
        record_failure("null output", __LINE__);
    }

    ++g_checks;
    if (fb_validate_transition(nullptr, nullptr) != FB_DECISION_INVALID_INPUT) {
        record_failure("both null", __LINE__);
    }
}

void test_invalid_input() {
    // Wrong ABI version.
    fb_transition_input base =
        valid_input(FB_STATUS_NEW, 1, FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE);
    fb_transition_input bad = base;
    bad.abi_version = 0;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "abi 0", __LINE__);
    bad = base;
    bad.abi_version = 2;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "abi 2", __LINE__);
    bad = base;
    bad.abi_version = 0xFFFFFFFFu;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "abi max", __LINE__);

    // Unknown status values, including 6 (Closed is never a status).
    bad = base;
    bad.current_status = -1;
    bad.expected_status = -1;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "current status -1", __LINE__);
    bad = base;
    bad.current_status = 6;
    bad.expected_status = 6;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "status 6 (no Closed)", __LINE__);
    bad = base;
    bad.expected_status = 6;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "expected status 6", __LINE__);
    bad = base;
    bad.expected_status = -5;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "expected status -5", __LINE__);

    // Invalid cycle combinations.
    expect_transition(
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_NONE, 1,
                   FB_STATUS_NONE, 0,
                   FB_EVENT_CREATE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_INPUT),
        "none with cycle 1",
        __LINE__);
    expect_transition(
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_NEW, 0,
                   FB_STATUS_NEW, 0,
                   FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_INPUT),
        "new with cycle 0",
        __LINE__);
    expect_transition(
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_NEW, -1,
                   FB_STATUS_NEW, -1,
                   FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_INPUT),
        "new with negative cycle",
        __LINE__);
    expect_transition(
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_NONE, 0,
                   FB_STATUS_NONE, 1,
                   FB_EVENT_CREATE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_INPUT),
        "expected none with cycle 1",
        __LINE__);
    bad = base;
    bad.expected_cycle_no = 0;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "expected new with cycle 0", __LINE__);
    bad = base;
    bad.expected_cycle_no = -2;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "expected negative cycle", __LINE__);

    // Unknown event, role, and reason values.
    bad = base;
    bad.event_type = 0;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "event 0", __LINE__);
    bad = base;
    bad.event_type = 7;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "event 7", __LINE__);
    bad = base;
    bad.actor_role = 0;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "role 0", __LINE__);
    bad = base;
    bad.actor_role = 4;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "role 4", __LINE__);
    bad = base;
    bad.reopen_reason = -1;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "reason -1", __LINE__);
    bad = base;
    bad.reopen_reason = 4;
    expect_transition(bad, rejected_output(FB_DECISION_INVALID_INPUT), "reason 4", __LINE__);

    // Wrong reason shapes for each event family.
    const int32_t reason_values[] = {
        FB_REASON_STILL_DOWN,
        FB_REASON_FAILED_VERIFICATION,
        FB_REASON_RECURRENCE,
    };
    for (int32_t reason : reason_values) {
        expect_transition(
            valid_input(FB_STATUS_NONE, 0, FB_EVENT_CREATE, FB_ROLE_OPERATOR_REPORTER, reason),
            rejected_output(FB_DECISION_INVALID_INPUT),
            "create with reason",
            __LINE__);
        expect_transition(
            valid_input(FB_STATUS_NEW, 1, FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, reason),
            rejected_output(FB_DECISION_INVALID_INPUT),
            "ack with reason",
            __LINE__);
        expect_transition(
            valid_input(FB_STATUS_ACKNOWLEDGED, 1, FB_EVENT_RESOLVE, FB_ROLE_SUPERVISOR_TECHNICIAN, reason),
            rejected_output(FB_DECISION_INVALID_INPUT),
            "resolve with reason",
            __LINE__);
        expect_transition(
            valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_VERIFY, FB_ROLE_OPERATOR_REPORTER, reason),
            rejected_output(FB_DECISION_INVALID_INPUT),
            "verify with reason",
            __LINE__);
        expect_transition(
            valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_STILL_DOWN, FB_ROLE_OPERATOR_REPORTER, reason),
            rejected_output(FB_DECISION_INVALID_INPUT),
            "still down with reason input",
            __LINE__);
    }
    expect_transition(
        valid_input(FB_STATUS_VERIFIED, 1, FB_EVENT_REOPEN, FB_ROLE_OWNER_MANAGER, FB_REASON_STILL_DOWN),
        rejected_output(FB_DECISION_INVALID_INPUT),
        "reopen with still_down reason",
        __LINE__);

    // Invalid input wins over stale-state and structure checks.
    expect_transition(
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_NONE, 1,
                   FB_STATUS_NEW, 1,
                   FB_EVENT_CREATE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_INPUT),
        "invalid input before stale",
        __LINE__);
    expect_transition(
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_NEW, 1,
                   FB_STATUS_NEW, 0,
                   FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        rejected_output(FB_DECISION_INVALID_INPUT),
        "invalid expected cycle before stale",
        __LINE__);
}

void test_determinism_and_zeroing() {
    const fb_transition_input cases[] = {
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_STILL_DOWN, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        valid_input(FB_STATUS_NONE, 0, FB_EVENT_CREATE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE),
        valid_input(FB_STATUS_RESOLVED, 1, FB_EVENT_VERIFY, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        make_input(FB_ENGINE_ABI_VERSION,
                   FB_STATUS_NEW, 1,
                   FB_STATUS_ACKNOWLEDGED, 1,
                   FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        valid_input(FB_STATUS_NEW, 1, FB_EVENT_RESOLVE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE),
        valid_input(FB_STATUS_NEW, 1, FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_RECURRENCE),
    };
    for (const fb_transition_input &in : cases) {
        fb_transition_output first = junk_output();
        const int32_t first_rc = fb_validate_transition(&in, &first);
        for (int i = 0; i < 200; ++i) {
            fb_transition_output out{};
            out.decision = -11 - i;
            out.next_status = 1000 + i;
            out.next_cycle_no = -i;
            out.cycle_increment = i * 3;
            out.normalized_reason = 55 + i;
            const int32_t rc = fb_validate_transition(&in, &out);
            ++g_checks;
            if (rc != first_rc || !outputs_equal(out, first)) {
                record_failure("determinism", __LINE__);
                break;
            }
        }
    }
    // Rejections must clear junk from every non-decision field.
    const fb_transition_output rejections[] = {
        rejected_output(FB_DECISION_INVALID_INPUT),
        rejected_output(FB_DECISION_STALE_STATE),
        rejected_output(FB_DECISION_INVALID_TRANSITION),
        rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
    };
    fb_transition_input rejected_inputs[4];
    rejected_inputs[0] = valid_input(FB_STATUS_NEW, 1, FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_RECURRENCE);
    rejected_inputs[1] = make_input(FB_ENGINE_ABI_VERSION,
                                    FB_STATUS_NEW, 1, FB_STATUS_ACKNOWLEDGED, 1,
                                    FB_EVENT_ACKNOWLEDGE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE);
    rejected_inputs[2] = valid_input(FB_STATUS_NEW, 1, FB_EVENT_RESOLVE, FB_ROLE_SUPERVISOR_TECHNICIAN, FB_REASON_NONE);
    rejected_inputs[3] = valid_input(FB_STATUS_NEW, 1, FB_EVENT_ACKNOWLEDGE, FB_ROLE_OPERATOR_REPORTER, FB_REASON_NONE);
    for (int i = 0; i < 4; ++i) {
        expect_transition(rejected_inputs[i], rejections[i], "rejection zeroes output", __LINE__);
    }
}

} /* namespace */

int main() {
    test_abi_version();
    test_exhaustive_matrix();
    test_canonical_happy_path();
    test_still_down_and_fresh_ack();
    test_failed_verification_reopen();
    test_recurrence_reopen();
    test_documented_disallowed_transitions();
    test_role_not_allowed();
    test_stale_state();
    test_null_pointers();
    test_invalid_input();
    test_determinism_and_zeroing();

    std::printf("engine_test: %d checks, %d failure(s)\n", g_checks, g_failures);
    if (g_failures != 0) {
        std::printf("RESULT: FAIL\n");
        return 1;
    }
    std::printf("RESULT: PASS\n");
    return 0;
}
