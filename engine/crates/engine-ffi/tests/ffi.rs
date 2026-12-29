use std::mem::{align_of, offset_of, size_of};
use std::thread;

use factoryboy_engine_ffi::*;

fn make_input(
    abi_version: u32,
    current_status: i32,
    current_cycle_no: i32,
    expected_status: i32,
    expected_cycle_no: i32,
    event_type: i32,
    actor_role: i32,
    reopen_reason: i32,
) -> TransitionInput {
    TransitionInput {
        abi_version,
        current_status,
        current_cycle_no,
        expected_status,
        expected_cycle_no,
        event_type,
        actor_role,
        reopen_reason,
    }
}

fn valid_input(
    current_status: i32,
    current_cycle_no: i32,
    event_type: i32,
    actor_role: i32,
    reopen_reason: i32,
) -> TransitionInput {
    make_input(
        FB_ENGINE_ABI_VERSION,
        current_status,
        current_cycle_no,
        current_status,
        current_cycle_no,
        event_type,
        actor_role,
        reopen_reason,
    )
}

fn junk_output() -> TransitionOutput {
    TransitionOutput {
        decision: 99,
        next_status: -7,
        next_cycle_no: 12345,
        cycle_increment: 77,
        normalized_reason: -3,
    }
}

fn allowed_output(
    next_status: i32,
    next_cycle_no: i32,
    cycle_increment: i32,
    normalized_reason: i32,
) -> TransitionOutput {
    TransitionOutput {
        decision: FB_DECISION_ALLOWED,
        next_status,
        next_cycle_no,
        cycle_increment,
        normalized_reason,
    }
}

fn rejected_output(decision: i32) -> TransitionOutput {
    TransitionOutput {
        decision,
        next_status: 0,
        next_cycle_no: 0,
        cycle_increment: 0,
        normalized_reason: 0,
    }
}

/*
 * Independent Rust oracle mirroring the documented rule table.
 * The C++ tests have their own separate oracle; both should agree with the docs.
 */
struct OracleRule {
    from_status: i32,
    event_type: i32,
    input_reason: i32,
    next_status: i32,
    cycle_delta: i32,
    normalized_reason: i32,
    role_a: i32,
    role_b: i32, // -1 = no second role
}

const NO_SECOND_ROLE: i32 = -1;

const ORACLE_RULES: [OracleRule; 8] = [
    OracleRule {
        from_status: FB_STATUS_NONE,
        event_type: FB_EVENT_CREATE,
        input_reason: FB_REASON_NONE,
        next_status: FB_STATUS_NEW,
        cycle_delta: 1,
        normalized_reason: FB_REASON_NONE,
        role_a: FB_ROLE_OPERATOR_REPORTER,
        role_b: NO_SECOND_ROLE,
    },
    OracleRule {
        from_status: FB_STATUS_NEW,
        event_type: FB_EVENT_ACKNOWLEDGE,
        input_reason: FB_REASON_NONE,
        next_status: FB_STATUS_ACKNOWLEDGED,
        cycle_delta: 0,
        normalized_reason: FB_REASON_NONE,
        role_a: FB_ROLE_SUPERVISOR_TECHNICIAN,
        role_b: NO_SECOND_ROLE,
    },
    OracleRule {
        from_status: FB_STATUS_REOPENED,
        event_type: FB_EVENT_ACKNOWLEDGE,
        input_reason: FB_REASON_NONE,
        next_status: FB_STATUS_ACKNOWLEDGED,
        cycle_delta: 0,
        normalized_reason: FB_REASON_NONE,
        role_a: FB_ROLE_SUPERVISOR_TECHNICIAN,
        role_b: NO_SECOND_ROLE,
    },
    OracleRule {
        from_status: FB_STATUS_ACKNOWLEDGED,
        event_type: FB_EVENT_RESOLVE,
        input_reason: FB_REASON_NONE,
        next_status: FB_STATUS_RESOLVED,
        cycle_delta: 0,
        normalized_reason: FB_REASON_NONE,
        role_a: FB_ROLE_SUPERVISOR_TECHNICIAN,
        role_b: NO_SECOND_ROLE,
    },
    OracleRule {
        from_status: FB_STATUS_RESOLVED,
        event_type: FB_EVENT_VERIFY,
        input_reason: FB_REASON_NONE,
        next_status: FB_STATUS_VERIFIED,
        cycle_delta: 0,
        normalized_reason: FB_REASON_NONE,
        role_a: FB_ROLE_OPERATOR_REPORTER,
        role_b: FB_ROLE_OWNER_MANAGER,
    },
    OracleRule {
        from_status: FB_STATUS_RESOLVED,
        event_type: FB_EVENT_STILL_DOWN,
        input_reason: FB_REASON_NONE,
        next_status: FB_STATUS_REOPENED,
        cycle_delta: 1,
        normalized_reason: FB_REASON_STILL_DOWN,
        role_a: FB_ROLE_OPERATOR_REPORTER,
        role_b: NO_SECOND_ROLE,
    },
    OracleRule {
        from_status: FB_STATUS_RESOLVED,
        event_type: FB_EVENT_REOPEN,
        input_reason: FB_REASON_FAILED_VERIFICATION,
        next_status: FB_STATUS_REOPENED,
        cycle_delta: 1,
        normalized_reason: FB_REASON_FAILED_VERIFICATION,
        role_a: FB_ROLE_OWNER_MANAGER,
        role_b: NO_SECOND_ROLE,
    },
    OracleRule {
        from_status: FB_STATUS_VERIFIED,
        event_type: FB_EVENT_REOPEN,
        input_reason: FB_REASON_RECURRENCE,
        next_status: FB_STATUS_REOPENED,
        cycle_delta: 1,
        normalized_reason: FB_REASON_RECURRENCE,
        role_a: FB_ROLE_OWNER_MANAGER,
        role_b: NO_SECOND_ROLE,
    },
];

fn oracle_status_ok(status: i32) -> bool {
    (FB_STATUS_NONE..=FB_STATUS_REOPENED).contains(&status)
}

fn oracle_cycle_pair_ok(status: i32, cycle_no: i32) -> bool {
    if status == FB_STATUS_NONE {
        cycle_no == 0
    } else {
        cycle_no >= 1
    }
}

fn oracle_input_valid(input: &TransitionInput) -> bool {
    if input.abi_version != FB_ENGINE_ABI_VERSION {
        return false;
    }
    if !oracle_status_ok(input.current_status) || !oracle_status_ok(input.expected_status) {
        return false;
    }
    if !oracle_cycle_pair_ok(input.current_status, input.current_cycle_no)
        || !oracle_cycle_pair_ok(input.expected_status, input.expected_cycle_no)
    {
        return false;
    }
    if !(FB_EVENT_CREATE..=FB_EVENT_REOPEN).contains(&input.event_type) {
        return false;
    }
    if !(FB_ROLE_OPERATOR_REPORTER..=FB_ROLE_OWNER_MANAGER).contains(&input.actor_role) {
        return false;
    }
    if !(FB_REASON_NONE..=FB_REASON_RECURRENCE).contains(&input.reopen_reason) {
        return false;
    }
    if input.event_type == FB_EVENT_REOPEN {
        input.reopen_reason == FB_REASON_FAILED_VERIFICATION
            || input.reopen_reason == FB_REASON_RECURRENCE
    } else {
        input.reopen_reason == FB_REASON_NONE
    }
}

fn oracle_evaluate(input: &TransitionInput) -> TransitionOutput {
    if !oracle_input_valid(input) {
        return rejected_output(FB_DECISION_INVALID_INPUT);
    }
    if input.current_status != input.expected_status
        || input.current_cycle_no != input.expected_cycle_no
    {
        return rejected_output(FB_DECISION_STALE_STATE);
    }
    let matched = ORACLE_RULES.iter().find(|rule| {
        rule.from_status == input.current_status
            && rule.event_type == input.event_type
            && rule.input_reason == input.reopen_reason
    });
    let Some(rule) = matched else {
        return rejected_output(FB_DECISION_INVALID_TRANSITION);
    };
    if input.actor_role != rule.role_a
        && (rule.role_b == NO_SECOND_ROLE || input.actor_role != rule.role_b)
    {
        return rejected_output(FB_DECISION_ROLE_NOT_ALLOWED);
    }
    TransitionOutput {
        decision: FB_DECISION_ALLOWED,
        next_status: rule.next_status,
        next_cycle_no: input.current_cycle_no + rule.cycle_delta,
        cycle_increment: rule.cycle_delta,
        normalized_reason: rule.normalized_reason,
    }
}

const STATUS_CYCLE_CASES: [(i32, i32); 11] = [
    (FB_STATUS_NONE, 0),
    (FB_STATUS_NEW, 1),
    (FB_STATUS_NEW, 2),
    (FB_STATUS_ACKNOWLEDGED, 1),
    (FB_STATUS_ACKNOWLEDGED, 2),
    (FB_STATUS_RESOLVED, 1),
    (FB_STATUS_RESOLVED, 2),
    (FB_STATUS_VERIFIED, 1),
    (FB_STATUS_VERIFIED, 2),
    (FB_STATUS_REOPENED, 1),
    (FB_STATUS_REOPENED, 2),
];

#[test]
fn abi_version_and_layout_match_c_header() {
    assert_eq!(engine_abi_version(), 1);
    assert_eq!(engine_abi_version(), FB_ENGINE_ABI_VERSION);

    assert_eq!(size_of::<TransitionInput>(), 32);
    assert_eq!(align_of::<TransitionInput>(), 4);
    assert_eq!(offset_of!(TransitionInput, abi_version), 0);
    assert_eq!(offset_of!(TransitionInput, current_status), 4);
    assert_eq!(offset_of!(TransitionInput, current_cycle_no), 8);
    assert_eq!(offset_of!(TransitionInput, expected_status), 12);
    assert_eq!(offset_of!(TransitionInput, expected_cycle_no), 16);
    assert_eq!(offset_of!(TransitionInput, event_type), 20);
    assert_eq!(offset_of!(TransitionInput, actor_role), 24);
    assert_eq!(offset_of!(TransitionInput, reopen_reason), 28);

    assert_eq!(size_of::<TransitionOutput>(), 20);
    assert_eq!(align_of::<TransitionOutput>(), 4);
    assert_eq!(offset_of!(TransitionOutput, decision), 0);
    assert_eq!(offset_of!(TransitionOutput, next_status), 4);
    assert_eq!(offset_of!(TransitionOutput, next_cycle_no), 8);
    assert_eq!(offset_of!(TransitionOutput, cycle_increment), 12);
    assert_eq!(offset_of!(TransitionOutput, normalized_reason), 16);
}

#[test]
fn canonical_allowed_paths() {
    assert_eq!(
        validate_transition(&valid_input(
            FB_STATUS_NONE,
            0,
            FB_EVENT_CREATE,
            FB_ROLE_OPERATOR_REPORTER,
            FB_REASON_NONE
        )),
        allowed_output(FB_STATUS_NEW, 1, 1, FB_REASON_NONE)
    );
    assert_eq!(
        validate_transition(&valid_input(
            FB_STATUS_NEW,
            1,
            FB_EVENT_ACKNOWLEDGE,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_NONE
        )),
        allowed_output(FB_STATUS_ACKNOWLEDGED, 1, 0, FB_REASON_NONE)
    );
    assert_eq!(
        validate_transition(&valid_input(
            FB_STATUS_ACKNOWLEDGED,
            1,
            FB_EVENT_RESOLVE,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_NONE
        )),
        allowed_output(FB_STATUS_RESOLVED, 1, 0, FB_REASON_NONE)
    );
    assert_eq!(
        validate_transition(&valid_input(
            FB_STATUS_RESOLVED,
            1,
            FB_EVENT_VERIFY,
            FB_ROLE_OPERATOR_REPORTER,
            FB_REASON_NONE
        )),
        allowed_output(FB_STATUS_VERIFIED, 1, 0, FB_REASON_NONE)
    );
    assert_eq!(
        validate_transition(&valid_input(
            FB_STATUS_RESOLVED,
            1,
            FB_EVENT_VERIFY,
            FB_ROLE_OWNER_MANAGER,
            FB_REASON_NONE
        )),
        allowed_output(FB_STATUS_VERIFIED, 1, 0, FB_REASON_NONE)
    );

    // Still Down: cycle +1, normalized reason still_down, fresh ack required.
    assert_eq!(
        validate_transition(&valid_input(
            FB_STATUS_RESOLVED,
            1,
            FB_EVENT_STILL_DOWN,
            FB_ROLE_OPERATOR_REPORTER,
            FB_REASON_NONE
        )),
        allowed_output(FB_STATUS_REOPENED, 2, 1, FB_REASON_STILL_DOWN)
    );
    assert_eq!(
        validate_transition(&valid_input(
            FB_STATUS_REOPENED,
            2,
            FB_EVENT_ACKNOWLEDGE,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_NONE
        )),
        allowed_output(FB_STATUS_ACKNOWLEDGED, 2, 0, FB_REASON_NONE)
    );

    // Failed verification reopen from Resolved.
    assert_eq!(
        validate_transition(&valid_input(
            FB_STATUS_RESOLVED,
            1,
            FB_EVENT_REOPEN,
            FB_ROLE_OWNER_MANAGER,
            FB_REASON_FAILED_VERIFICATION
        )),
        allowed_output(FB_STATUS_REOPENED, 2, 1, FB_REASON_FAILED_VERIFICATION)
    );

    // Recurrence reopen from Verified.
    assert_eq!(
        validate_transition(&valid_input(
            FB_STATUS_VERIFIED,
            1,
            FB_EVENT_REOPEN,
            FB_ROLE_OWNER_MANAGER,
            FB_REASON_RECURRENCE
        )),
        allowed_output(FB_STATUS_REOPENED, 2, 1, FB_REASON_RECURRENCE)
    );
}

#[test]
fn exhaustive_matrix_matches_oracle() {
    let mut cases = 0usize;
    for &(current_status, current_cycle_no) in &STATUS_CYCLE_CASES {
        for &(expected_status, expected_cycle_no) in &STATUS_CYCLE_CASES {
            for event_type in FB_EVENT_CREATE..=FB_EVENT_REOPEN {
                for actor_role in FB_ROLE_OPERATOR_REPORTER..=FB_ROLE_OWNER_MANAGER {
                    for reopen_reason in FB_REASON_NONE..=FB_REASON_RECURRENCE {
                        let input = make_input(
                            FB_ENGINE_ABI_VERSION,
                            current_status,
                            current_cycle_no,
                            expected_status,
                            expected_cycle_no,
                            event_type,
                            actor_role,
                            reopen_reason,
                        );
                        let expected = oracle_evaluate(&input);
                        let actual = validate_transition(&input);
                        assert_eq!(actual, expected, "input={input:?}");
                        cases += 1;
                    }
                }
            }
        }
    }
    assert_eq!(cases, 11 * 11 * 6 * 3 * 4);
}

#[test]
fn representative_disallowed_transitions_and_roles() {
    // New -> Resolved, Acknowledged -> Verified, verify/resolve from Reopened.
    let invalid_transition_cases = [
        valid_input(
            FB_STATUS_NEW,
            1,
            FB_EVENT_RESOLVE,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_ACKNOWLEDGED,
            1,
            FB_EVENT_VERIFY,
            FB_ROLE_OPERATOR_REPORTER,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_REOPENED,
            2,
            FB_EVENT_VERIFY,
            FB_ROLE_OPERATOR_REPORTER,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_REOPENED,
            2,
            FB_EVENT_RESOLVE,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_NEW,
            1,
            FB_EVENT_CREATE,
            FB_ROLE_OPERATOR_REPORTER,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_RESOLVED,
            1,
            FB_EVENT_REOPEN,
            FB_ROLE_OWNER_MANAGER,
            FB_REASON_RECURRENCE,
        ),
        valid_input(
            FB_STATUS_VERIFIED,
            1,
            FB_EVENT_REOPEN,
            FB_ROLE_OWNER_MANAGER,
            FB_REASON_FAILED_VERIFICATION,
        ),
        valid_input(
            FB_STATUS_NONE,
            0,
            FB_EVENT_ACKNOWLEDGE,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_NONE,
        ),
    ];
    for case in invalid_transition_cases {
        assert_eq!(
            validate_transition(&case),
            rejected_output(FB_DECISION_INVALID_TRANSITION),
            "input={case:?}"
        );
    }

    let role_cases = [
        valid_input(
            FB_STATUS_NONE,
            0,
            FB_EVENT_CREATE,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_NEW,
            1,
            FB_EVENT_ACKNOWLEDGE,
            FB_ROLE_OPERATOR_REPORTER,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_ACKNOWLEDGED,
            1,
            FB_EVENT_RESOLVE,
            FB_ROLE_OWNER_MANAGER,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_RESOLVED,
            1,
            FB_EVENT_VERIFY,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_RESOLVED,
            1,
            FB_EVENT_STILL_DOWN,
            FB_ROLE_OWNER_MANAGER,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_RESOLVED,
            1,
            FB_EVENT_REOPEN,
            FB_ROLE_OPERATOR_REPORTER,
            FB_REASON_FAILED_VERIFICATION,
        ),
    ];
    for case in role_cases {
        assert_eq!(
            validate_transition(&case),
            rejected_output(FB_DECISION_ROLE_NOT_ALLOWED),
            "input={case:?}"
        );
    }
}

#[test]
fn stale_state_and_invalid_inputs() {
    let stale = make_input(
        FB_ENGINE_ABI_VERSION,
        FB_STATUS_NEW,
        1,
        FB_STATUS_ACKNOWLEDGED,
        1,
        FB_EVENT_ACKNOWLEDGE,
        FB_ROLE_SUPERVISOR_TECHNICIAN,
        FB_REASON_NONE,
    );
    assert_eq!(
        validate_transition(&stale),
        rejected_output(FB_DECISION_STALE_STATE)
    );

    // Stale check precedes structural validation.
    let stale_before_structure = make_input(
        FB_ENGINE_ABI_VERSION,
        FB_STATUS_NEW,
        1,
        FB_STATUS_RESOLVED,
        1,
        FB_EVENT_VERIFY,
        FB_ROLE_OPERATOR_REPORTER,
        FB_REASON_NONE,
    );
    assert_eq!(
        validate_transition(&stale_before_structure),
        rejected_output(FB_DECISION_STALE_STATE)
    );

    let invalid_inputs = [
        // Wrong ABI.
        {
            let mut input = valid_input(
                FB_STATUS_NEW,
                1,
                FB_EVENT_ACKNOWLEDGE,
                FB_ROLE_SUPERVISOR_TECHNICIAN,
                FB_REASON_NONE,
            );
            input.abi_version = 2;
            input
        },
        // Unknown status 6 (Closed is never a status).
        valid_input(
            6,
            1,
            FB_EVENT_ACKNOWLEDGE,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_NONE,
        ),
        // New with cycle 0.
        valid_input(
            FB_STATUS_NEW,
            0,
            FB_EVENT_ACKNOWLEDGE,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_NONE,
        ),
        // NONE with cycle 1 (expected mismatch too, but input validation wins).
        make_input(
            FB_ENGINE_ABI_VERSION,
            FB_STATUS_NONE,
            1,
            FB_STATUS_NEW,
            1,
            FB_EVENT_CREATE,
            FB_ROLE_OPERATOR_REPORTER,
            FB_REASON_NONE,
        ),
        // Event 0.
        valid_input(
            FB_STATUS_NEW,
            1,
            0,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_NONE,
        ),
        // Role 4.
        valid_input(
            FB_STATUS_NEW,
            1,
            FB_EVENT_ACKNOWLEDGE,
            4,
            FB_REASON_NONE,
        ),
        // Reason on non-reopen event.
        valid_input(
            FB_STATUS_NEW,
            1,
            FB_EVENT_ACKNOWLEDGE,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_STILL_DOWN,
        ),
        // Reopen without required reason.
        valid_input(
            FB_STATUS_RESOLVED,
            1,
            FB_EVENT_REOPEN,
            FB_ROLE_OWNER_MANAGER,
            FB_REASON_NONE,
        ),
        // Reopen with still_down reason (wrong shape).
        valid_input(
            FB_STATUS_RESOLVED,
            1,
            FB_EVENT_REOPEN,
            FB_ROLE_OWNER_MANAGER,
            FB_REASON_STILL_DOWN,
        ),
        // Reason out of range.
        valid_input(
            FB_STATUS_RESOLVED,
            1,
            FB_EVENT_REOPEN,
            FB_ROLE_OWNER_MANAGER,
            4,
        ),
    ];
    for case in invalid_inputs {
        assert_eq!(
            validate_transition(&case),
            rejected_output(FB_DECISION_INVALID_INPUT),
            "input={case:?}"
        );
    }
}

#[test]
fn raw_pointer_rejections_zero_output() {
    // Null input pointer: output is zeroed and decision is set.
    let mut out = junk_output();
    let rc = unsafe { validate_transition_raw(std::ptr::null(), &mut out) };
    assert_eq!(rc, FB_DECISION_INVALID_INPUT);
    assert_eq!(out, rejected_output(FB_DECISION_INVALID_INPUT));

    // Null output pointer.
    let input = valid_input(
        FB_STATUS_NEW,
        1,
        FB_EVENT_ACKNOWLEDGE,
        FB_ROLE_SUPERVISOR_TECHNICIAN,
        FB_REASON_NONE,
    );
    let rc = unsafe { validate_transition_raw(&input, std::ptr::null_mut()) };
    assert_eq!(rc, FB_DECISION_INVALID_INPUT);

    // Both null.
    let rc = unsafe { validate_transition_raw(std::ptr::null(), std::ptr::null_mut()) };
    assert_eq!(rc, FB_DECISION_INVALID_INPUT);

    // Each rejection kind clears junk from the output via the raw ABI.
    let rejected_cases = [
        (
            valid_input(
                FB_STATUS_NEW,
                1,
                FB_EVENT_ACKNOWLEDGE,
                FB_ROLE_SUPERVISOR_TECHNICIAN,
                FB_REASON_RECURRENCE,
            ),
            FB_DECISION_INVALID_INPUT,
        ),
        (
            make_input(
                FB_ENGINE_ABI_VERSION,
                FB_STATUS_NEW,
                1,
                FB_STATUS_ACKNOWLEDGED,
                1,
                FB_EVENT_ACKNOWLEDGE,
                FB_ROLE_SUPERVISOR_TECHNICIAN,
                FB_REASON_NONE,
            ),
            FB_DECISION_STALE_STATE,
        ),
        (
            valid_input(
                FB_STATUS_NEW,
                1,
                FB_EVENT_RESOLVE,
                FB_ROLE_SUPERVISOR_TECHNICIAN,
                FB_REASON_NONE,
            ),
            FB_DECISION_INVALID_TRANSITION,
        ),
        (
            valid_input(
                FB_STATUS_NEW,
                1,
                FB_EVENT_ACKNOWLEDGE,
                FB_ROLE_OPERATOR_REPORTER,
                FB_REASON_NONE,
            ),
            FB_DECISION_ROLE_NOT_ALLOWED,
        ),
    ];
    for (case, expected_decision) in rejected_cases {
        let mut out = junk_output();
        let rc = unsafe { validate_transition_raw(&case, &mut out) };
        assert_eq!(rc, expected_decision, "input={case:?}");
        assert_eq!(out, rejected_output(expected_decision), "input={case:?}");
    }

    // Allowed transition overwrites junk with every output field.
    let create = valid_input(
        FB_STATUS_NONE,
        0,
        FB_EVENT_CREATE,
        FB_ROLE_OPERATOR_REPORTER,
        FB_REASON_NONE,
    );
    let mut out = junk_output();
    let rc = unsafe { validate_transition_raw(&create, &mut out) };
    assert_eq!(rc, FB_DECISION_ALLOWED);
    assert_eq!(out, allowed_output(FB_STATUS_NEW, 1, 1, FB_REASON_NONE));
}

#[test]
fn repeated_and_parallel_calls_are_stateless() {
    let inputs = [
        valid_input(
            FB_STATUS_NONE,
            0,
            FB_EVENT_CREATE,
            FB_ROLE_OPERATOR_REPORTER,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_NEW,
            1,
            FB_EVENT_ACKNOWLEDGE,
            FB_ROLE_OPERATOR_REPORTER,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_RESOLVED,
            2,
            FB_EVENT_STILL_DOWN,
            FB_ROLE_OPERATOR_REPORTER,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_VERIFIED,
            1,
            FB_EVENT_REOPEN,
            FB_ROLE_OWNER_MANAGER,
            FB_REASON_RECURRENCE,
        ),
        valid_input(
            FB_STATUS_ACKNOWLEDGED,
            1,
            FB_EVENT_RESOLVE,
            FB_ROLE_SUPERVISOR_TECHNICIAN,
            FB_REASON_NONE,
        ),
        valid_input(
            FB_STATUS_RESOLVED,
            1,
            FB_EVENT_VERIFY,
            FB_ROLE_OWNER_MANAGER,
            FB_REASON_NONE,
        ),
    ];

    // Repeated calls are deterministic.
    for input in &inputs {
        let expected = oracle_evaluate(input);
        for _ in 0..1000 {
            assert_eq!(validate_transition(input), expected);
        }
    }

    // Concurrent calls share no mutable state.
    let expected_all: Vec<TransitionOutput> = inputs.iter().map(oracle_evaluate).collect();
    let mut handles = Vec::new();
    for thread_index in 0..8usize {
        let inputs = inputs;
        let expected_all = expected_all.clone();
        handles.push(thread::spawn(move || {
            for iteration in 0..2000usize {
                let index = (thread_index * 7 + iteration) % inputs.len();
                let input = &inputs[index];
                let actual = validate_transition(input);
                assert_eq!(actual, expected_all[index]);
                // Also exercise the raw ABI with a junk-filled output.
                let mut raw_out = junk_output();
                let rc = unsafe { validate_transition_raw(input, &mut raw_out) };
                assert_eq!(rc, actual.decision);
                assert_eq!(raw_out, actual);
            }
        }));
    }
    for handle in handles {
        handle.join().expect("worker thread panicked");
    }
}
