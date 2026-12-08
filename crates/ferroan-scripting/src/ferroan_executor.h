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
 * is above FERROAN_EXECUTOR_CHUNK_BYTES.
 */
FerroanRegion *ferroan_executor_region_open(const uint8_t *source, size_t len, int32_t change,
                                            int run, float sim_fps, float time_dilation,
                                            uint8_t *says, size_t says_cap, size_t *says_len,
                                            int *truncated, int *trunc_says, int *trunc_bytes,
                                            size_t *trunc_observed, int *queued_state_entry,
                                            int *queued_changed, int *ran_state_entry,
                                            int *ran_changed, float *sleep, int *finished,
                                            char *err, size_t err_cap);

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
                                     char *err, size_t err_cap);

/* Frees the kept region start. A null pointer does nothing. */
void ferroan_executor_region_close(FerroanRegion *region);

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

/*
 * The conformance cases of P4.28a4, each named by its TEST_CASE in
 * tests/SLConformance.test.cpp at the pin. The value covers the P4.28a1 to
 * P4.28a3 cases, which need no registration beyond the test-only part's
 * defaults.
 */
#ifdef FERROAN_CONFORMANCE
#define FERROAN_CONFORMANCE_CASE_VALUE 0
#define FERROAN_CONFORMANCE_CASE_LLEVENTS 1
#define FERROAN_CONFORMANCE_CASE_LLTIMERS 2
#define FERROAN_CONFORMANCE_CASE_LYIELDABLE 3
#define FERROAN_CONFORMANCE_CASE_LLPRIM 4
#define FERROAN_CONFORMANCE_CASE_LLPARTICLE 5
/* The largest script name the entry accepts; the name bounds the chunk name
 * the entry builds for luau_load. */
#define FERROAN_CONFORMANCE_NAME_BYTES 256
#endif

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
 * completed. The return is 5 when the recursive yieldable helper refused a
 * descent past the depth bound: a count past the bound before its first
 * descent, or a nested chain whose level would push the run's live helper
 * frames past one full in-limit chain. The refused count — or, on a nesting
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
