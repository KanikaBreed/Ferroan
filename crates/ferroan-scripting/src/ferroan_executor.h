/* Copyright (c) 2026 Ferroan contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * C interface over Linden's Executor (D123). One environment, one chunk,
 * an integer result, then free. A separate entry runs one default script.
 * A trio of entries opens one fresh region start of a loaded prim's LSL
 * item, keeps that instance on the calling thread and drives its
 * continuations one bounded drive at a time. Separate entries read the
 * memory account. Another entry runs one quanta slice on the calling
 * thread. A pair of entries keeps that script and resumes it one window at
 * a time. The Resident policy checks the injected clock at the engine's
 * safepoint.
 */
#ifndef FERROAN_EXECUTOR_H
#define FERROAN_EXECUTOR_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Keep this equal to CHUNK_BYTES in src/executor.rs. */
#define FERROAN_EXECUTOR_CHUNK_BYTES 1048576

/* Region-start say outbox caps, per drive. Keep these equal to START_SAYS
 * and START_SAY_BYTES in src/executor.rs. */
#define FERROAN_EXECUTOR_START_SAYS 64
#define FERROAN_EXECUTOR_START_SAY_BYTES 65536

/* Slices one region-start drive runs before the rest of the start goes back
 * to the run queue. Keep this equal to REGION_START_SLICES in
 * src/executor.rs. */
#define FERROAN_EXECUTOR_REGION_START_SLICES 8

/* Dataserver events one session's lane event queue holds. Keep this equal
 * to LANE_EVENTS in src/executor.rs. The pin's script event queue holds 64
 * and drops an incoming ordinary event when full. */
#define FERROAN_EXECUTOR_LANE_EVENTS 64

/* Bytes one piece of a lane answer may hold: the answer's value, an event's
 * query key and an event's answer text. Keep this equal to
 * LANE_ANSWER_BYTES in src/executor.rs. The pin caps no piece of a deferred
 * answer and carries it by reference, so this is Ferroan's own bound on what
 * the session record keeps; the number is the pin's budget for one script,
 * 131072 bytes (MemoryInfo.MAX_MEMORY 0x20000, the value llGetMemoryLimit
 * returns), because an answer the script cannot hold is refused rather than
 * copied. A piece above it is not read. */
#define FERROAN_EXECUTOR_LANE_ANSWER_BYTES 131072

/* Bytes one session's lane event queue may retain in total: the query keys and
 * the answer texts of the dataserver events it holds, added together. Keep
 * this equal to LANE_EVENT_BYTES in src/executor.rs.
 * FERROAN_EXECUTOR_LANE_ANSWER_BYTES bounds one piece, and the queue holds
 * FERROAN_EXECUTOR_LANE_EVENTS of them, each with two pieces, so one session's
 * queue alone can retain 16 MiB and the 64 held sessions about 1 GiB between
 * them. This is the bound on what the queue holds together, and its number is
 * the pin's own worst case for that queue, not one script's memory budget: the
 * pin bounds the queue by count alone (MAX_EVENT_QUEUE_SIZE 64,
 * RuntimeState.cs 23, 477-484), and the longest text its dataserver calls post
 * is 4,097 bytes — "1," on a MAX_EXPERIENCE_VALUE_BYTES 4,095 value,
 * LSLSystemAPI.cs 20571, 20596 — or MAX_KEYS_REPLY_CHARS 4,096 (:20651)
 * against a 36-character query key (:19545), so 64 queued events are 264,512
 * bytes there. The 131,072 one script's memory holds is below that: it drops
 * the 32nd of those events, which the pin delivers, and every later one.
 * An event that would carry the total above it is dropped and counted
 * for the scheduler's report (the pin drops an incoming ordinary event when
 * its queue is full), and none of it is copied. The total goes back down as
 * events dispatch. */
#define FERROAN_EXECUTOR_LANE_EVENT_BYTES 1048576

typedef struct FerroanExecutor FerroanExecutor;

/* One environment. Null if the engine did not start. */
FerroanExecutor *ferroan_executor_open(void);

/* Frees the environment. A null pointer does nothing. */
void ferroan_executor_close(FerroanExecutor *vm);

/*
 * Runs one Luau chunk in that environment. A second call fails.
 * Returns 0 and writes *result when the chunk returns one integer.
 * On any other return, writes a C string into err when err is non-null
 * and err_cap is at least 1. The chunk is not read when len is above
 * FERROAN_EXECUTOR_CHUNK_BYTES.
 */
int ferroan_executor_eval(FerroanExecutor *vm, const uint8_t *chunk, size_t len,
                          int32_t *result, char *err, size_t err_cap);

/*
 * Compiles one LSL source (is_lsl = 1) or one Luau source (is_lsl = 0) with
 * the library, reads the asset through the library header codec, and runs
 * state_entry or the top-level chunk. On success writes the channel and the
 * say bytes. The source is not read when len is above
 * FERROAN_EXECUTOR_CHUNK_BYTES. Returns 2 when the say does not fit in
 * message_cap; *message_len is still the full length. sim_fps and
 * time_dilation are what GetRegionFPS and GetRegionTimeDilation return.
 */
int ferroan_executor_run_script(const uint8_t *source, size_t len, int is_lsl,
                                float sim_fps, float time_dilation, int32_t *channel, uint8_t *message, size_t message_cap,
                                size_t *message_len, char *err, size_t err_cap);

typedef struct FerroanRegion FerroanRegion;

/*
 * One fresh region start of one LSL script. Compiles the source, builds the
 * image and instantiates the script, and keeps them in the returned handle:
 * the queued events are the state_entry every fresh start posts plus changed
 * when the default state handles it. run != 0 also drives the start sequence
 * as far as it goes: the staged main, then the pending state bits (a state
 * change runs the departing state's state_exit when the engine pended it and
 * commits with the engine's nextState()), then the posted changed while no
 * state change dropped it. A script the engine holds asleep is parked:
 * *sleep reports the seconds and *finished is 0; the host serves the sleep
 * and calls ferroan_executor_region_continue. run == 0 leaves the script
 * unrun, a parcel-paused start with its events queued. Copies out the
 * drive's llSay messages (its outbox, emptied when the next drive begins, so
 * every say is copied out once) packed as [int32 channel][uint32
 * length][bytes], at most FERROAN_EXECUTOR_START_SAYS of them and
 * FERROAN_EXECUTOR_START_SAY_BYTES between them; *truncated is 1 when a say
 * of this drive did not fit and the outbox stopped, *trunc_says or
 * *trunc_bytes names the cap, and *trunc_observed is the observed quantity
 * in that cap's unit. sim_fps and time_dilation are what
 * GetRegionFPS and GetRegionTimeDilation return inside the run. Null on a
 * compile error or a fault (text in err). The source is not read when len
 * is above FERROAN_EXECUTOR_CHUNK_BYTES. *lane_parked is 1 when a service
 * lane host call parked the script (the lane owns the session until the
 * scheduler answers the call; see ferroan_executor_lane_take_request).
 */
FerroanRegion *ferroan_executor_region_open(const uint8_t *source, size_t len, int32_t change,
                                            int run, float sim_fps, float time_dilation,
                                            uint8_t *says, size_t says_cap, size_t *says_len,
                                            int *truncated, int *trunc_says, int *trunc_bytes,
                                            size_t *trunc_observed, int *queued_state_entry,
                                            int *queued_changed, int *ran_state_entry,
                                            int *ran_changed, float *sleep, int *finished,
                                            int *lane_parked, char *err, size_t err_cap);

/*
 * One more drive of a kept region start: clears the sleep the scheduler
 * served, resumes any handler in flight, commits a pending state change and
 * runs the pending state bits and the posted changed. The outputs have the
 * shape of ferroan_executor_region_open's, and the says are this drive's. Returns 0 when the drive ran,
 * 1 on a fault or an engine refusal (text in err), 2 when the record does
 * not fit says_cap.
 */
int ferroan_executor_region_continue(FerroanRegion *region, float sim_fps, float time_dilation,
                                     uint8_t *says, size_t says_cap, size_t *says_len,
                                     int *truncated, int *trunc_says, int *trunc_bytes,
                                     size_t *trunc_observed, int *queued_state_entry,
                                     int *queued_changed, int *ran_state_entry,
                                     int *ran_changed, float *sleep, int *finished,
                                     int *lane_parked, char *err, size_t err_cap);

/* Frees the kept region start. A null pointer does nothing. */
void ferroan_executor_region_close(FerroanRegion *region);

/*
 * The service lane's defer request the parked host function recorded, for
 * the scheduler to take once after the drive that parked the session. The
 * wire is [uint32 fn_len][fn bytes][uint32 count][args...], each argument
 * either [uint8 kind][uint32 len][bytes] or [uint8 kind][int64 value],
 * little endian; the kinds are 0 (string), 1 (key) and 2 (integer).
 * Two-phase: with buf null or cap below the request's size the size goes
 * out in *out_needed and the request stays for the retry; with the buffer
 * sized the request is copied out and cleared. Returns 0 when copied out,
 * 1 when the buffer is too small, 2 when the session is not parked with a
 * request or the call is off the script thread (text in err).
 */
int ferroan_executor_lane_take_request(FerroanRegion *region, uint8_t *buf, size_t cap,
                                       size_t *out_len, size_t *out_needed,
                                       char *err, size_t err_cap);

/*
 * Stores the answer the lane ran for the parked call, after the scheduler's
 * sequence guard passed and before it puts the session back on the run queue
 * or the sleep heap; the next drive resumes the host function with it.
 * value_kind is 0 (no value), 1 (string) or 2 (key); value is the answer's
 * bytes. has_event with event_key/event_data is the dataserver event the
 * call's body posted: it joins the session's event queue in answer order
 * and dispatches when the handler goes inactive, as the pin queues every
 * event its script posts. The queue holds FERROAN_EXECUTOR_LANE_EVENTS; an
 * event arriving past the cap is dropped and events_dropped is set to 1 (the
 * scheduler reports it on script.lane-events). An answer without an event
 * leaves the pending events in place. No piece is copied while it is above
 * FERROAN_EXECUTOR_LANE_ANSWER_BYTES: the answer's value, the event key and
 * the event data are each checked first, and one above the cap is refused
 * before any copy. The queue's retained bytes are bounded too: an event that
 * would carry the total above FERROAN_EXECUTOR_LANE_EVENT_BYTES is dropped,
 * event_bytes_dropped is set to 1 and event_bytes_seen carries the total that
 * event would have made (the scheduler reports that on
 * script.lane-event-bytes). Both drops leave the answer itself stored.
 * Returns 0, 1 with the reason in err when the session is not parked or a
 * piece does not fit the contract, or 2 when a piece is above
 * FERROAN_EXECUTOR_LANE_ANSWER_BYTES and nothing was stored (the scheduler
 * reports that on script.lane-answer-bytes and faults the session).
 */
int ferroan_executor_lane_answer(FerroanRegion *region, uint8_t value_kind,
                                 const uint8_t *value, size_t value_len, int has_event,
                                 const uint8_t *event_key, size_t event_key_len,
                                 const uint8_t *event_data, size_t event_data_len,
                                 char *err, size_t err_cap, int *events_dropped,
                                 int *event_bytes_dropped, size_t *event_bytes_seen);

/*
 * Runs one Luau source to completion. The clock does not advance.
 * Writes grew, kept, used and the VM limit. Does not call lua_gc or
 * luaSL_may_interrupt. The source is not read when len is above
 * FERROAN_EXECUTOR_CHUNK_BYTES.
 */
int ferroan_executor_memory_grow(const uint8_t *source, size_t len, int *grew, int *kept, int *used,
                                 int *limit, char *err, size_t err_cap);

/*
 * Runs one Luau source that calls the memory host functions. Writes the
 * script's limit, the default-limit result, the other-value result, free,
 * used, and the VM limit and used after the script. SetMemoryLimit changes
 * the VM only when the argument is the default limit.
 * vm_used is the counter GetUsedMemory read. at_free_used is the counter
 * GetFreeMemory subtracted from the limit.
 */
int ferroan_executor_memory_host(const uint8_t *source, size_t len, int *limit, int *same, int *other,
                                 int *free_mem, int *used, int *vm_limit, int *vm_used, int *at_free_used, char *err,
                                 size_t err_cap);

/*
 * Runs one Luau source that allocates until the limit stops it.
 * Returns 0 when that source faults. Writes the fault text and the
 * integer global seen. seen stays at the value set before the allocation
 * when the lines after it do not run. A source that finishes is an error.
 */
int ferroan_executor_memory_fault(const uint8_t *source, size_t len, int *seen, char *fault, size_t fault_cap,
                                  char *err, size_t err_cap);

/*
 * Two scripts from one image. moving_start grows the first. moving_end
 * remeasures the second. Writes both baselines, both sizes after that, and
 * both gcinfo readings.
 */
int ferroan_executor_memory_pair(const uint8_t *source, size_t len, int *first_base, int *second_base,
                                 int *first_after, int *second_after, int *first_reading, int *second_reading,
                                 char *err, size_t err_cap);

/*
 * Runs one Luau source under the Resident policy. The quanta clock advances
 * by clock_step on every read and is process-global for this call. The first
 * resume is reported on its own. Later resumes zero the sleep first, the
 * same shape as the pin's quanta test, and stop at max_resumes. Returns 2
 * when that cap stops a script that is still preempted. *resumes is how
 * many resumes ran. Does not call lua_gc or luaSL_may_interrupt.
 */
int ferroan_executor_run_quanta(const uint8_t *source, size_t len, double clock_step, double quanta,
                                int max_resumes, int *first_status, int *yield_due, int *handler_active,
                                int *preemptions, int *resumes, float *sleep_after, uint8_t *printed,
                                size_t printed_cap, size_t *printed_len, char *err, size_t err_cap);

typedef struct FerroanQuanta FerroanQuanta;

/*
 * Loads one Luau source and runs its first resume. The handle keeps that
 * script. Null on failure. The source is not read when len is above
 * FERROAN_EXECUTOR_CHUNK_BYTES. *status is the resume's HandlerRunStatus.
 */
FerroanQuanta *ferroan_executor_quanta_open(const uint8_t *source, size_t len, double clock_step, double quanta,
                                            int *status, int *yield_due, int *handler_active, float *sleep_after,
                                            uint8_t *printed, size_t printed_cap, size_t *printed_len, char *err,
                                            size_t err_cap);

/*
 * One more resume of the same script. A preempted script has its sleep
 * cleared first. Returns 3 when the script has already finished. Returns 1
 * on a fault. Does not call lua_gc or luaSL_may_interrupt.
 */
int ferroan_executor_quanta_resume(FerroanQuanta *script, int *status, int *yield_due, int *handler_active,
                                   float *sleep_after, uint8_t *printed, size_t printed_cap, size_t *printed_len,
                                   char *err, size_t err_cap);

/* Frees the script. A null pointer does nothing. */
void ferroan_executor_quanta_close(FerroanQuanta *script);

#ifdef __cplusplus
}
#endif

#endif
