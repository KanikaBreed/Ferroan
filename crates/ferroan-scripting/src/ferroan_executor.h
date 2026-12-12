/* Copyright (c) 2026 Ferroan contributors
 * SPDX-License-Identifier: MIT
 *
 * C interface over Linden's Executor (D123). One environment, one chunk,
 * an integer result, then free. A separate entry runs one default script.
 * A trio of entries opens one fresh region start of a loaded prim's LSL
 * item, keeps that instance on the calling thread and drives its
 * continuations one bounded drive at a time. A save entry serializes a kept
 * start's thread and a restore entry rebuilds one from its asset and payload
 * through the engine's own serializeState and restoreState. A set of entries
 * restores one script outside the region sessions and dispatches, resumes,
 * captures and re-saves it. Separate entries read the memory account.
 * Another entry runs one quanta slice on the calling thread. A pair of
 * entries keeps that script and resumes it one window at a time. The
 * Resident policy checks the injected clock at the engine's safepoint.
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

/* Keep this equal to SNAPSHOT_BYTES in src/snapshot.rs. */
#define FERROAN_EXECUTOR_SNAPSHOT_BYTES 8388608

/* The ran-event array one drive copies out: a drive runs at most one slice
 * per event, so the list never passes the slice cap. Keep this equal to
 * FERROAN_EXECUTOR_REGION_START_SLICES. */
#define FERROAN_EXECUTOR_RAN_EVENTS 8

/* Caps on a posted listen event's name and message bytes. The pin's listen
 * path bounds neither — PhloxListenManager's PostListenEvent passes both as
 * strings — so these are Ferroan's own bounds on outside input, taking the
 * pin's chat numbers: SendChatMessage's 255-byte name field and CapChatBytes'
 * 1,024-byte message. The Rust side refuses a longer event before the call and
 * reports it under script.chat-name / script.chat-bytes; the call refuses these
 * caps too as the boundary's own bound. Keep these equal to POST_NAME_BYTES and
 * POST_MESSAGE_BYTES in src/events.rs. */
#define FERROAN_EXECUTOR_POST_NAME_BYTES 255
#define FERROAN_EXECUTOR_POST_MESSAGE_BYTES 1024

/* The posted event kinds a drive is handed (the head of the session's
 * posted queue, P4.6). */
#define FERROAN_HEAD_NONE 0
#define FERROAN_HEAD_TIMER 1
#define FERROAN_HEAD_LISTEN 2

/* The posted event's outcome a drive reports: 0 it stays queued, 1 it was
 * delivered to its handler, 2 the current state has no handler for it and it
 * is dropped, 3 a timer request recorded during this drive removed it
 * (RemovePendingTimerEvent) before it could run. */
#define FERROAN_HEAD_STAYS 0
#define FERROAN_HEAD_DELIVERED 1
#define FERROAN_HEAD_DROPPED 2
#define FERROAN_HEAD_REPLACED 3

/* The ran-event codes, the Phlox event names the recording's trace spells:
 * 1 STATE_ENTRY, 2 STATE_EXIT, 3 CHANGED, 4 TIMER, 5 LISTEN. */
#define FERROAN_RAN_STATE_ENTRY 1
#define FERROAN_RAN_STATE_EXIT 2
#define FERROAN_RAN_CHANGED 3
#define FERROAN_RAN_TIMER 4
#define FERROAN_RAN_LISTEN 5

/* Bytes one saved thread payload may carry, saved out and restored in. Keep
 * these equal to STATE_BYTES in src/executor.rs. The pin caps the state an
 * object carries at (MAX_EVENT_QUEUE_SIZE + 1) * MAX_MEMORY
 * (PhloxEngine.cs MaxCarriedStateBytes); the Luau payload shares that order
 * of magnitude, and Ferroan's own blob caps are 8 MiB
 * (yengine.object-bytes, yengine.migrate-bytes). */
#define FERROAN_EXECUTOR_STATE_BYTES 8388608

/* Bytes one restored asset (compiled bytecode) may carry. Keep this equal to
 * ASSET_BYTES in src/executor.rs. The asset comes from compiling a source
 * the script.chunk-bytes cap (1,048,576) already bounds; the compiled size
 * stays inside this cap for sources at that bound. */
#define FERROAN_EXECUTOR_ASSET_BYTES 8388608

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
 * FERROAN_EXECUTOR_CHUNK_BYTES. Returns 3 when the compiler refused the
 * source, 2 when the say does not fit in message_cap (*message_len is still
 * the full length), and 1 when the run failed or an argument was missing:
 * the compile failure is told from the run failure. sim_fps and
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
 * GetRegionFPS and GetRegionTimeDilation return inside the run.
 * *timer_requested is 1 when the drive recorded an llSetTimerEvent request;
 * *timer_seconds is its raw LSL seconds (the last request of the drive, the
 * host applies it after the drive). *ran_count arrives as the length of the
 * *ran_kinds array — the capacity crosses the boundary the way says_cap and
 * err_cap do — and leaves as how many of the drive's completed events were
 * written into it, at most FERROAN_EXECUTOR_RAN_EVENTS codes (the ran-event
 * codes above) and never more than the array's length, in order. Null on a
 * compile error or a fault (text in err); *killed is 1 when the fault is
 * the script being killed by an unhandled error, as the pin's
 * TerminateWithError kills it, and err then carries the engine's message
 * (Q336); *compile_refused is 1 only when the compiler refused the source,
 * so the compile phase is told from a fault after it. The source is not
 * read when len is above FERROAN_EXECUTOR_CHUNK_BYTES. *lane_parked is 1
 * when a service lane host call parked the script (the lane owns the session
 * until the scheduler answers the call; see
 * ferroan_executor_lane_take_request).
 */
FerroanRegion *ferroan_executor_region_open(const uint8_t *source, size_t len, int32_t change,
                                            int run, float sim_fps, float time_dilation,
                                            uint8_t *says, size_t says_cap, size_t *says_len,
                                            int *truncated, int *trunc_says, int *trunc_bytes,
                                            size_t *trunc_observed, int *queued_state_entry,
                                            int *queued_changed, int *ran_state_entry,
                                            int *ran_changed, float *sleep, int *finished,
                                            int *killed, int *timer_requested,
                                            double *timer_seconds, int *ran_count,
                                            int *ran_kinds, int *compile_refused,
                                            int *lane_parked, char *err, size_t err_cap);

/*
 * One more drive of a kept region start: clears the sleep the scheduler
 * served, resumes any handler in flight, commits a pending state change, runs
 * the pending state bits and the posted changed, and delivers the posted head
 * event when the session reaches its delivery point. The head is the front of
 * the session's posted queue: head_kind is FERROAN_HEAD_NONE, _TIMER or
 * _LISTEN; a listen head carries its four arguments (head_channel, the name
 * bytes, the 16-byte key, the message bytes), each pointer valid for the call
 * and its length at most FERROAN_EXECUTOR_POST_NAME_BYTES /
 * FERROAN_EXECUTOR_POST_MESSAGE_BYTES. *head_outcome reports what the drive
 * did with the head (the codes above). The other outputs have the shape of
 * ferroan_executor_region_open's. Returns 0 when the drive ran,
 * 1 on a fault or an engine refusal (text in err), 2 when the record does
 * not fit says_cap, and 3 when the script was killed by an unhandled error
 * (Q336); err then carries the engine's message.
 */
int ferroan_executor_region_continue(FerroanRegion *region, float sim_fps, float time_dilation,
                                     int head_kind, int32_t head_channel,
                                     const uint8_t *head_name, size_t head_name_len,
                                     const uint8_t *head_key, const uint8_t *head_message,
                                     size_t head_message_len,
                                     uint8_t *says, size_t says_cap, size_t *says_len,
                                     int *truncated, int *trunc_says, int *trunc_bytes,
                                     size_t *trunc_observed, int *queued_state_entry,
                                     int *queued_changed, int *ran_state_entry,
                                     int *ran_changed, float *sleep, int *finished,
                                     int *head_outcome, int *timer_requested,
                                     double *timer_seconds, int *ran_count,
                                     int *ran_kinds, int *lane_parked,
                                     char *err, size_t err_cap);

/* Frees the kept region start. A null pointer does nothing. */
void ferroan_executor_region_close(FerroanRegion *region);

/* Longest OSSL gate denial text, in bytes. Keep this equal to
 * OSSL_DENIAL_BYTES in src/executor.rs. */
#define FERROAN_EXECUTOR_OSSL_DENIAL_BYTES 1024

/*
 * The OSSL gate's master switch for every script the calling thread runs
 * from now on (Q418). len 0: the switch is on, and an `os*` placeholder
 * answers. Otherwise text is the gate's denial: an `os*` call that no row
 * has bound kills the script with exactly that message, as Phlox's tick
 * catch stops a script on the gate's VMException. The bytes are copied.
 * Returns 1, and changes nothing, when len is above
 * FERROAN_EXECUTOR_OSSL_DENIAL_BYTES or text is null with len above 0.
 */
int ferroan_executor_set_ossl_denial(const char *text, size_t len);

/*
 * Serializes the kept region start's thread: the engine's serializeState
 * over the script it holds. The script must not be inside an execute call;
 * the shim refuses while one of its own drives is in flight, and the script
 * thread only calls this between drives. Writes the payload packed as the
 * engine wrote it, at most cap bytes; *out_len is the full payload length
 * even when it does not fit. Returns 0 on success, 1 when the engine refuses
 * (text in err) or the script has no instance, 2 when the payload does not
 * fit cap, and 3 when the serialised payload is past
 * FERROAN_EXECUTOR_STATE_BYTES — that refusal comes before *out_len is
 * written or anything is copied, since the engine's own materialisation is
 * uncapped, and *big_len (when not null) carries the observed length the
 * refusal does not hand over as *out_len. The payload is the executor state
 * only: sleep, memory limit, fault, state registers and the thread blob.
 * Host state is not in it.
 */
int ferroan_executor_region_save(FerroanRegion *region, uint8_t *out, size_t cap, size_t *out_len,
                                 size_t *big_len, char *err, size_t err_cap);

/*
 * Restores one saved thread onto a fresh instance: the engine's restoreState
 * over a script instantiated from the item's own LSL source, compiled the
 * same way ferroan_executor_region_open compiles it. The source is not read
 * when len is above FERROAN_EXECUTOR_CHUNK_BYTES, nor the payload when
 * state_len is above FERROAN_EXECUTOR_STATE_BYTES; both are refused before
 * the engine reads them. The restored session keeps the payload's registers:
 * a handler in flight resumes where it stopped, a pending state change is
 * still pending, and a sleep the payload carries parks the session until the
 * host serves it. The returned handle drives through
 * ferroan_executor_region_continue like a fresh start's, and the same close
 * frees it. *sleep is the sleep the payload carries and *finished says the
 * restored script has no work left. *memory_limit receives the memory limit
 * the payload carried and the engine applied, written when the payload
 * parsed; a restored session whose limit is above the engine default
 * (kDefaultMemoryLimit, 131072) is refused, because Ferroan's runtime never
 * allows more than that, and the refusal names the limit on
 * script.restored-memory. Null on a refusal (text in err),
 * including a payload the engine refuses as truncated, of another version,
 * of another flavor, or naming a state the asset lacks.
 */
FerroanRegion *ferroan_executor_region_restore(const uint8_t *source, size_t len,
                                               const uint8_t *state, size_t state_len,
                                               float sim_fps, float time_dilation,
                                               float *sleep, int *finished,
                                               int64_t *memory_limit, char *err, size_t err_cap);

typedef struct FerroanSaved FerroanSaved;

/*
 * Opens one restored script outside the region sessions: builds the image
 * from `asset`, instantiates the script and restores `state` onto it, the
 * same restoreState the region path uses. The caps are the restore entry's.
 * Writes the restored registers: the handler in flight and the sticky
 * handler (bit masks, 0 between handlers), the events awaiting dispatch, the
 * current state, whether a handler is resumable, the sleep the payload
 * carries, and the memory limit the payload carried and the engine applied
 * (refused above the engine default, as the region restore entry refuses
 * it). The script's prints are captured from here on, capped as the quanta
 * session's are. Null on a refusal (text in err).
 */
FerroanSaved *ferroan_executor_saved_open(const uint8_t *asset, size_t asset_len,
                                          const uint8_t *state, size_t state_len,
                                          int64_t *current_handler, int64_t *sticky_handler,
                                          int64_t *current_events, int *current_state,
                                          int *handler_active, float *sleep,
                                          int64_t *memory_limit, char *err, size_t err_cap);

/*
 * Dispatches one event at the restored script and runs it in one bounded
 * window, the shape the engine's own fixture test dispatches with. The event
 * is a registry index (1 through the last known event); an unknown index is
 * refused before the engine sees it. A script with a handler in flight is
 * refused with that state, as the engine refuses a dispatch over a resumable
 * handler. Writes the run's HandlerRunStatus, the handler and sleep state
 * after the run, and every print the script has made since the open, one
 * line each. A faulted script reports HandlerRunStatus::Fault. Returns 0
 * when the run answered, 1 on a refusal (text in err), 2 when the prints do
 * not fit printed_cap.
 */
int ferroan_executor_saved_dispatch(FerroanSaved *saved, int event, int *status,
                                    int *handler_active, float *sleep,
                                    uint8_t *printed, size_t printed_cap, size_t *printed_len,
                                    char *err, size_t err_cap);

/*
 * Resumes the handler in flight (or the staged main) in one bounded window,
 * the engine's resumeEventHandler. Writes the run's HandlerRunStatus, the
 * handler and sleep state after the run, and every print since the open. A
 * faulting resume reports HandlerRunStatus::Fault through *status and still
 * returns 0, as the dispatch entry does. Returns 0 when the run answered, 1
 * on a refusal (text in err), 2 when the prints do not fit printed_cap.
 */
int ferroan_executor_saved_resume(FerroanSaved *saved, int *status,
                                  int *handler_active, float *sleep,
                                  uint8_t *printed, size_t printed_cap, size_t *printed_len,
                                  char *err, size_t err_cap);

/*
 * Serializes the restored script's thread again, the engine's serializeState
 * into at most cap bytes; *out_len is the full length even when it does not
 * fit. Returns 0 on success, 1 when the engine refuses, 2 when the payload
 * does not fit cap, and 3 when the serialised payload is past
 * FERROAN_EXECUTOR_STATE_BYTES — that refusal comes before *out_len is
 * written or anything is copied, and *big_len (when not null) carries the
 * observed length the refusal does not hand over as *out_len.
 */
int ferroan_executor_saved_save(FerroanSaved *saved, uint8_t *out, size_t cap, size_t *out_len,
                                size_t *big_len, char *err, size_t err_cap);

/* Frees the restored script. A null pointer does nothing. */
void ferroan_executor_saved_close(FerroanSaved *saved);

/*
 * Like ferroan_executor_run_script, but records every say in order, up to
 * the two caps passed here. Each say is written into out as a
 * little-endian int32 channel, a little-endian uint32 byte length, then the
 * message bytes. *says is the count and *out_len the bytes written. When
 * sleep_ms is non-null it receives the milliseconds of the last ScriptSleep
 * a pure function wrote during the run (0 when none did), on every return
 * path. The recorded says are written even when the script faulted or a cap
 * stopped it. Returns 0 finished, 1 the script or a say failed (text in
 * err), 2 the buffer is too small (*out_len is the size it needs), 3 a say
 * passed the line cap, 4 a say passed the byte cap. Under 3 and 4 *say_over
 * is the value that crossed: the line count including the say past the line
 * cap, or the message-byte total including the say past the byte cap. The
 * source is not read when len is above FERROAN_EXECUTOR_CHUNK_BYTES.
 */
int ferroan_executor_run_script_says(const uint8_t *source, size_t len, int is_lsl,
                                     float sim_fps, float time_dilation, size_t say_count_cap, size_t say_bytes_cap,
                                     uint8_t *out, size_t out_cap, size_t *out_len, size_t *says, uint64_t *say_over,
                                     int32_t *sleep_ms, char *err, size_t err_cap);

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

/*
 * Runs one LSL source with snapshot globals. The staged main initializes the
 * globals, then each entry of the blob is written into the global it names
 * (the Rust side names them `_g<name>`, the slua compiler's convention), then
 * state_entry runs and the say is recorded as ferroan_executor_run_script
 * records it. sim_fps and time_dilation are what GetRegionFPS and
 * GetRegionTimeDilation return inside the run. The blob is the
 * little-endian encoding documented in src/snapshot.rs; every length is
 * bounded while it is parsed and a blob longer than
 * FERROAN_EXECUTOR_SNAPSHOT_BYTES is not read. The source is not read when
 * len is above FERROAN_EXECUTOR_CHUNK_BYTES.
 *
 * Returns 0 on success, 1 on a refusal (the message in err), 2 when the say
 * record exceeds the buffer, 3 when the parse element budget refused the
 * blob, and 4 when the parse depth bound refused it. parse_observed then
 * receives the quantity the bound was crossed at — the charge the parse
 * would have taken for 3, the depth the blob nested to for 4 — and the Rust
 * side reports it as script.snapshot-parse-bytes or script.snapshot-depth.
 */
int ferroan_executor_run_snapshot_script(const uint8_t *source, size_t len, float sim_fps,
                                         float time_dilation, const uint8_t *blob, size_t blob_len,
                                         int32_t *channel, uint8_t *message, size_t message_cap,
                                         size_t *message_len, size_t *parse_observed, char *err,
                                         size_t err_cap);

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

/*
 * The conformance cases of P4.28a1 to P4.28a5, each named by its TEST_CASE in
 * tests/SLConformance.test.cpp at the pin. The case selects the test-only
 * registrations the shim makes for it, mirroring what each pinned TEST_CASE's
 * setup registers on the bare VM. The value covers the P4.28a1 to P4.28a3
 * cases and memory hygiene, which need no registration beyond the test-only
 * part's defaults; the two OoM cases run at the memory limits their pinned
 * setups charged (200 and 48,000 bytes), not at the host's corpus limit.
 */
#ifdef FERROAN_CONFORMANCE
#define FERROAN_CONFORMANCE_CASE_VALUE 0
#define FERROAN_CONFORMANCE_CASE_LLEVENTS 1
#define FERROAN_CONFORMANCE_CASE_LLTIMERS 2
#define FERROAN_CONFORMANCE_CASE_LYIELDABLE 3
#define FERROAN_CONFORMANCE_CASE_LLPRIM 4
#define FERROAN_CONFORMANCE_CASE_LLPARTICLE 5
#define FERROAN_CONFORMANCE_CASE_MEMORY_HYGIENE 6
#define FERROAN_CONFORMANCE_CASE_TABLE_CLONE_OOM 7
#define FERROAN_CONFORMANCE_CASE_WEAK_TABLE_OOM 8
#define FERROAN_CONFORMANCE_CASE_RULESET_BUILDER_COLLECTION 9
/* The largest script name the entry accepts; the name bounds the chunk name
 * the entry builds for luau_load. */
#define FERROAN_CONFORMANCE_NAME_BYTES 256
#endif

/*
 * ── The permission-grant session (P4.12) ─────────────────────────────────
 *
 * One LSL script's grant flow, the engine's half of the pin's. The open
 * compiles one LSL source, installs the grant functions beside the say,
 * region-clock and memory bindings, runs state_entry, and keeps the script.
 * The answer applies the host's answer to the pending question as the pin's
 * answer path applies it - the grant is the answer masked to what was asked,
 * the granter is noted - and runs run_time_permissions with the granted
 * mask. The readout writes the run's observations as lines and drains the
 * cut entries and the drop counters, so each cut and each drop is reported
 * once:
 *
 *   event <NAME> <ran|dropped>
 *   said <channel> <lowercase hex of the kept text>
 *   question <task id> <mask asked>
 *   controls <controls> <accept> <pass_on>
 *   granter <key>
 *   mask <n>
 *   queue <n>
 *   cut <original byte length>
 *   dropped-says <n>
 *   dropped-events <n>
 *
 * The event and said lines come in the pin's groups: the events the run
 * dispatched, then the says in order. The question, controls and granter
 * lines appear once the run has them, and the question line stays after the
 * answer. The cut lines follow the queue line, one per say the log cut at
 * the pin's chat bound, each carrying the say's original byte length; they
 * report on script.chat-bytes and drain with the readout.
 * FERROAN_PERMS_KEY_BYTES bounds one host-supplied key string;
 * FERROAN_PERMS_SAYS and FERROAN_PERMS_EVENTS bound the logs
 * (script.perms-says, script.perms-events). FERROAN_PERMS_SLICES bounds the
 * slices one state_entry or one run_time_permissions dispatch takes
 * (script.perms-slices): when the budget runs out the call fails with its
 * reason, and a non-null slices_hit pointer receives 1. Returns 0, 1 on
 * failure with the reason in err, or 2 when the log does not fit (*out_len
 * is the full length). The session is opened, answered, read and closed on
 * the thread that opened it; an answer or a read from another thread is
 * refused.
 */
#define FERROAN_PERMS_KEY_BYTES 64
#define FERROAN_PERMS_SAYS 64
#define FERROAN_PERMS_EVENTS 64
#define FERROAN_PERMS_SLICES 8

typedef struct FerroanPerms FerroanPerms;

/*
 * Compiles one LSL source and runs its state_entry, keeping the script for
 * the answer. task_id is the prim UUID the pin's question carries and
 * owner_id the prim's owner key llGetOwner returns; both are host-supplied,
 * non-empty and at most FERROAN_PERMS_KEY_BYTES. sim_fps and
 * time_dilation are what GetRegionFPS and GetRegionTimeDilation return
 * inside the run. Null on failure. The source is not read when len is above
 * FERROAN_EXECUTOR_CHUNK_BYTES. slices_hit, when not null, receives 1 when
 * the state_entry drive used its FERROAN_PERMS_SLICES budget without
 * finishing (script.perms-slices).
 */
FerroanPerms *ferroan_executor_perms_open(const uint8_t *source, size_t len, const char *task_id,
                                          size_t task_len, const char *owner_id, size_t owner_len,
                                          float sim_fps, float time_dilation, char *err, size_t err_cap,
                                          uint8_t *slices_hit);

/*
 * The host's answer to the pending question: the granter key the answering
 * client carries, non-empty and at most FERROAN_PERMS_KEY_BYTES, and the mask
 * the viewer allowed. Fails when no question is pending, as the pin's answer
 * path drops an answer for a question no longer waiting. slices_hit, when
 * not null, receives 1 when the run_time_permissions dispatch used its
 * FERROAN_PERMS_SLICES budget without finishing (script.perms-slices); the
 * session is then sealed, as nothing may dispatch on an unfinished handler.
 */
int ferroan_executor_perms_answer(FerroanPerms *session, const char *granter, size_t granter_len,
                                  int32_t answer, char *err, size_t err_cap, uint8_t *slices_hit);

/* Writes the run's observations. See the block above for the lines. */
int ferroan_executor_perms_readout(FerroanPerms *session, uint8_t *out, size_t out_cap, size_t *out_len,
                                   char *err, size_t err_cap);

/* Frees the session. A null pointer does nothing. */
void ferroan_executor_perms_close(FerroanPerms *session);

/*
 * Runs one conformance script (P4.28a1) on the Executor host: the source is
 * compiled with luau_compile_asset, the image is built, the script is
 * instantiated, and its staged chunk — the named chunk described below — is
 * resumed directly with lua_resume, the same loop the bare VM runs
 * (SLConformance.test.cpp 331-338): resume, loop while LUA_BREAK, then read
 * the last value off the completed thread's stack. No wrapper frame stands
 * between the resume and the chunk, so the chunk is the outermost frame and
 * the run carries no quanta window: the engine's interrupt callback returns
 * early outside a handler scope, so the entry installs its own deadline
 * interrupt callback around the resume loop and a script that never
 * completes is cut at the next safepoint (return 3, the elapsed milliseconds
 * in *result_len, refused on script.conformance-run-milliseconds); the
 * engine's allocation callback is inert outside those scopes too, so the
 * entry installs an allocation callback beside it that enforces the
 * script's memory limit with the engine's own accounting against the public
 * used-memory API (return 4, below). The Lyieldable and LLTimers cases
 * restore ares strict mode to the engine's default (false) before the image
 * is built, because both persist stacks that hold closures the serializer
 * must write by value, which strict mode refuses. The test-only part of the
 * shim registers integer, collectgarbage, give_uuid and give_quaternion, and
 * the environment carries the constant globals and the luaopen_ll testing
 * helpers. It also re-opens the base and ares libraries,
 * which the Executor's safe subset withholds (getfenv and setfenv, the
 * `ares` global), so the P4.28a3 cases run as shipped. LLEvents and LLTimers
 * stay with the Executor.
 * conformance_case selects the pinned case (the FERROAN_CONFORMANCE_CASE_*
 * values above). A case above its range is refused without reading the
 * source. The LLEvents, LLTimers, Lyieldable, llprim and llparticle cases
 * (P4.28a4) register what their pinned setups register: the breaker global,
 * the event registration callback that refuses "disallowed", the
 * SetLinkPrimitiveParamsFast and AdjustDamage stubs, the setclock, getclock
 * and get_last_interval globals with the timer clock and callback, the
 * yieldable closures, and serialize_particles. The LLEvents and LLTimers
 * cases also re-open the sl library with the engine's public luaopen_sl and
 * its expose_internal_funcs flag true, which is what the bare VM does and
 * what exposes _handleEvent and _tick the scripts call.
 * The P4.28a5 cases add what their pinned setups add and nothing else: memory
 * hygiene runs the values environment as it stands, the ruleset collection
 * case interns the descriptor names and registers ruleset_apply and
 * ruleset_serialize_rel, and the two OoM cases add change_memcat beside the
 * values environment. The two OoM cases run at the limit their pinned setup
 * charged (200 and 48,000 bytes) rather than at the corpus limit, and their
 * refusals land on the script as the engine's own memory error: see return 4
 * below.
 * The script's last return value is recorded when it is a string or a
 * number, as the pinned suite checks the last value on the stack. Its bytes
 * are written into result only when they fit result_cap; *result_len is the
 * full length, and the return is 2 when the value does not fit, in which
 * case nothing was written into result. The return is 3 when the resume loop
 * passed its time bound: the elapsed milliseconds are in *result_len,
 * nothing was written into result, and the caller refuses the run on
 * script.conformance-run-milliseconds. The return is 4 when the script's
 * memory bound refused the run — its initial charge, measured before the
 * first resume, or an allocation callback refusal during the run: the bytes
 * that crossed the bound are in *result_len, nothing was written into
 * result, and the caller refuses the run on script.conformance-memory-bytes.
 * A breach reports even when the script caught the engine's memory error and
 * completed. The two OoM cases are the exception to both halves of that:
 * each runs at its pinned limit, its initial charge is not refused up front,
 * and a breach during the run is not reported here — the refusal lands on the
 * allocating growth as the engine's own memory error, which is the case's
 * recorded result. Table Clone OoM's script catches the refused clone and
 * returns OK; Weak Table OoM's second fill is refused with nothing to catch
 * it, and the run faults "not enough memory". The return is 5 when the
 * recursive yieldable helper refused a descent past the depth bound: a count
 * past the bound before its first descent, or a nested chain whose level
 * would push the run's live helper frames past one full in-limit chain. The
 * refused count — or, on a nesting
 * hit, the live-frame count that crossed the budget — is in *result_len,
 * nothing was written into result, and the caller refuses the run on
 * script.conformance-recursion-depth. A hit reports even when the script
 * caught the helper's error and completed. Returns 0 when the script
 * completed, and 1 when it faulted or the source or environment was refused,
 * with the text in err when err is non-null and err_cap is at least 1. The
 * source is not read when len is above FERROAN_EXECUTOR_CHUNK_BYTES.
 *
 * `name`/`name_len` is the case's script file name (the TEST_CASE's
 * argument, e.g. "lltimers.lua"). The bare VM loads each chunk under
 * "=" + that name (SLConformance.test.cpp), and the lltimers script reads
 * the name back through debug.info; the Executor's image load hardcodes
 * "=lua_script" (Executor.cpp 200), so the entry compiles the source a
 * second time as raw bytecode, loads the chunk on the handler thread under
 * the pinned name and stages it in place of the image main. A null, empty,
 * overlong (above FERROAN_CONFORMANCE_NAME_BYTES) or NUL-containing name is
 * refused without reading the source.
 *
 * This entry exists only under the crate's `conformance` feature (the build
 * defines FERROAN_CONFORMANCE for it); the default library has neither this
 * declaration nor the implementation.
 */
#ifdef FERROAN_CONFORMANCE
int ferroan_executor_conformance(const uint8_t *source, size_t len, const char *name, size_t name_len,
                                 int conformance_case, uint8_t *result, size_t result_cap, size_t *result_len,
                                 char *err, size_t err_cap);

/*
 * Sets the process-wide FFlag::LuauCoroutineFinally for the conformance host
 * (P4.28a3). The pinned suite runs dangerouslyexecuterequiredmodule.lua
 * under both values of the flag (tests/SLConformance.test.cpp 1038-1045):
 * the flag selects the finish path the yield rejection takes and the
 * coroutine table's shape at VM open. The flag is a process-wide VM global
 * the engine never sets itself, so the second configuration runs in its own
 * test process, which sets the flag before the script thread starts.
 * Nonzero sets, zero clears.
 *
 * This entry exists only under the crate's `conformance` feature, like
 * ferroan_executor_conformance above.
 */
void ferroan_executor_conformance_coroutine_finally(int set);
#endif

#ifdef __cplusplus
}
#endif

#endif
