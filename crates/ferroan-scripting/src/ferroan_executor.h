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
#define FERROAN_EXECUTOR_START_SAYS 128
#define FERROAN_EXECUTOR_START_SAY_BYTES 131072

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

/* Caps on a posted remote_data event's key and data bytes (Q443). Ferroan's
 * own bounds, as the listen caps above: the pin's pump passes the channel,
 * the message id and the data as strings with no cap (XmlRequest.cs 79-83,
 * 101-105), and the send's failure text is the transport's exception message
 * whole (XMLRPCModule.cs 783-788). The numbers reuse the bounds the module
 * already charges: 64 the scene-call key cap (script.scene-key-bytes) and
 * 8,192 the module's own member-value cap (xmlrpc.value-bytes). The Rust side
 * refuses a longer event before the call and reports it under
 * script.remote-data-post-bytes; the call refuses these caps too as the
 * boundary's own bound. Keep these equal to POST_KEY_BYTES and
 * POST_DATA_BYTES in src/events.rs. */
#define FERROAN_EXECUTOR_POST_KEY_BYTES 64
#define FERROAN_EXECUTOR_POST_DATA_BYTES 8192

/* Bytes one posted dataserver event's answer text may carry (Q375). The
 * pin's fan-out posts the text whole (PhloxEngine.cs 2137-2163 at Pin10);
 * the bound is Ferroan's own, above sixteen times the largest line a
 * notecard reader answers. Keep this equal to POST_DATASERVER_BYTES in
 * src/events.rs; the Rust side refuses a longer post before the call and
 * reports it under script.dataserver-post-bytes. */
#define FERROAN_EXECUTOR_POST_DATASERVER_BYTES 1048576

/* The bytes a posted email event's four texts may carry together (Q273a):
 * the time, the sender, the subject and the message. Ferroan's own bound —
 * the pin's llGetNextEmail passes all four uncapped (LSLSystemAPI.cs
 * 15461-15470) and the queue it reads came from InsertEmail, which the pin
 * bounds only by a count (EmailModule.cs 292-314). The number is the send
 * path's own budget four times over: SendEmail refuses subject plus body past
 * m_MaxEmailSize (EmailModule.cs 418-422), whose shipped default is 4,096, and
 * this bound counts UTF-8 bytes where the module counts UTF-16 code units, so a
 * mail at the default carries at most about 12,288 bytes of the two and the
 * sender and the time fit the rest. The Rust side refuses a longer mail before
 * the post and reports it under script.email-post-bytes, and a mail past it is
 * dropped rather than cut. This count is the four texts alone: the packed
 * head_email buffer carries twenty bytes more — four u32 lengths and one i32 —
 * and region_continue allows exactly that many over the cap and refuses a
 * buffer longer than that. Keep this equal to EMAIL_POST_BYTES in
 * src/service.rs, and the twenty to kEmailWireOverhead in src/executor.cpp. */
#define FERROAN_EXECUTOR_EMAIL_POST_BYTES 16384

/* Cap on a posted link_message event's str bytes (Q243). Ferroan's own bound,
 * as the two above: the pin's llMessageLinked builds its EventParams from the
 * caller's string and bounds no text (LSLSystemAPI.cs 3076-3089 at Pin10),
 * the engine's script memory limit being the only ceiling the pin has. The
 * number is the script-chunk buffer bound (script.chunk-bytes), which the
 * other script-supplied-text bounds reuse. The Rust side refuses a longer
 * event before the call and reports it under script.link-message-bytes; the
 * call refuses this cap too as the boundary's own bound. The key is fixed at
 * 16 bytes and the two integers are the caller's own, so none of the three
 * needs a cap here. Keep this equal to POST_LINK_TEXT_BYTES in src/events.rs. */
#define FERROAN_EXECUTOR_POST_LINK_TEXT_BYTES 1048576
/* The posted event kinds a drive is handed (the head of the session's
 * posted queue, P4.6; the remote_data kind, Q443; the dataserver kind,
 * Q375; the object-event kind, Q272; the changed and control kinds, Q432d
 * (the frame posts a part's changed mask to its scripts and the viewer's
 * control flags to the scripts holding the controls), the email kind, Q273a,
 * the link_message kind, Q243 and the object_rez kind, Q450c. */
#define FERROAN_HEAD_NONE 0
#define FERROAN_HEAD_TIMER 1
#define FERROAN_HEAD_LISTEN 2
#define FERROAN_HEAD_REMOTE_DATA 3
/* The touch and collision events (Q272, P4.20): one kind carrying the
 * engine's event index in head_event (the slua LSLEvent numbers 3 to 11,
 * touch_start through land_collision_end), the integer argument in
 * head_count (every touch and collision handler reads one count) and the
 * vector argument in head_pos_x/y/z (the three land handlers read the
 * ground position). The engine's builtins.txt declares the nine shapes
 * (`event touch_start( integer num_detected )` and the rest). */
#define FERROAN_HEAD_OBJECT_EVENT 4
/* The dataserver event (Q375): the notecard fan-out's fetch answer, the
 * query key in head_ds_key and the answer's text in head_ds_data. Code 5 —
 * Q272's object-event kind took 4 first, so this row's moved off it. */
#define FERROAN_HEAD_DATASERVER 5
/* The email event the service lane's first production body posts (Q273a):
 * the mail one script took off the prim's queue, posted to every script of
 * that prim. Its five arguments ride the packed head_email buffer below.
 * Code 6 — Q375's dataserver kind took 5 by the time this merge landed. */
#define FERROAN_HEAD_EMAIL 6
/* The link message (Q243) takes the kind after the email event's: the rows
 * were cut apart and each claimed 4, and main's is the published one. It
 * moved again over 5, which origin/main's Q375 publishes for the dataserver
 * kind, and over 6, which origin/main's Q273a publishes for the email kind;
 * main's is the published one each time, so this row takes the next free
 * kind, 7. */
#define FERROAN_HEAD_LINK_MESSAGE 7
/* The changed and control kinds (Q432d, for Q507's and Q475's rows): the
 * changed kind carries the part's changed mask in head_change, the control
 * kind the agent's key in head_ctrl_agent and the two flag words in
 * head_ctrl_held and head_ctrl_change. Codes 8 and 9 — main's Q272
 * object-event, Q375 dataserver, Q273a email and Q243 link-message kinds
 * took 4, 5, 6 and 7 first, so the chase renumbered this row's two three
 * times: off 4 and 5 on 15 December, off the 6 the email kind took on the
 * chase onto Q273a, and off the 7 origin/main's Q243 publishes for the link
 * message on this merge. */
#define FERROAN_HEAD_CHANGED 8
#define FERROAN_HEAD_CONTROL 9
/* The object_rez kind (Q450c): the rezzed object's root key, posted by the
 * region to every script of the prim a rez named, as the pin's `PostObjectRez`
 * posts it to the calling prim's lane (`LSLSystemAPI.cs` 6418-6423 at Pin10
 * `7dbaf74dd6`, into `PhloxEngine.PostObjectEvent` and its `DrainPrimLane`,
 * PhloxEngine.cs 1968-2059). The head carries the key's 16 bytes in
 * head_oz_key and nothing else: the event's detect array is the empty one the
 * pin's call builds (`new DetectParams[0]`, 6420) and its handler's one
 * parameter is that key (`object_rez( key id )`, builtins.txt 1643 at SLua
 * a02d459a). Code 10 — the nine before it are Q272's object event 4, Q375's
 * dataserver 5, Q273a's email 6, Q243's link message 7, Q507's changed 8 and
 * Q475's control 9, every one of them published on main before this row. The
 * engine's own event number for `object_rez` is 31 (`LSLBuiltins.h`'s
 * `LUAU_LSL_EVENTS` in file order from 1); unlike the object-event kind, whose
 * index the head carries, this kind names one event and the head carries no
 * index. */
#define FERROAN_HEAD_OBJECT_REZ 10

/* The posted event's outcome a drive reports: 0 it stays queued, 1 it was
 * delivered to its handler, 2 the current state has no handler for it and it
 * is dropped, 3 a timer request recorded during this drive removed it
 * (RemovePendingTimerEvent) before it could run. */
#define FERROAN_HEAD_STAYS 0
#define FERROAN_HEAD_DELIVERED 1
#define FERROAN_HEAD_DROPPED 2
#define FERROAN_HEAD_REPLACED 3

/* The ran-event codes, the Phlox event names the recording's trace spells:
 * 1 STATE_ENTRY, 2 STATE_EXIT, 3 CHANGED, 4 TIMER, 5 LISTEN, 6 REMOTE_DATA,
 * 7 TOUCH_START, the nine object events Q272 delivers: 8 TOUCH,
 * 9 TOUCH_END, 10 COLLISION_START, 11 COLLISION, 12 COLLISION_END,
 * 13 LAND_COLLISION_START, 14 LAND_COLLISION, 15 LAND_COLLISION_END,
 * 16 DATASERVER (Q375; the lane's own dataserver events report it too, the
 * code having been 0 — unreported — until the row, and 8 having been Q272's
 * TOUCH by the time this merge landed), the email event Q273a delivers:
 * 17 EMAIL, 18 ON_REZ (Q450b: the rez's own post, which the pin raises
 * with the load — `PhloxExecutionScheduler.cs` 542-549 at Pin10
 * `7dbaf74dd6` — and which a region start never carries; code 17 was the
 * email's by the time this merge landed, so the rez's post moved to 18
 * behind it), and the link message Q243 delivers: 19 LINK_MESSAGE, then
 * 20 CONTROL (Q432d: the viewer's control input the frame posts to the
 * scripts holding the controls; code 8 was Q272's TOUCH by the time the row
 * arrived, 17 the email kind's, 18 the rez's and 19 the link message's by
 * the time of this merge, so the chase renumbered CONTROL off all four), and
 * 21 OBJECT_REZ (Q450c: the rezzed root's key the region posts to the scripts
 * of the prim a rez named, `LSLSystemAPI.cs` 6418-6423 at Pin10).
 * A drive's completion list writes the codes positive for an event that ran
 * to completion and negative for one the pin dropped without running it
 * (Q245): a state change's posted STATE_EXIT when the departing state has no
 * handler, and its posted STATE_ENTRY when the new state has none — the pin
 * posts both and its delivery drops them (`FindEventHandler`'s null, the
 * `Completed` firing), so the trace keeps their place. The minimum event
 * delay's post entry (P4.10) takes the TOUCH_START and CHANGED codes as its
 * two posted stimulus kinds, and the drive report's handler starts name their
 * events with the same codes, so the Rust side never reads the engine's own
 * event numbers. The pin posts a touch with the detected count 1
 * (`PhloxEngine.cs` PostTouchEvent,
 * `new object[] { 1 }`, at Pin10 `7dbaf74dd6`); a changed event carries its
 * mask. Keep these equal to RAN_TOUCH_START / RAN_CHANGED and the ran codes in
 * src/executor.rs. The link message is Q243's and takes the code after the
 * email event's: the rows were cut apart and each claimed the next free code,
 * five times — over 7, which main's published TOUCH_START kept and moved this
 * row to 8, over 8, which main's published TOUCH and its eight siblings took
 * and moved this row to 16, over 16, which origin/main's Q375 publishes for its
 * dataserver event, over 17, which origin/main's Q273a publishes for its email
 * event, and over 18, which origin/main's Q450b publishes for its rez post;
 * main's is the published one each time, so this row moves to 19 here. */
#define FERROAN_RAN_STATE_ENTRY 1
#define FERROAN_RAN_STATE_EXIT 2
#define FERROAN_RAN_CHANGED 3
#define FERROAN_RAN_TIMER 4
#define FERROAN_RAN_LISTEN 5
#define FERROAN_RAN_REMOTE_DATA 6
#define FERROAN_RAN_TOUCH_START 7
#define FERROAN_RAN_TOUCH 8
#define FERROAN_RAN_TOUCH_END 9
#define FERROAN_RAN_COLLISION_START 10
#define FERROAN_RAN_COLLISION 11
#define FERROAN_RAN_COLLISION_END 12
#define FERROAN_RAN_LAND_COLLISION_START 13
#define FERROAN_RAN_LAND_COLLISION 14
#define FERROAN_RAN_LAND_COLLISION_END 15
#define FERROAN_RAN_DATASERVER 16
#define FERROAN_RAN_EMAIL 17
#define FERROAN_RAN_ON_REZ 18
/* The link message takes the code after the email event's: the rows
 * were cut apart and each claimed the next free code, and main's is the
 * published one each time — 8 by Q272's touch family, then 16 by origin/main's
 * Q375 dataserver, then 17 by origin/main's Q273a email, then 18 by
 * origin/main's Q450b rez post — so this row holds 19. */
#define FERROAN_RAN_LINK_MESSAGE 19
/* The control event takes the code after the link message's, for the same
 * reason: main's is the published one each time, so Q432d's CONTROL moves
 * off the 19 it held to the next free code, 20. */
#define FERROAN_RAN_CONTROL 20
/* The object_rez event (Q450c) takes the code after the control event's, for
 * the same reason: main's is the published one each time, so this row holds
 * the next free code, 21. */
#define FERROAN_RAN_OBJECT_REZ 21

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
 * ── The URL host bridge (P4.F3.9, Q373) ───────────────────────────────────
 *
 * The region's URL module as the engine's four URL calls reach it:
 * llGetFreeURLs, llRequestURL, llRequestSecureURL and llReleaseURL
 * (LSLSystemAPI.cs 15393-15422, SyscallShim.cs 4397-4428). A null bridge
 * is the missing module: the calls answer the pin's no-module returns and
 * post nothing. Otherwise every entry must be non-null, and the owner
 * keeps `user` alive for the whole session. Every entry runs on the script
 * thread, inside one call, and returns 0, or 1 with the reason in err: an
 * err refuses the call and faults the script, the pin having no failure
 * path here. The output buffers are the caps below; an answer that does
 * not fit is refused, never cut.
 */
#define FERROAN_URL_CODE_BYTES 48
#define FERROAN_URL_STATUS_BYTES 32
#define FERROAN_URL_BODY_BYTES 1024

typedef struct FerroanUrlBridge {
    void *user;
    /*
     * llRequestURL / llRequestSecureURL (secure 0 or 1): the module draws
     * the key and answers. Writes the NUL-terminated key into code, the
     * status word (URL_REQUEST_GRANTED or URL_REQUEST_DENIED) into status,
     * and the event body — the URL with the legacy ending slash, or the
     * denial reason — into body; *body_len is the body's byte length. These
     * three are what the module's http_request post carries (UrlModule.cs
     * 227-230, 279, 308-310) and what the call returns.
     */
    int (*request)(void *user, int secure, char *code, size_t code_cap, char *status,
                   size_t status_cap, char *body, size_t body_cap, size_t *body_len, char *err,
                   size_t err_cap);
    /* llGetFreeURLs: the module's free count (UrlModule.cs 453-456). */
    int (*free_urls)(void *user, int32_t *free_count, char *err, size_t err_cap);
    /*
     * llReleaseURL: the URL's bytes, not NUL-terminated (SyscallShim.cs
     * 4421-4428 pops one string). A bound refusal is the module's own no-op
     * with its readout, not an err.
     */
    int (*release)(void *user, const char *url, size_t url_len, char *err, size_t err_cap);
} FerroanUrlBridge;

/*
 * One fresh start of one LSL script — a region start or a rez (Q450b).
 * Compiles the source, builds the image and instantiates the script, and
 * keeps them in the returned handle:
 * the queued events are the state_entry every fresh start posts plus changed
 * when the start brings an arrival change (a non-zero `change`) and the
 * default state handles it. `start_parameter` and `post_on_rez` are the
 * rez's two load facts (the pin's `PhloxLoadRequest.StartParam` and
 * `PostOnRez`, `PhloxEngine.cs` OnRezScript at Pin10 `7dbaf74dd6`): the
 * instance keeps `start_parameter` for its whole life — the pin's
 * `ScriptState.StartParameter`, `PhloxExecutionScheduler.cs` 368, which
 * `llGetStartParameter` (Q508) will read — and a non-zero `post_on_rez`
 * posts the `on_rez` with it after `state_entry` and before the changed
 * (542-549), whether or not the state handles it: the pin posts unconditionally
 * and the delivery drops a post no handler takes, and a state change takes
 * the pending post with it. The two doors: a region start passes
 * `post_on_rez` 0, `change` = `CHANGED_REGION_START` (0x400) and a zero
 * `start_parameter` — it runs the `state_entry` and the arrival changed
 * when the default state handles it, and no `on_rez`; a rez passes
 * `post_on_rez` 1, a zero `change` (the `NewRez` arrival change defaults
 * to 0) and the rez's start parameter — the agent door's is 0
 * (`InventoryAccessModule.cs` 1114). run != 0 also drives
 * the start sequence as far as it goes: the staged main, then the pending
 * state bits (a state change runs the departing state's state_exit when the
 * engine pended it and commits with the engine's nextState()), then the
 * posted on_rez while the load posted one, then the posted changed while no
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
 * err_cap do — and leaves as how many of the drive's event completions were
 * written into it, at most FERROAN_EXECUTOR_RAN_EVENTS codes (the ran-event
 * codes above, negative for a dropped completion) and never more than the
 * array's length, in the pin's completion order. Null on a
 * compile error or a fault (text in err); *killed is 1 when the fault is
 * the script being killed by an unhandled error, as the pin's
 * TerminateWithError kills it, and err then carries the engine's message
 * (Q336); *compile_refused is 1 only when the compiler refused the source,
 * so the compile phase is told from a fault after it. The source is not
 * read when len is above FERROAN_EXECUTOR_CHUNK_BYTES. *lane_parked is 1
 * when a service lane host call parked the script (the lane owns the session
 * until the scheduler answers the call; see
 * ferroan_executor_lane_take_request).
 *
 * The minimum event delay observations (P4.10): *min_delay_ms is the floor
 * the script's `llMinEventDelay` calls left on the session, in milliseconds
 * (the session's value now, not only this drive's). *start_count arrives as
 * the length of the *start_events and *start_floors arrays — the capacity
 * crosses the boundary the way *ran_count's does — and leaves as how many of
 * the drive's handler starts were written into it, at most
 * FERROAN_EXECUTOR_REGION_START_SLICES (one per slice) and never more than
 * the arrays' length, with *start_events[i] the ran-event code of the event
 * and *start_floors[i] the floor at that start in milliseconds.
 * *state_changed is 1 when a handler this drive committed a state
 * change, which clears the scheduler's held queue as the pin's
 * StateChangePrep does.
 *
 * The reset and state-change observations (Q245, P4.11): *reset is 1 when
 * the drive ran an llResetScript — the shim ran the engine half of the
 * pin's ResetNow inside the drive (the handler is destroyed with its
 * event, the script reloaded to its default state with a fresh
 * state_entry pending), and the scheduler half (the queue clear with its
 * drops, the reset throttle, the sleep heap) runs on this report.
 * *timer_carried is 1 when the drive committed a state change into a
 * state that has timer(): the pin's FindEventHandler re-arms the carried
 * timer there (CheckAndResetTimer), and the host arms it from this flag
 * with the interval the timer row keeps. *listens is the session's active
 * listen count after the drive: llListen registrations, zeroed by the
 * state change's release and by the reset's (OnStateChange and
 * OnScriptReset), and re-armed by the new state's own registrations.
 *
 * `bridge` is the region's URL module for this session's four URL calls
 * (P4.F3.9, Q373), or null for the missing module: the calls then answer
 * the pin's no-module returns (LSLSystemAPI.cs 15393-15422). The struct is
 * copied into the session; `user` and every entry run on the script thread
 * inside one call, and the owner keeps `user` alive until the session is
 * closed. `url_dropped` receives how many http_request posts this call
 * dropped at the queue's depth; the caller reports them and passes the
 * counter back drained.
 */
FerroanRegion *ferroan_executor_region_open(const uint8_t *source, size_t len, int32_t change,
                                            int32_t start_parameter, int post_on_rez, int run,
                                            float sim_fps, float time_dilation,
                                            uint8_t *says, size_t says_cap, size_t *says_len,
                                            int *truncated, int *trunc_says, int *trunc_bytes,
                                            size_t *trunc_observed, int *queued_state_entry,
                                            int *queued_changed, int *queued_on_rez,
                                            int *ran_state_entry, int *ran_changed,
                                            int *ran_on_rez, float *sleep, int *finished,
                                            int *killed, int *min_delay_ms, int *start_count,
                                            int *start_events, int *start_floors,
                                            int *state_changed, int *timer_requested,
                                            double *timer_seconds, int *ran_count,
                                            int *ran_kinds, int *compile_refused,
                                            int *lane_parked, int *reset,
                                            int *timer_carried, int *listens,
                                            char *err, size_t err_cap,
                                            const FerroanUrlBridge *bridge,
                                            uint64_t *url_dropped);

/*
 * One fresh region start of an LSL script that carries an imported state
 * (P4.13a, Q247). Everything the entry does is ferroan_executor_region_open's
 * — the compile, the image, the drive and its readouts, the bridge and the
 * say record — except what happens between loadDefaultState and the drive,
 * and what the start posts.
 *
 * The document was read on the Rust side; the globals it places arrive as
 * the blob ferroan_executor_run_snapshot_script parses, `state` is the state
 * index the script's own name table resolved the document's state name to,
 * and `running` is the document's Running flag. The grant the document's
 * `<Permissions>` case left the reader holding arrives as `granter` — the
 * key's canonical text, present and at most FERROAN_PERMS_KEY_BYTES — and
 * `perms_mask` (P4.13d, Q250): the entry takes both onto the session's
 * record before the drive, where `llGetPermissions` and
 * `llGetPermissionsKey` read them and `llTakeControls` checks the mask
 * (LSLSystemAPI.cs 3406-3442). A fresh start — ferroan_executor_region_open
 * — keeps the zero key and 0 the pin's item holds before any grant. The
 * entry parses the blob, places its globals, and moves the script into the
 * imported state with the engine's importState: both state registers move
 * together, the handler set follows the state, and nothing is left pending,
 * so the import posts no state_entry — *queued_state_entry is always 0. The
 * region-start changed posts only when `running` is set and the imported
 * state handles changed, so *queued_changed is that conjunction, and `run
 * == 0` or `running == 0` leaves the script unrun with its session kept, as
 * region_open's `run == 0` does for a parcel-paused start.
 *
 * *current_state is the engine's state register after the drive, *imported
 * is 0 when the engine refused the import — the host-bug net, the index
 * having come from the same name table the plan resolved it against — and
 * *parse_fault reports how the blob parse failed: 1 malformed, 2 the
 * element budget crossed with *parse_observed the charge it would have
 * taken, 3 the depth bound crossed with *parse_observed the depth it nested
 * to. The Rust side maps 2 and 3 to its own limit readouts, and every parse
 * failure to the fresh default start the pin's reader answers a failed read
 * with (XMRInstCtor.cs 376-440).
 *
 * The minimum event delay observations (P4.10) are ferroan_executor_region_open's:
 * *min_delay_ms is the floor the script's `llMinEventDelay` calls left on
 * the session, in milliseconds; *start_count arrives as the length of the
 * *start_events and *start_floors arrays and leaves as how many of the
 * drive's handler starts were written into it; *state_changed is 1 when a
 * handler this drive committed a state change. A start that ran nothing —
 * `run == 0` or the document's Running flag clear — leaves them at their
 * zeros, as region_open's paused start does.
 *
 * The reset and state-change observations (Q245, P4.11) are
 * ferroan_executor_region_open's as well: *reset, *timer_carried and
 * *listens, read off the record of the drive the import runs.
 *
 * The blob's caps are FERROAN_EXECUTOR_SNAPSHOT_BYTES at the byte bound, as
 * in ferroan_executor_run_snapshot_script; the source is not read when len
 * is above FERROAN_EXECUTOR_CHUNK_BYTES. Every other output, the say record,
 * the bridge and the dropped-post counter behave exactly as they do in
 * ferroan_executor_region_open.
 */
FerroanRegion *ferroan_executor_region_open_document(const uint8_t *source, size_t len,
                                                     const uint8_t *blob, size_t blob_len,
                                                     int state, int running,
                                                     const char *granter, size_t granter_len,
                                                     int32_t perms_mask, int32_t change,
                                                     int run, float sim_fps, float time_dilation,
                                                     uint8_t *says, size_t says_cap,
                                                     size_t *says_len, int *truncated,
                                                     int *trunc_says, int *trunc_bytes,
                                                     size_t *trunc_observed,
                                                     int *queued_state_entry, int *queued_changed,
                                                     int *ran_state_entry, int *ran_changed,
                                                     float *sleep, int *finished, int *killed,
                                                     int *min_delay_ms, int *start_count,
                                                     int *start_events, int *start_floors,
                                                     int *state_changed,
                                                     int *timer_requested, double *timer_seconds,
                                                     int *ran_count, int *ran_kinds,
                                                     int *compile_refused, int *lane_parked,
                                                     int *reset, int *timer_carried,
                                                     int *listens,
                                                     int *current_state, int *imported,
                                                     int *parse_fault, size_t *parse_observed,
                                                     char *err, size_t err_cap,
                                                     const FerroanUrlBridge *bridge,
                                                     uint64_t *url_dropped);

/*
 * One more drive of a kept region start: clears the sleep the scheduler
 * served, resumes any handler in flight, commits a pending state change, runs
 * the pending state bits and the posted changed, and delivers the posted head
 * event when the session reaches its delivery point. The head is the front of
 * the session's posted queue: head_kind is FERROAN_HEAD_NONE, _TIMER,
 * _LISTEN, _REMOTE_DATA, _DATASERVER, _OBJECT_EVENT, _CHANGED, _CONTROL
 * (Q432d), _EMAIL (Q273a), _LINK_MESSAGE (Q243) or _OBJECT_REZ (Q450c); a
 * listen head carries its
 * four arguments (head_channel, the name bytes, the 16-byte key, the message
 * bytes), each pointer valid for the call and its length at most
 * FERROAN_EXECUTOR_POST_NAME_BYTES / FERROAN_EXECUTOR_POST_MESSAGE_BYTES. A
 * remote-data head carries the event's arguments but the sender, which every
 * kind posts empty (head_rd_type, the channel bytes, the message-id bytes,
 * head_rd_idata, the sdata bytes), each pointer valid for the call and its
 * length at most FERROAN_EXECUTOR_POST_KEY_BYTES for the two keys and
 * FERROAN_EXECUTOR_POST_DATA_BYTES for the sdata. A dataserver head (Q375)
 * carries the query key's 16 bytes (head_ds_key) and the answer's text
 * (head_ds_data), the pointer valid for the call and its length at most
 * FERROAN_EXECUTOR_POST_DATASERVER_BYTES. An object-event head carries the
 * engine's event index in head_event (3 to 11), the integer argument the
 * handler reads in head_count and the vector argument in head_pos_x/y/z
 * (Q272); the detect records stay on the Rust side, where the session's
 * posted queue holds them. A changed head carries the part's changed mask
 * (head_change); a control head carries the agent's key (head_ctrl_agent,
 * the 16 bytes, valid for the call) and the two flag words the pin's
 * SendControlsToScripts posts (head_ctrl_held, head_ctrl_change,
 * ScenePresence.cs 6679-6740 at Pin10); a control head whose agent is null
 * is refused — the agent's length is the type, not a parameter. An email
 * head (Q273a) carries the mail's four texts as one packed buffer,
 * head_email of head_email_len bytes: four [u32 little-endian length]
 * [bytes] runs in the event's own order — time, sender, subject, message —
 * the same shape the lane's request wire uses, so the pusher unpacks one
 * buffer instead of taking four more pointers. The four texts together are
 * at most FERROAN_EXECUTOR_EMAIL_POST_BYTES; the packed buffer is that plus
 * twenty bytes for the four lengths and the trailing integer, and the call
 * refuses a buffer longer than that. A link-message head carries the four
 * the pin's call builds (head_lm_sender, head_lm_num, the str bytes, the
 * 16-byte key), each pointer valid for the call and its text length at most
 * FERROAN_EXECUTOR_POST_LINK_TEXT_BYTES (Q243). An object_rez head (Q450c)
 * carries the rezzed root's key in head_oz_key, the 16 bytes valid for the
 * call, and nothing else: a head of that kind whose key is null is refused, as
 * a control head's agent is, and every other kind passes null and the call
 * ignores it.
 * *head_outcome reports what the drive
 * did with the head (the codes above). The other outputs have the shape of
 * ferroan_executor_region_open's, including the minimum event delay
 * observations and the reset and state-change observations (Q245):
 * *reset, *timer_carried and *listens. Returns 0 when the drive ran,
 * 1 on a fault or an engine refusal (text in err), 2 when the record does
 * not fit says_cap, and 3 when the script was killed by an unhandled error
 * (Q336); err then carries the engine's message. `url_dropped` receives
 * this drive's dropped http_request posts, as region_open's.
 */
int ferroan_executor_region_continue(FerroanRegion *region, float sim_fps, float time_dilation,
                                     int head_kind, int32_t head_channel,
                                     const uint8_t *head_name, size_t head_name_len,
                                     const uint8_t *head_key, const uint8_t *head_message,
                                     size_t head_message_len,
                                     int32_t head_rd_type,
                                     const uint8_t *head_rd_channel,
                                     size_t head_rd_channel_len,
                                     const uint8_t *head_rd_message,
                                     size_t head_rd_message_len,
                                     int32_t head_rd_idata,
                                     const uint8_t *head_rd_sdata,
                                     size_t head_rd_sdata_len,
                                     int head_event, int32_t head_count,
                                     float head_pos_x, float head_pos_y, float head_pos_z,
                                     const uint8_t *head_ds_key,
                                     const uint8_t *head_ds_data,
                                     size_t head_ds_data_len,
                                     int32_t head_change,
                                     const uint8_t *head_ctrl_agent,
                                     int32_t head_ctrl_held,
                                     int32_t head_ctrl_change,
                                     const uint8_t *head_email, size_t head_email_len,
                                     int32_t head_lm_sender, int32_t head_lm_num,
                                     const uint8_t *head_lm_text,
                                     size_t head_lm_text_len,
                                     const uint8_t *head_lm_key,
                                     const uint8_t *head_oz_key,
                                     uint8_t *says, size_t says_cap, size_t *says_len,
                                     int *truncated, int *trunc_says, int *trunc_bytes,
                                     size_t *trunc_observed, int *queued_state_entry,
                                     int *queued_changed, int *queued_on_rez,
                                     int *ran_state_entry, int *ran_changed,
                                     int *ran_on_rez, float *sleep, int *finished,
                                     int *min_delay_ms, int *start_count,
                                     int *start_events, int *start_floors,
                                     int *state_changed, int *head_outcome,
                                     int *timer_requested, double *timer_seconds,
                                     int *ran_count, int *ran_kinds,
                                     int *lane_parked, int *reset,
                                     int *timer_carried, int *listens,
                                     char *err, size_t err_cap,
                                     uint64_t *url_dropped);

/*
 * One posted event of a kept region start (P4.10): the scheduler hands the
 * event the pin's scheduler would have delivered, and this drive runs its
 * handler. `kind` is FERROAN_RAN_TOUCH_START (the argument is the detected
 * count the pin posts, 1) or FERROAN_RAN_CHANGED (the argument is the
 * changed mask); any other kind is refused. The scheduler resolved the
 * handler before it posted (`ferroan_executor_region_handles`, the pin's
 * FindEventHandler drop), so the drive runs it. The outputs are
 * ferroan_executor_region_continue's without the head's: the says are this
 * drive's, including the minimum event delay observations, the ran codes,
 * the timer request and the lane park. sim_fps and time_dilation are what
 * GetRegionFPS and GetRegionTimeDilation return inside the run. A state
 * change inside the handler takes the posted event with it, as the pin's
 * OnStateChange clears the queue. The sleep is not cleared here: the
 * scheduler delivers only to a session it holds idle, and a sleep this
 * drive finds parks the script again instead of silently resuming it.
 * The reset and state-change observations (Q245) are here as well:
 * *reset, *timer_carried and *listens, as region_open's.
 * Returns 0 when the drive ran, 1 on a fault, a refusal or an unknown kind
 * (text in err), 2 when the record does not fit says_cap, and 3 when the
 * script was killed by an unhandled error (Q336); err then carries the
 * engine's message.
 */
int ferroan_executor_region_post(FerroanRegion *region, int32_t kind, int32_t arg,
                                 float sim_fps, float time_dilation,
                                 uint8_t *says, size_t says_cap, size_t *says_len,
                                 int *truncated, int *trunc_says, int *trunc_bytes,
                                 size_t *trunc_observed, int *queued_state_entry,
                                 int *queued_changed, int *queued_on_rez,
                                 int *ran_state_entry, int *ran_changed,
                                 int *ran_on_rez, float *sleep, int *finished,
                                 int *min_delay_ms, int *start_count,
                                 int *start_events, int *start_floors,
                                 int *state_changed, int *timer_requested,
                                 double *timer_seconds, int *ran_count,
                                 int *ran_kinds, int *lane_parked,
                                 int *reset, int *timer_carried, int *listens,
                                 char *err, size_t err_cap,
                                 uint64_t *url_dropped);

/*
 * Whether the session's current state handles `kind` (P4.10): 1 yes, 0 no,
 * -1 on a null handle or a kind the post entry does not carry. The pin's
 * delivery loop looks the handler up before it queues or holds an event
 * (`PostEvent`'s FindEventHandler, `PhloxExecutionScheduler.cs` 1810 at
 * Pin10 `7dbaf74dd6`), and an event with no handler is dropped, not queued.
 */
int ferroan_executor_region_handles(FerroanRegion *region, int32_t kind);

/* Frees the kept region start. A null pointer does nothing. */
void ferroan_executor_region_close(FerroanRegion *region);

/*
 * The current state's handler mask of a kept region start (Q272): the bits
 * of `Script::getEventHandlers`, the events the script's current state has
 * handlers for. The scheduler reads it between drives to answer the pin's
 * `HandlesTouch` (`PhloxExecutionScheduler.cs` 1630-1631) for a touch post:
 * whether to arm the touch() repeat, and whether a grab update folds onto
 * the repeat already waiting. The script thread is the caller, as it is of
 * every region entry; a null pointer answers 0.
 */
uint64_t ferroan_executor_region_event_handlers(const FerroanRegion *region);

/*
 * Whether a kept region start has a handler in flight (Q494): 1 when the
 * engine holds a handler active — a sleep's park, a slice's preemption, a
 * lane call — and 0 when the next drive reaches its delivery point. The
 * scheduler reads it between drives so the detect-array publication keys
 * off the drive it is about to run: a resume drive delivers no head, and
 * the pin's `RunningEvent` (`RuntimeState.cs` 468) still carries the parked
 * event's records across the park. The script thread is the caller, as it
 * is of every region entry; a null pointer answers 0.
 */
int ferroan_executor_region_handler_active(const FerroanRegion *region);

/*
 * Test-only injection seam (Q630a): writes `seconds` as the kept region
 * start's engine sleep without marking it as a sleep the host glue wrote
 * — the shape the engine's slowness punishment has at `getSleep()`. Under
 * the drive's work clock nothing natural produces an unmarked sleep
 * (`docs/found/Q630a.md`), so this is the only surface that can feed the
 * drive's discrimination a sleep it must drop: a test sets it between
 * drives, and the next drive that does not clear the sleep first (the
 * posted-event entry) meets it at the top of its first slice and must
 * drop it there, never reporting or serving it as the script's own park.
 * Production never calls this entry. The script thread is the caller, as
 * it is of every region entry, and the call runs between drives — the
 * thread's command loop runs only between execute calls, and the entry
 * refuses while one of the session's own drives is in flight. Returns 0
 * when the sleep stands, 1 on a refusal (text in err): a null handle, a
 * duration that is not finite and positive, a session that holds no
 * script, or a session inside an execute call. A refusal changes nothing.
 *
 * The duration carries no upper bound and owes none. This is not outside
 * input under AGENTS.md section 6: production never calls the entry, its
 * write is one float into a field the engine already owns and installs
 * nothing for between drives (`Script.cpp` 319-324), the figure is copied
 * and retained nowhere, and the drive drops an unmarked sleep at both
 * places it reads one, so no path serves it or charges memory for it. A
 * production caller would owe its own bound and its own limit id; the
 * reasoning is recorded in `docs/limits/script.region-start-slices.md`.
 */
int ferroan_executor_region_inject_unmarked_sleep(FerroanRegion *region, float seconds,
                                                  char *err, size_t err_cap);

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

/* Longest count of named OSSL verdicts the shim takes, in entries, and the
 * longest a verdict's name is, in bytes. Keep these equal to
 * OSSL_NAMED_MAX and OSSL_NAMED_NAME_BYTES in src/executor.rs. */
#define FERROAN_EXECUTOR_OSSL_NAMED_MAX 8
#define FERROAN_EXECUTOR_OSSL_NAME_BYTES 64

/*
 * One named OSSL verdict (Q345): the name the patched compiler imports a call
 * of from, and the gate's denial text for it. A name the gate allows is not in
 * the table at all; an entry whose denial is null or empty is allowed too, and
 * the shim skips it. The bytes are copied.
 */
typedef struct FerroanOsslNamedVerdict {
    const char *name;
    size_t name_len;
    const char *denial;
    size_t denial_len;
} FerroanOsslNamedVerdict;

/*
 * Installs the named verdicts for every script the calling thread runs from
 * now on, replacing whatever was there (Q345). A gated body in the shim asks
 * for its own name through `ossl_named_stop` and, when the table carries it
 * with a denial, kills the script with exactly that text, as the pin's gate
 * throws a VMException the tick catch stops the script on (OsslGate.cs
 * 121-128). `count` 0 clears the table. Returns 0 on success, 1 when count is
 * negative or above FERROAN_EXECUTOR_OSSL_NAMED_MAX, 2 when a name is longer
 * than FERROAN_EXECUTOR_OSSL_NAME_BYTES, a denial longer than
 * FERROAN_EXECUTOR_OSSL_DENIAL_BYTES, or either pointer null with its length
 * above 0, and 3 when two entries carry one name; every refusal changes
 * nothing.
 */
int ferroan_executor_set_ossl_named_verdicts(const FerroanOsslNamedVerdict *entries, int count);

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
 * The process-wide limit reporter for the native bounds inside the shim.
 * The shim calls it on the thread that runs a script when such a bound
 * refuses; `configured` is the bound and `observed` the value that crossed
 * it. Null until set; setting it again replaces the pointer. Set it before
 * the first call that runs a script: a refusal before that is not reported.
 * The reporter must be thread-safe and must not call back into the shim.
 */
typedef void (*FerroanLimitReport)(uint64_t configured, uint64_t observed);
void ferroan_executor_set_limit_report(FerroanLimitReport report);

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
