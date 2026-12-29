/*
 * FactoryBoy pure transition engine - C ABI version 1.
 *
 * This header is C-compatible. Only fixed-width integers cross the boundary;
 * no STL types, pointers to heap objects, or callbacks are exposed.
 *
 * The module is pure and deterministic: no I/O, allocation, clock, or IDs.
 * There is no Closed status. Closed is a derived reporting label only.
 */
#ifndef FACTORYBOY_ENGINE_H
#define FACTORYBOY_ENGINE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define FB_ENGINE_ABI_VERSION 1u

/* Ticket statuses (canonical names from docs/mvp-scope.md). */
enum fb_status {
    FB_STATUS_NONE = 0,
    FB_STATUS_NEW = 1,
    FB_STATUS_ACKNOWLEDGED = 2,
    FB_STATUS_RESOLVED = 3,
    FB_STATUS_VERIFIED = 4,
    FB_STATUS_REOPENED = 5
};

/* Lifecycle event types. */
enum fb_event_type {
    FB_EVENT_CREATE = 1,
    FB_EVENT_ACKNOWLEDGE = 2,
    FB_EVENT_RESOLVE = 3,
    FB_EVENT_VERIFY = 4,
    FB_EVENT_STILL_DOWN = 5,
    FB_EVENT_REOPEN = 6
};

/* Proposed workflow roles (caller claims; no authentication here). */
enum fb_actor_role {
    FB_ROLE_OPERATOR_REPORTER = 1,
    FB_ROLE_SUPERVISOR_TECHNICIAN = 2,
    FB_ROLE_OWNER_MANAGER = 3
};

/* Reopen reasons. NONE means "no reason supplied". */
enum fb_reopen_reason {
    FB_REASON_NONE = 0,
    FB_REASON_STILL_DOWN = 1,
    FB_REASON_FAILED_VERIFICATION = 2,
    FB_REASON_RECURRENCE = 3
};

/* Decisions returned by fb_validate_transition. */
enum fb_decision {
    FB_DECISION_ALLOWED = 0,
    FB_DECISION_INVALID_INPUT = 1,
    FB_DECISION_STALE_STATE = 2,
    FB_DECISION_INVALID_TRANSITION = 3,
    FB_DECISION_ROLE_NOT_ALLOWED = 4
};

/* Transition request. Total size: 32 bytes. */
typedef struct fb_transition_input {
    uint32_t abi_version;      /* offset 0  */
    int32_t  current_status;   /* offset 4  */
    int32_t  current_cycle_no; /* offset 8  */
    int32_t  expected_status;  /* offset 12 */
    int32_t  expected_cycle_no;/* offset 16 */
    int32_t  event_type;       /* offset 20 */
    int32_t  actor_role;       /* offset 24 */
    int32_t  reopen_reason;    /* offset 28 */
} fb_transition_input;

/* Transition result. Total size: 20 bytes. */
typedef struct fb_transition_output {
    int32_t decision;          /* offset 0  */
    int32_t next_status;       /* offset 4  */
    int32_t next_cycle_no;     /* offset 8  */
    int32_t cycle_increment;   /* offset 12 */
    int32_t normalized_reason; /* offset 16 */
} fb_transition_output;

/* Returns FB_ENGINE_ABI_VERSION. */
uint32_t fb_engine_abi_version(void);

/*
 * Validates a transition.
 *
 * Always zeroes *out first when out is non-NULL. On any rejection only
 * out->decision is set; all other fields stay zero. On FB_DECISION_ALLOWED
 * every output field is populated.
 */
int32_t fb_validate_transition(const fb_transition_input *in,
                               fb_transition_output *out);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* FACTORYBOY_ENGINE_H */
