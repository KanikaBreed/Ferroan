/* Copyright (c) 2026 Ferroan contributors
 * SPDX-License-Identifier: GPL-3.0-or-later
 *
 * C interface over Linden's Executor (D123). One environment, one chunk,
 * an integer result, then free. A separate entry runs one default script.
 * Another entry runs one fresh region start of a loaded prim's LSL item.
 * Separate entries read the memory account. Another entry runs one quanta
 * slice on the calling thread. A pair of entries keeps that script and
 * resumes it one window at a time. The Resident policy checks the injected
 * clock at the engine's safepoint.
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

/* Region-start say record caps. Keep these equal to START_SAYS and
 * START_SAY_BYTES in src/executor.rs. */
#define FERROAN_EXECUTOR_START_SAYS 8
#define FERROAN_EXECUTOR_START_SAY_BYTES 4096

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

/*
 * Fresh region start of one LSL script. Compiles the source, builds the
 * image and instantiates the script; the queued events are the state_entry
 * every fresh start posts plus changed when the default state handles it.
 * run != 0 also runs the sequence: the staged main, then state_entry when
 * it is pending and handled, then changed(change) when the state handles
 * it. run == 0 leaves the script unrun, a parcel-paused start. Records the
 * llSay messages packed as [int32 channel][uint32 length][bytes], at most
 * FERROAN_EXECUTOR_START_SAYS of them and FERROAN_EXECUTOR_START_SAY_BYTES
 * between them; *truncated is 1 when a say did not fit and recording
 * stopped. sim_fps and time_dilation are what GetRegionFPS and
 * GetRegionTimeDilation return inside the run. Returns 0 on success,
 * 1 on a compile error or a fault (text in err), 2 when the record does
 * not fit says_cap. The source is not read when len is above
 * FERROAN_EXECUTOR_CHUNK_BYTES.
 */
int ferroan_executor_region_start(const uint8_t *source, size_t len, int32_t change, int run,
                                  float sim_fps, float time_dilation, uint8_t *says, size_t says_cap,
                                  size_t *says_len, int *truncated, int *queued_state_entry,
                                  int *queued_changed, int *ran_state_entry, int *ran_changed,
                                  char *err, size_t err_cap);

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
