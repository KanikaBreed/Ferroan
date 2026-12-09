// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later
//
// C++ shim over Linden's Executor. This is the D13 exception in D123.
// It is GPL-3.0-or-later and links the MIT engine. It does not go back
// into that tree. The Rust crate calls only the functions in
// ferroan_executor.h.

#define LUA_USE_LONGJMP 1
#ifndef FERROAN_SLUA_CPP_LINKAGE
#define LUA_API extern "C"
#define LUACODE_API extern "C"
#endif

#include "ferroan_executor.h"

#include "lua.h"
#include "lualib.h"
#include "llsl.h"
// LSLCompiler.cpp defines luau_lsl_compile_asset with C++ linkage. That file
// does not include luacode.h, so the library's LUACODE_API does not apply.
// Hide the header's extern "C" declaration and declare the C++ symbol.
#define luau_lsl_compile_asset luau_lsl_compile_asset_c_decl
#include "luacode.h"
#undef luau_lsl_compile_asset
extern char *luau_lsl_compile_asset(const char *source, size_t size, uint32_t api_version, size_t *outsize,
                                    bool *is_error);

#include "Luau/BytecodeHeader.h"
#include "Luau/Compiler.h"
#include "Luau/Executor.h"
#include "Luau/LSLBuiltins.h"
#include "Luau/Script.h"

#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <exception>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

using Luau::Executor::HandlerRunStatus;
using Luau::Executor::HostCallbacks;
using Luau::Executor::IEnvironment;
using Luau::Executor::IImage;
using Luau::Executor::ImageConfig;
using Luau::Executor::InterruptInstallPolicy;
using Luau::Executor::Provisioner;
using Luau::Executor::RunResult;
using Luau::Executor::RunWindow;
using Luau::Executor::Script;
using Luau::Executor::ScriptConfig;
using Luau::Executor::kDefaultMemoryLimit;

namespace {

struct State {
    // Destroy the environment before the provisioner. Member order is the
    // reverse of destruction, so the environment is declared last.
    std::shared_ptr<Provisioner<Script>> provisioner;
    std::shared_ptr<IEnvironment> environment;
    bool used = false;
};

struct FreeBuf {
    char *bytes = nullptr;
    ~FreeBuf() { std::free(bytes); }
};

void write_err(char *err, size_t cap, const char *msg, size_t len) {
    if (err == nullptr || cap == 0) {
        return;
    }
    size_t n = 0;
    if (msg != nullptr) {
        while (n + 1 < cap && n < len && msg[n] != '\0') {
            err[n] = msg[n];
            n += 1;
        }
    }
    err[n] = '\0';
}

void write_cstr(char *err, size_t cap, const char *msg) {
    size_t len = 0;
    if (msg != nullptr) {
        while (msg[len] != '\0' && len < 4096) {
            len += 1;
        }
    }
    write_err(err, cap, msg, len);
}

// Defined with the memory host functions. Ordinary eval, the memory image and
// the default-script run all install it, so `ll.GetMemoryLimit` is the default
// on a base state and on a running script.
void populate_memory(IEnvironment &, lua_State *);

} // namespace

extern "C" FerroanExecutor *ferroan_executor_open(void) {
    try {
        // Default becomes Threaded when that flag is on, and Threaded starts
        // a library thread. D6 leaves the engine on the script thread, so
        // this open uses Resident. Park and wake run on the script thread.
        // The same memory bindings the instantiated scripts use. GetMemoryLimit
        // does not need a script. Used and free still read an instantiated one.
        HostCallbacks callbacks;
        callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
        callbacks.populateEnvironment = populate_memory;
        auto provisioner = std::make_shared<Provisioner<Script>>(callbacks);
        auto environment = provisioner->createEnvironment(false, 0);
        if (!environment || environment->getBaseState() == nullptr) {
            return nullptr;
        }
        auto state = std::make_unique<State>();
        state->provisioner = std::move(provisioner);
        state->environment = std::move(environment);
        return reinterpret_cast<FerroanExecutor *>(state.release());
    } catch (const std::exception &) {
        return nullptr;
    } catch (...) {
        return nullptr;
    }
}

extern "C" void ferroan_executor_close(FerroanExecutor *vm) {
    delete reinterpret_cast<State *>(vm);
}

extern "C" int ferroan_executor_eval(FerroanExecutor *vm, const uint8_t *chunk, size_t len,
                                     int32_t *result, char *err, size_t err_cap) {
    if (vm == nullptr || result == nullptr) {
        write_cstr(err, err_cap, "missing executor");
        return 1;
    }
    if (chunk == nullptr && len != 0) {
        write_cstr(err, err_cap, "missing chunk");
        return 1;
    }
    if (len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        write_cstr(err, err_cap, "chunk exceeds the byte cap");
        return 1;
    }
    State *state = reinterpret_cast<State *>(vm);
    if (state->environment == nullptr || state->environment->getBaseState() == nullptr) {
        write_cstr(err, err_cap, "missing environment");
        return 1;
    }
    if (state->used) {
        write_cstr(err, err_cap, "the environment already ran its one chunk");
        return 1;
    }
    state->used = true;

    try {
        const char *source = reinterpret_cast<const char *>(chunk);
        if (source == nullptr) {
            source = "";
        }
        size_t bytecode_size = 0;
        FreeBuf bytecode;
        bytecode.bytes = luau_compile(source, len, nullptr, &bytecode_size);
        if (bytecode.bytes == nullptr || bytecode_size == 0) {
            write_cstr(err, err_cap, "compile failed");
            return 1;
        }
        if (static_cast<unsigned char>(bytecode.bytes[0]) == 0) {
            write_err(err, err_cap, bytecode.bytes + 1, bytecode_size - 1);
            return 1;
        }

        lua_State *L = state->environment->getBaseState();
        lua_settop(L, 0);
        int loaded = luau_load(L, "chunk", bytecode.bytes, bytecode_size, 0);
        if (loaded != 0) {
            const char *msg = lua_tolstring(L, -1, nullptr);
            write_cstr(err, err_cap, msg != nullptr ? msg : "load failed");
            lua_settop(L, 0);
            return 1;
        }
        int ran = lua_pcall(L, 0, 1, 0);
        if (ran != 0) {
            const char *msg = lua_tolstring(L, -1, nullptr);
            write_cstr(err, err_cap, msg != nullptr ? msg : "chunk failed");
            lua_settop(L, 0);
            return 1;
        }
        // `lua_tointegerx` accepts a numeric string and truncates a fraction
        // (`lapi.cpp` 468–485). The chunk result has to be an integral number
        // that fits in int32 before that conversion.
        int type = lua_type(L, -1);
        if (type != LUA_TNUMBER && type != LUA_TINTEGER) {
            lua_settop(L, 0);
            write_cstr(err, err_cap, "chunk did not return an integer");
            return 1;
        }
        int is_integer = 0;
        int64_t wide = 0;
        if (type == LUA_TINTEGER) {
            wide = lua_tointeger64(L, -1, &is_integer);
        } else {
            int is_number = 0;
            double number = lua_tonumberx(L, -1, &is_number);
            if (is_number != 0 && std::isfinite(number) && std::trunc(number) == number &&
                number >= static_cast<double>(INT32_MIN) &&
                number <= static_cast<double>(INT32_MAX)) {
                is_integer = 1;
                wide = static_cast<int64_t>(number);
            }
        }
        lua_settop(L, 0);
        if (is_integer == 0 || wide < static_cast<int64_t>(INT32_MIN) ||
            wide > static_cast<int64_t>(INT32_MAX)) {
            write_cstr(err, err_cap, "chunk did not return an integer");
            return 1;
        }
        *result = static_cast<int32_t>(wide);
        return 0;
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "executor failed");
        return 1;
    }
}

namespace {

struct SayRecord {
    bool have = false;
    bool bad = false;
    bool off_thread = false;
    std::thread::id owner;
    int32_t channel = 0;
    std::string message;
    // `World.StatsReporter.LastReportedSimFPS` and `World.TimeDilation` as
    // the script thread last stored them (LSL_Api.cs 7860-7871).
    float sim_fps = 0.0f;
    float time_dilation = 0.0f;
};

int ll_say(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0;
    }
    auto *record = static_cast<SayRecord *>(script->getHostContext());
    if (record == nullptr || record->have || record->bad) {
        return 0;
    }
    if (std::this_thread::get_id() != record->owner) {
        record->off_thread = true;
        record->bad = true;
        return 0;
    }
    int is_integer = 0;
    int channel = lua_tointegerx(L, 1, &is_integer);
    if (is_integer == 0) {
        record->bad = true;
        return 0;
    }
    if (lua_type(L, 2) != LUA_TSTRING) {
        record->bad = true;
        return 0;
    }
    size_t text_len = 0;
    const char *text = lua_tolstring(L, 2, &text_len);
    if (text == nullptr || text_len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        record->bad = true;
        return 0;
    }
    record->channel = static_cast<int32_t>(channel);
    record->message.assign(text, text_len);
    record->have = true;
    return 0;
}

// `llGetRegionFPS` and `llGetRegionTimeDilation` return `LSL_Float`, the
// float the region stored widened to double. `luaSL_pushfloat` narrows to
// float before the push (llsl.h 111), so the stored value is pushed exactly.
// A run off the owning thread reads nothing and returns 0.
float region_value(lua_State *L, bool fps) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0.0f;
    }
    auto *record = static_cast<SayRecord *>(script->getHostContext());
    if (record == nullptr || std::this_thread::get_id() != record->owner) {
        return 0.0f;
    }
    return fps ? record->sim_fps : record->time_dilation;
}

int ll_get_region_fps(lua_State *L) {
    luaSL_pushfloat(L, region_value(L, true));
    return 1;
}

int ll_get_region_time_dilation(lua_State *L) {
    luaSL_pushfloat(L, region_value(L, false));
    return 1;
}

void register_say(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_say, "Say");
        lua_rawsetfield(L, -2, "Say");
        lua_pushcfunction(L, ll_get_region_fps, "GetRegionFPS");
        lua_rawsetfield(L, -2, "GetRegionFPS");
        lua_pushcfunction(L, ll_get_region_time_dilation, "GetRegionTimeDilation");
        lua_rawsetfield(L, -2, "GetRegionTimeDilation");
    }
    lua_pop(L, 1);
}

// A script run here sees the memory functions too, so LSL `llGetMemoryLimit`
// and SLua `ll.GetMemoryLimit` work beside `Say`, `GetRegionFPS` and
// `GetRegionTimeDilation`.
void populate_say(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    register_say(L, "ll");
    register_say(L, "llcompat");
}

// Both builtin tables are process-global and their loaders are not
// thread-safe. Tailslide's loader marks itself loaded before it fills the
// symbol table (Tailslide/tailslide/builtins.cc 265-285), so a second script
// thread could compile LSL against a half-filled table. The first LSL compile
// loads it (LSLCompiler.cpp 2312-2318), so one compile runs inside the once.
void init_builtins() {
    static std::once_flag once;
    std::call_once(once, [] {
        luauSL_init_global_builtins(nullptr);
        static const char warm[] = "default{state_entry(){}}";
        size_t warm_len = 0;
        bool warm_error = false;
        FreeBuf warm_asset;
        warm_asset.bytes = luau_lsl_compile_asset(warm, sizeof(warm) - 1, 0, &warm_len, &warm_error);
    });
}

int run_compiled(const char *asset, size_t asset_len, bool is_lsl, float sim_fps, float time_dilation,
                 int32_t *channel, uint8_t *message, size_t message_cap, size_t *message_len, char *err,
                 size_t err_cap) {
    Luau::BytecodeHeader header;
    size_t bytecode_start = 0;
    if (!Luau::readBytecodeHeader(asset, asset_len, header, bytecode_start)) {
        write_cstr(err, err_cap, "asset header did not parse");
        return 1;
    }
    if (header.isLSL != is_lsl || header.apiVersion != 0) {
        write_cstr(err, err_cap, "asset header does not match the environment");
        return 1;
    }

    SayRecord record;
    record.owner = std::this_thread::get_id();
    record.sim_fps = sim_fps;
    record.time_dilation = time_dilation;
    HostCallbacks callbacks;
    callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
    callbacks.populateEnvironment = populate_say;
    auto provisioner = std::make_shared<Provisioner<Script>>(callbacks);
    auto environment = provisioner->createEnvironment(is_lsl, 0);
    if (!environment || environment->getBaseState() == nullptr) {
        write_cstr(err, err_cap, "script environment did not open");
        return 1;
    }

    ImageConfig image_config;
    image_config.asset = asset;
    image_config.assetSize = asset_len;
    image_config.name = "default";
    auto image = provisioner->buildImage(std::move(environment), image_config);
    if (!image || !image->isValid()) {
        const char *why = image ? image->getError().c_str() : "script image did not build";
        if (why == nullptr || why[0] == '\0') {
            why = "script image did not build";
        }
        write_cstr(err, err_cap, why);
        return 1;
    }

    ScriptConfig script_config;
    script_config.hostContext = &record;
    auto script = provisioner->instantiateScript(image, script_config);
    if (!script || !script->loadDefaultState()) {
        write_cstr(err, err_cap, "default state did not load");
        return 1;
    }

    // The staged main is resumed first. LSL's main only registers handlers, so
    // an Ok return still leaves state_entry pending. The harness in
    // CLI/src/Harness.cpp drives that the same way: finish the handler in
    // flight, then call state_entry. The eight-slice cap below and the
    // refusal text are Ferroan's own bound, not the engine's: the harness's
    // resume loop is open-ended (for (;;) at CLI/src/Harness.cpp:98).
    RunResult result;
    for (int slice = 0; slice < 8; slice += 1) {
        int event = Luau::LSLEvent::None;
        if (!script->isHandlerActive()) {
            const bool entry_pending =
                (script->getCurrentEvents() & Luau::LSLEventBit::StateEntry) != 0;
            const bool entry_handled =
                (script->getEventHandlers() & Luau::LSLEventBit::StateEntry) != 0;
            if (entry_pending && entry_handled) {
                event = Luau::LSLEvent::StateEntry;
            } else {
                break;
            }
        }
        RunWindow window(*script, 1.0);
        if (event != Luau::LSLEvent::None) {
            result = script->callEventHandler(event, nullptr);
        } else {
            result = script->resumeEventHandler();
        }
        if (result.status != HandlerRunStatus::Preempted && result.status != HandlerRunStatus::Ok) {
            break;
        }
        if (result.status == HandlerRunStatus::Ok && event == Luau::LSLEvent::StateEntry) {
            break;
        }
    }

    if (result.status == HandlerRunStatus::Fault) {
        const char *fault = script->getFaultString().c_str();
        if (fault == nullptr || fault[0] == '\0') {
            fault = "script faulted";
        }
        write_cstr(err, err_cap, fault);
        return 1;
    }
    if (result.status != HandlerRunStatus::Ok) {
        write_cstr(err, err_cap, "state_entry did not finish");
        return 1;
    }
    if (record.off_thread) {
        write_cstr(err, err_cap, "say ran off the calling thread");
        return 1;
    }
    if (record.bad || !record.have) {
        write_cstr(err, err_cap, "state_entry did not say");
        return 1;
    }
    if (message_len == nullptr || channel == nullptr) {
        write_cstr(err, err_cap, "missing say record");
        return 1;
    }
    *channel = record.channel;
    *message_len = record.message.size();
    if (message == nullptr || record.message.size() > message_cap) {
        write_cstr(err, err_cap, "say record exceeds the buffer");
        return 2;
    }
    if (!record.message.empty()) {
        std::memcpy(message, record.message.data(), record.message.size());
    }
    return 0;
}

namespace {

// One dataserver event a lane call's body posted: the query key, then the
// answer text (LSLBuiltins.h 83 and builtins.txt 1639: event dataserver(
// key queryid, string data )). The session record queues these in answer
// order; see the `lane_events` field below.
struct LaneEventData {
    std::vector<uint8_t> key;
    std::vector<uint8_t> data;
};

// The says one drive of a region-start session produced: the drive's
// outbox. The caller takes it after every drive and routes each say once,
// so the outbox is emptied at the start of the next drive. It stops at the
// caps; the run itself is not refused, and `truncated` tells the caller the
// outbox is not the drive's whole set. `trunc_says` and `trunc_bytes` name
// the cap that stopped it, and `trunc_observed` is the observed quantity in
// that cap's unit: the say count that did not fit, or the message bytes
// that did not. The packed form is [int32 channel][uint32 length][bytes],
// little endian, one record per say.
struct StartRecord {
    bool bad = false;
    bool off_thread = false;
    bool truncated = false;
    bool trunc_says = false;
    bool trunc_bytes = false;
    size_t trunc_observed = 0;
    std::thread::id owner;
    // `World.StatsReporter.LastReportedSimFPS` and `World.TimeDilation` as
    // the script thread last stored them, the same pair the default-script
    // run installs.
    float sim_fps = 0.0f;
    float time_dilation = 0.0f;
    int count = 0;
    size_t bytes = 0;
    std::vector<uint8_t> packed;

    // The service-call lane (P4.21). A lane host function records its request
    // here and parks the script at its own yield point; the scheduler takes
    // the request, runs the call on the lane and stores the answer, and the
    // next drive resumes the function with it. See the lane section below.
    // These fields outlive a single drive: the park happens in one drive and
    // the answer in a later one.
    bool lane_parked = false;       // a lane call parked the script; no answer stored yet
    bool lane_request = false;      // a defer request awaits the scheduler (cleared by the take)
    std::string lane_function;      // the LSL function name of the deferred call
    std::vector<uint8_t> lane_args; // the packed arguments (the wire format below)
    bool lane_error = false;        // the host function refused the call (an argument it cannot read)
    bool lane_answered = false;     // the scheduler stored the answer; the continuation reads it
    uint8_t lane_value_kind = 0;    // LANE_VALUE_NONE / LANE_VALUE_STRING / LANE_VALUE_KEY
    std::vector<uint8_t> lane_value;
    // The sleep the answer carries is the scheduler's own (the pin's return
    // Delay parks the script on its sleep heap, ProcessSyscallReturns
    // 3068-3077); the record does not hold it, the lane schedules with it.
    // The dataserver events the call bodies posted, in answer order
    // (P4.21). The pin queues every event its script posts to the script's
    // own event queue (PostDataserverEvent → PostDataserverToPrim →
    // PostScriptEvent, LSLSystemAPI.cs 19538-19547, PhloxEngine.cs
    // 2137-2163) and delivers them when the script runs; one slot per
    // session would lose the first event when the handler parks on a second
    // lane call before the first dispatches. The queue holds
    // FERROAN_EXECUTOR_LANE_EVENTS, the pin's event-queue count; an event
    // arriving past the cap is dropped and counted for the scheduler's
    // report.
    //
    // The count alone does not bound what the queue retains: 64 events with
    // two pieces each at FERROAN_EXECUTOR_LANE_ANSWER_BYTES are 16 MiB for one
    // session, so `lane_event_bytes` carries the sum of every queued event's
    // key and data lengths and `ferroan_executor_lane_answer` refuses to grow
    // it past FERROAN_EXECUTOR_LANE_EVENT_BYTES. It is maintained exactly —
    // added when an event is queued, given back when one is popped — so it
    // cannot drift from the queue, and it falls as events dispatch.
    std::vector<LaneEventData> lane_events;
    size_t lane_event_bytes = 0;

    // Give the queue's front event back: pop it and subtract its bytes. Both
    // dispatch paths go through here so the total and the queue cannot part
    // company. The subtraction is exact, so it cannot underflow.
    void lane_event_pop_front() {
        if (lane_events.empty()) {
            return;
        }
        const LaneEventData &event = lane_events.front();
        lane_event_bytes -= event.key.size() + event.data.size();
        lane_events.erase(lane_events.begin());
    }

    // Empty the outbox for the next drive. The caller took the last one.
    void begin_drive() {
        truncated = false;
        trunc_says = false;
        trunc_bytes = false;
        trunc_observed = 0;
        count = 0;
        bytes = 0;
        packed.clear();
    }
};

void put_i32(uint8_t *out, int32_t value) {
    uint32_t wide = static_cast<uint32_t>(value);
    out[0] = static_cast<uint8_t>(wide & 0xff);
    out[1] = static_cast<uint8_t>((wide >> 8) & 0xff);
    out[2] = static_cast<uint8_t>((wide >> 16) & 0xff);
    out[3] = static_cast<uint8_t>((wide >> 24) & 0xff);
}

void put_u32(uint8_t *out, uint32_t value) { put_i32(out, static_cast<int32_t>(value)); }

// ── The service-call lane's host function (P4.21) ───────────────────────
//
// A host call that can leave the process parks the script: the pin's shim
// defers such calls off the interpreter (SyscallShim.cs Defer 1125-1150), the
// scheduler's lane runs them on its own threads with a deadline and a failure
// value (PhloxExecutionScheduler.cs DeferServiceCall 1122-1129,
// EnsureServiceThread/ServiceLoop/RunServiceCall 1131-1197, the sweep
// ProcessServiceDeadlines 1199-1217), and the answer resumes the script on
// the scheduler thread with a sequence guard and an optional delay
// (m_SyscallReturns 180-184, ProcessSyscallReturns 3033-3078). The long calls
// run on the async lane's drain workers, at most MAX_ASYNC_WORKERS in flight
// (206-209, PerformAsyncCall/EnsureAsyncWorker/DrainAsyncQueue 3480-3514).
//
// The park is a C host function that yields and a continuation the resume
// re-enters, the split the engine's yieldable framework (VM/include/
// lyieldable.h) draws but whose macros need the engine's internal lua_State,
// which this clean C-interface translation unit does not carry. The host
// function records its request in the session record and suspends the script
// with `lua_break` (public: a host call runs at the call's base, so the break
// is allowed); the frame stays on the stack with the closure's continuation
// registered, so the resume (resume_continue, ldo.cpp) re-enters the
// continuation, which pushes the answer the scheduler (lane.rs) stored. The
// lane's queues, workers, deadline, failure value, cap, mode and sequence
// guard are the Rust scheduler's; this file only carries the call across the
// C boundary.

// The argument kinds on the wire the scheduler parses, and the answer kinds
// the continuation pushes.
enum LaneArgKind : uint8_t {
    LANE_ARG_STRING = 0,
    LANE_ARG_KEY = 1,
    LANE_ARG_INT = 2,
};
enum LaneValueKind : uint8_t {
    LANE_VALUE_NONE = 0,
    LANE_VALUE_STRING = 1,
    LANE_VALUE_KEY = 2,
};

// The function name's bound. LSL function names are short identifiers; the
// record holds the name the closure was registered under, never script text.
constexpr size_t kLaneFunctionBytes = 128;

void lane_wire_arg(std::vector<uint8_t> *wire, uint8_t kind, const char *bytes, size_t len) {
    size_t at = wire->size();
    wire->resize(at + 5 + len);
    (*wire)[at] = kind;
    put_u32(wire->data() + at + 1, static_cast<uint32_t>(len));
    if (len > 0 && bytes != nullptr) {
        std::memcpy(wire->data() + at + 5, bytes, len);
    }
}

void lane_wire_arg_int(std::vector<uint8_t> *wire, uint8_t kind, int64_t value) {
    size_t at = wire->size();
    wire->resize(at + 9);
    (*wire)[at] = kind;
    uint64_t wide = static_cast<uint64_t>(value);
    for (int i = 0; i < 8; i += 1) {
        (*wire)[at + 1 + i] = static_cast<uint8_t>((wide >> (8 * i)) & 0xff);
    }
}

// The resume continuation. The VM calls this on the resume (resume_continue
// re-enters the closure's continuation, ldo.cpp 525): the scheduler has
// stored the answer in the record, and the continuation pushes it and returns
// it to the caller, as the pin's ProcessSyscallReturns pushes the posted
// return onto the operand stack (PhloxExecutionScheduler.cs 3055-3066). It
// reads the record on the script thread, the only thread that drives the
// session; the record is the session's own, declared before the script that
// points at it, and lives as long as the session.
//
// SAFETY: `L` is the handler thread the VM resumed; the record it reads is
// the session's, alive for the session's whole life. `status` is the resume
// status the VM passes (resume_continue passes 0); the answer's kind and
// bytes were stored by the scheduler's answer entry, which bounds the copy.
static int ferroan_lane_call_k(lua_State *L, int status) {
    (void)status;
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0;
    }
    auto *record = static_cast<StartRecord *>(script->getHostContext());
    if (record == nullptr || record->bad) {
        return 0;
    }
    if (!record->lane_answered) {
        // The drive resumed a parked call with no answer stored. That is the
        // scheduler's bug; running on without the value would corrupt the
        // script's view of the call, so the script stops with a clear message.
        luaL_error(L, "lane call resumed without an answer");
    }
    record->lane_answered = false;
    switch (record->lane_value_kind) {
    case LANE_VALUE_STRING:
        lua_pushlstring(L, reinterpret_cast<const char *>(record->lane_value.data()),
                        record->lane_value.size());
        break;
    case LANE_VALUE_KEY:
        luaSL_pushuuidlstring(L, reinterpret_cast<const char *>(record->lane_value.data()),
                              record->lane_value.size());
        break;
    default:
        // A void function answers nothing: the pin pushes nothing for a null
        // result (SyscallShim.cs Defer 1136-1143).
        record->lane_value.clear();
        return 0;
    }
    record->lane_value.clear();
    return 1;
}

// One host function serves every deferred lane call. The closure carries the
// LSL function name as its upvalue; the call's arguments are read off the
// stack the declared signature gives them (a host call runs at the call's
// base, so they sit at 1 and beyond). On the first entry the request is
// recorded in the session record and the script is suspended with
// `lua_break`: the frame stays on the stack with this closure's continuation
// (`ferroan_lane_call_k`) registered, so the resume re-enters the continuation
// with the answer the scheduler stored. The lane's queues, workers, deadline,
// failure value, cap, mode and sequence guard are the Rust scheduler's; this
// function only carries the call across the C boundary.
//
// SAFETY: the record is the session's own, declared before the script that
// points at it, and lives as long as the session; the host function and its
// continuation read it on the script thread, the only thread that drives the
// session. The argument bytes are the script's own strings and keys, bounded
// by the engine's memory account before the wire copies them; the wire
// carries each length exactly as stored and the scheduler parses every length
// before it copies. `lua_break` is allowed here because a host call runs at
// the call's base (LOP_CALL does not raise nCcalls for a C function), the same
// basis the engine's own `lsl_change_state` yields on.
static int ferroan_lane_call(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0;
    }
    auto *record = static_cast<StartRecord *>(script->getHostContext());
    if (record == nullptr || record->bad) {
        return 0;
    }
    // The host function runs on the script thread, inside the drive, like
    // every other binding; a call from another thread is the wiring's bug.
    if (std::this_thread::get_id() != record->owner) {
        record->off_thread = true;
        record->bad = true;
        return 0;
    }
    if (record->lane_parked) {
        // A script parks in one call at a time, as the pin's single SyscallSeq
        // does; a second defer before the first is answered is the wiring's
        // bug, not something the script can reach.
        record->lane_error = true;
        return 0;
    }
    size_t fn_len = 0;
    const char *fn = lua_tolstring(L, lua_upvalueindex(1), &fn_len);
    if (fn == nullptr || fn_len == 0 || fn_len > kLaneFunctionBytes) {
        record->lane_error = true;
        return 0;
    }
    // Read the arguments. A host call runs at the call's base, so the call's
    // arguments sit at 1 and beyond.
    //
    // The loop takes whatever arity the stack carries and bounds nothing but
    // each argument's own bytes. That holds because the arity is fixed by the
    // signature the compiler declared: region sessions compile LSL only
    // (`luau_lsl_compile_asset`, :1271), and a declared LSL function's argument
    // count is part of its source, which the engine's memory account charges.
    // A later path that reaches this closure from Luau source would not have
    // that, and repeated references to one string are not charged to the
    // account, so this loop needs a bound on `top` before any such path exists.
    int top = lua_gettop(L);
    std::vector<uint8_t> wire;
    wire.resize(4);
    uint32_t count = 0;
    bool bad = false;
    for (int i = 1; i <= top; i += 1) {
        const uint8_t type = luaSL_lsl_type(L, i);
        if (type == static_cast<uint8_t>(LSLIType::LST_STRING) ||
            type == static_cast<uint8_t>(LSLIType::LST_KEY)) {
            const bool is_key = type == static_cast<uint8_t>(LSLIType::LST_KEY);
            size_t len = 0;
            const char *text = nullptr;
            // The engine's UUID_STR_LENGTH: 36 text characters plus the NUL.
            char key_text[37];
            if (is_key) {
                bool compressed = false;
                text = luaSL_checkuuid(L, i, &compressed);
                if (text != nullptr && compressed) {
                    // A compressed key is stored as 16 raw bytes, big endian,
                    // with 0x00 bytes in it, so strlen cannot bound it. Render
                    // the same 36-character lowercase text the engine's
                    // uuid_bytes_to_str produces, so the wire carries the
                    // representation the script sees (llsl.cpp's format).
                    std::snprintf(key_text, sizeof(key_text),
                        "%02x%02x%02x%02x-%02x%02x-%02x%02x-%02x%02x-%02x%02x%02x%02x%02x%02x",
                        (uint8_t)text[0], (uint8_t)text[1], (uint8_t)text[2],
                        (uint8_t)text[3], (uint8_t)text[4], (uint8_t)text[5],
                        (uint8_t)text[6], (uint8_t)text[7], (uint8_t)text[8],
                        (uint8_t)text[9], (uint8_t)text[10], (uint8_t)text[11],
                        (uint8_t)text[12], (uint8_t)text[13], (uint8_t)text[14],
                        (uint8_t)text[15]);
                    text = key_text;
                    len = 36;
                } else if (text != nullptr) {
                    len = std::strlen(text);
                }
            } else {
                text = lua_tolstring(L, i, &len);
            }
            if (text == nullptr) {
                bad = true;
                break;
            }
            lane_wire_arg(&wire, is_key ? LANE_ARG_KEY : LANE_ARG_STRING, text, len);
        } else if (type == static_cast<uint8_t>(LSLIType::LST_INTEGER)) {
            lane_wire_arg_int(&wire, LANE_ARG_INT, lua_tointegerx(L, i, nullptr));
        } else {
            // The declared signature types the argument; a kind the wire does
            // not carry is the wiring's bug, not the script's.
            bad = true;
            break;
        }
        count += 1;
    }
    if (bad) {
        record->lane_error = true;
        return 0;
    }
    put_u32(wire.data(), count);
    record->lane_function.assign(fn, fn_len);
    record->lane_args = std::move(wire);
    record->lane_request = true;
    record->lane_parked = true;
    // Park: suspend the script. `lua_break` sets the break status and returns
    // -1, so this call hands the VM a negative result and LOP_CALL leaves the
    // frame in place with the continuation registered (lvmexecute.cpp). The
    // drive sees `lane_parked` and stops; the lane owns the session until the
    // answer resumes the continuation.
    return lua_break(L);
}

// The arguments the dataserver event the lane's answer carries: the query key,
// then the answer text (LSLBuiltins.h 83 and builtins.txt 1639:
// event dataserver( key queryid, string data )). The key is pushed the way
// the lane's own key answer is pushed, so the script's `query_id == gQuery`
// compares the same representation both sides hold.
void push_lane_event(lua_State *handler, void *ctx) {
    auto *record = static_cast<StartRecord *>(ctx);
    const LaneEventData &event = record->lane_events.front();
    luaSL_pushuuidlstring(handler, reinterpret_cast<const char *>(event.key.data()),
                          event.key.size());
    lua_pushlstring(handler, reinterpret_cast<const char *>(event.data.data()),
                    event.data.size());
}

// Register the lane's host functions in one table. The compiler imports a
// declared builtin under the table name with the `ll` prefix chopped (the
// same import Q246's permission functions and Q360's JSON getters follow);
// the closure carries the LSL name the lane records.
void register_lane(lua_State *L, const char *table, const char *lsl_name, const char *short_name) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushlstring(L, lsl_name, std::strlen(lsl_name));
        lua_pushcclosurek(L, ferroan_lane_call, short_name, 1, ferroan_lane_call_k);
        lua_rawsetfield(L, -2, short_name);
    }
    lua_pop(L, 1);
}

int ll_start_say(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0;
    }
    auto *record = static_cast<StartRecord *>(script->getHostContext());
    if (record == nullptr || record->bad || record->truncated) {
        return 0;
    }
    if (std::this_thread::get_id() != record->owner) {
        record->off_thread = true;
        record->bad = true;
        return 0;
    }
    int is_integer = 0;
    int channel = lua_tointegerx(L, 1, &is_integer);
    if (is_integer == 0) {
        record->bad = true;
        return 0;
    }
    if (lua_type(L, 2) != LUA_TSTRING) {
        record->bad = true;
        return 0;
    }
    size_t text_len = 0;
    const char *text = lua_tolstring(L, 2, &text_len);
    if (text == nullptr || text_len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        record->bad = true;
        return 0;
    }
    // The cap that stops the outbox is reported in its own unit: the say
    // count for the says cap, the message bytes for the bytes cap.
    if (record->count >= FERROAN_EXECUTOR_START_SAYS) {
        record->truncated = true;
        record->trunc_says = true;
        record->trunc_observed = static_cast<size_t>(record->count) + 1;
        return 0;
    }
    if (record->bytes + text_len > FERROAN_EXECUTOR_START_SAY_BYTES) {
        record->truncated = true;
        record->trunc_bytes = true;
        record->trunc_observed = record->bytes + text_len;
        return 0;
    }
    size_t at = record->packed.size();
    record->packed.resize(at + 8 + text_len);
    put_i32(record->packed.data() + at, channel);
    put_u32(record->packed.data() + at + 4, static_cast<uint32_t>(text_len));
    memcpy(record->packed.data() + at + 8, text, text_len);
    record->count += 1;
    record->bytes += text_len;
    return 0;
}

// The region-start pair reads this run's record, not the default-script one.
float start_region_value(lua_State *L, bool fps) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0.0f;
    }
    auto *record = static_cast<StartRecord *>(script->getHostContext());
    if (record == nullptr || std::this_thread::get_id() != record->owner) {
        return 0.0f;
    }
    return fps ? record->sim_fps : record->time_dilation;
}

int ll_start_region_fps(lua_State *L) {
    luaSL_pushfloat(L, start_region_value(L, true));
    return 1;
}

int ll_start_region_time_dilation(lua_State *L) {
    luaSL_pushfloat(L, start_region_value(L, false));
    return 1;
}

// llSleep: the engine hands the sleep to the host (Script.h getSleep: the
// host zeroes it once the sleep is served), and the engine's own harness
// installs the binding this follows (CLI/src/Harness.cpp harness_sleep).
// The pin's scheduler parks the sleeping script on its sleep heap
// (PhloxExecutionScheduler.cs CheckSleepingScripts, 1564); the driver in
// this file parks the session instead of resuming it. A duration the LSL
// type system did not hand over reads as 0.0 and does not park, so the
// binding never faults a script over its argument.
int ll_start_sleep(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0;
    }
    double duration = lua_tonumberx(L, 1, nullptr);
    if (duration > 0.0) {
        script->setSleep(script->getSleep() + static_cast<float>(duration));
    }
    return 0;
}

void register_start_say(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_start_say, "Say");
        lua_rawsetfield(L, -2, "Say");
        lua_pushcfunction(L, ll_start_region_fps, "GetRegionFPS");
        lua_rawsetfield(L, -2, "GetRegionFPS");
        lua_pushcfunction(L, ll_start_region_time_dilation, "GetRegionTimeDilation");
        lua_rawsetfield(L, -2, "GetRegionTimeDilation");
        lua_pushcfunction(L, ll_start_sleep, "Sleep");
        lua_rawsetfield(L, -2, "Sleep");
    }
    lua_pop(L, 1);
}

// A region-start script sees the say pair, the sleep binding, the memory
// functions, the region clock pair and the service-call lane's host
// functions, the same bindings the default-script run installs beside the
// sleep.
//
// The lane functions (P4.21) are the calls the pin's shim defers off the
// interpreter or runs async: `llReadKeyValue` stands in for the
// OpenSim-specific `iwGetAgentData` the recording's parked sections call
// (the pin's compiler declares neither here; the stand-in defers under the
// pin's default advisor and carries the same failure value, SyscallShim.cs
// 6916), and `llRequestUsername` is the recording's async call
// (builtins.txt 371, RunAsync). Both are registered in the `ll` and
// `llcompat` tables, as Q246's permission functions and Q360's JSON getters
// are. A region session whose thread has no body registered for the call
// faults with the lane's own message: the bodies arrive with the service
// wiring, the same seam the pin's shim bodies sit behind.
void populate_start(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    register_start_say(L, "ll");
    register_start_say(L, "llcompat");
    register_lane(L, "ll", "llReadKeyValue", "ReadKeyValue");
    register_lane(L, "llcompat", "llReadKeyValue", "ReadKeyValue");
    register_lane(L, "ll", "llRequestUsername", "RequestUsername");
    register_lane(L, "llcompat", "llRequestUsername", "RequestUsername");
}

// `changed(integer)` takes an LSL integer, the same push the memory
// functions use (llsl.cpp 1374-1385).
void push_start_change(lua_State *handler, void *ctx) {
    luaSL_pushnativeinteger(handler, *static_cast<const int32_t *>(ctx));
}

// One held region start. `record` is declared first so it outlives `script`,
// which holds its address through `hostContext` (the same order as
// QuantaSession). The handle keeps the instance the fresh start made, as
// PhloxExecutionScheduler keeps the interpreter in `m_AllScripts` by item id
// (PhloxExecutionScheduler.cs 372): a later event has an instance to reach,
// and a parked or paused script keeps its pending work.
struct RegionSession {
    StartRecord record;
    std::shared_ptr<Provisioner<Script>> provisioner;
    std::shared_ptr<IImage> image;
    std::shared_ptr<Script> script;
    // The `changed()` argument the start posted.
    int32_t change = 0;
    // The default state handles `changed()`: the start posted it.
    bool has_changed = false;
    // The posted `changed` has not run and no state change dropped it.
    // `OnStateChange` clears the pending queue (PhloxExecutionScheduler.cs
    // 3082-3113), so a state change takes the post with it.
    bool changed_owed = false;
    bool ran_state_entry = false;
    bool ran_changed = false;
    // The start sequence ran to its end.
    bool finished = false;
    // The slice cap stopped a drive with work left.
    bool more = false;
    // The event the handler in flight was called for, so a resume's
    // completion is attributed to it.
    // A resume (no new event) keeps it: the handler in flight is still the
    // one the event started, so its completion is still that event's, and
    // a posted `changed` that slept is consumed exactly once.
    int last_event = Luau::LSLEvent::None;
};

// Why a drive stopped.
struct DriveOutcome {
    // The start sequence ran to its end: no pending event, no active
    // handler and no sleep.
    bool finished = false;
    // The seconds the engine holds the script for, when it slept. The host
    // must serve the sleep before the next drive (the pin's sleep heap).
    float sleep = 0.0f;
    // Work is left and the slice cap stopped the drive.
    bool more = false;
    // A lane host call parked the script: the lane holds the session until
    // the scheduler answers the call (P4.21). The drive neither resumed the
    // parked handler nor ran the session's remaining events.
    bool lane_parked = false;
};

// The slices one drive runs. A drive is one scheduler pass's work for this
// script; the run queue and the sleep heap own what is left. The script
// thread reports a drive that stops here as the script.region-start-slices
// delay (docs/LIMITS.md).
constexpr int kRegionStartSlices = FERROAN_EXECUTOR_REGION_START_SLICES;

// One slice's window, in the engine's quanta clock seconds. The pin's
// scheduler gives each script SCRIPT_TIMESLICE (8) interpreter ticks a pass
// (PhloxExecutionScheduler.cs 66-68, DoTimeslices); the SLua engine's
// windows are timed instead, so one drive is at most about 20 ms of script
// time and a long start goes back to the run queue rather than holding the
// script thread. The engine adds a punishment sleep to a window that
// overruns three times its quanta (Script.cpp tryYield); 2.5 ms keeps a
// short host stall from reading as an overrun.
constexpr double kRegionStartQuanta = 0.0025;

// Drives the start sequence as far as it goes, following the engine's own
// harness (CLI/src/Harness.cpp run_to_completion) and the pin's scheduler:
// finish whatever is in flight, run a pending state_exit, commit the state
// change with nextState(), run the new state's state_entry, and run the
// posted changed while no state change dropped it. A state without the
// handler drops the event, as the pin's delivery does. A sleep the host has
// not served parks the script instead of being resumed: the pin schedules
// sleeping scripts on its sleep heap (PhloxExecutionScheduler.cs
// CheckSleepingScripts, 1564). Returns 0 when the drive ran, 1 on a fault
// or an engine refusal (text in err).
int drive_region_start(RegionSession &session, DriveOutcome &out, char *err, size_t err_cap) {
    Script *script = session.script.get();
    out.finished = false;
    out.sleep = 0.0f;
    out.more = false;
    out.lane_parked = false;
    for (int slice = 0; slice < kRegionStartSlices; slice += 1) {
        // A sleep the host has not served parks the script: beginRunWindow
        // requires the sleep to have been served, so resuming here would be
        // the host's bug, not the script's.
        if (script->getSleep() > 0.0f) {
            out.sleep = script->getSleep();
            return 0;
        }
        // A lane call parks the script (P4.21): the drive neither resumes the
        // parked handler nor runs the session's remaining events. The lane
        // owns the session until the scheduler answers the call.
        if (session.record.lane_parked) {
            out.lane_parked = true;
            return 0;
        }
        int event = Luau::LSLEvent::None;
        if (!script->isHandlerActive()) {
            // The engine only pends state_exit when the departing state
            // handles it. The commit runs the change into the new state's
            // handlers, with state_entry as the only pending event when the
            // state handles it (Script.h nextState).
            if (script->isStateChangePending() &&
                (script->getCurrentEvents() & Luau::LSLEventBit::StateExit) == 0) {
                script->nextState();
            }
            const uint64_t current = script->getCurrentEvents();
            if ((current & Luau::LSLEventBit::StateExit) != 0) {
                event = Luau::LSLEvent::StateExit;
            } else if ((current & Luau::LSLEventBit::StateEntry) != 0) {
                event = Luau::LSLEvent::StateEntry;
            } else if (session.changed_owed && session.has_changed) {
                event = Luau::LSLEvent::Changed;
            } else if (!session.record.lane_events.empty()) {
                // A dataserver event the lane call's body posted (P4.21): the
                // oldest one. The pin queues every event its script posts
                // (PostDataserverEvent) and delivers them the next time the
                // script runs, after the queued events, in order.
                event = Luau::LSLEvent::Dataserver;
            } else {
                out.finished = true;
                return 0;
            }
            if (event != Luau::LSLEvent::Changed) {
                const uint64_t bit = Luau::lslEventBit(event);
                if ((script->getEventHandlers() & bit) == 0) {
                    // The pin drops an event no handler takes; a lane dataserver
                    // event is consumed with it, one per dispatch.
                    if (event == Luau::LSLEvent::Dataserver) {
                        session.record.lane_event_pop_front();
                    }
                    script->setCurrentEvents(current & ~bit);
                    continue;
                }
            }
        }
        if (event != Luau::LSLEvent::None) {
            session.last_event = event;
        }
        RunWindow window(*script, kRegionStartQuanta);
        RunResult result;
        if (event == Luau::LSLEvent::Changed) {
            result = script->callEventHandler(event, push_start_change, &session.change);
        } else if (event == Luau::LSLEvent::Dataserver) {
            // The lane's dataserver event: the query key and the data the
            // call's body posted (the pin's PostDataserverEvent shape). The
            // event is consumed here, as the pin's scheduler pops it off the
            // delivery queue when it dispatches: the push closure reads the
            // queue's front during the call, so the entry is erased after.
            result = script->callEventHandler(event, push_lane_event, &session.record);
            session.record.lane_event_pop_front();
        } else if (event != Luau::LSLEvent::None) {
            result = script->callEventHandler(event, nullptr);
        } else {
            result = script->resumeEventHandler();
        }
        if (result.status == HandlerRunStatus::Fault) {
            const char *fault = script->getFaultString().c_str();
            write_cstr(err, err_cap, (fault == nullptr || fault[0] == '\0') ? "script faulted" : fault);
            return 1;
        }
        if (result.status == HandlerRunStatus::StateChange) {
            // The handler ran to completion and requested the change. The
            // pin's OnStateChange already cleared the queue the start's
            // events were posted to, so the posted changed is gone with it.
            session.changed_owed = false;
        }
        if (result.status == HandlerRunStatus::Ok || result.status == HandlerRunStatus::StateChange) {
            if (session.last_event == Luau::LSLEvent::StateEntry) {
                session.ran_state_entry = true;
            } else if (session.last_event == Luau::LSLEvent::Changed) {
                session.ran_changed = true;
                session.changed_owed = false;
            }
            session.last_event = Luau::LSLEvent::None;
        }
        if (result.status != HandlerRunStatus::Preempted && result.status != HandlerRunStatus::Ok &&
            result.status != HandlerRunStatus::StateChange) {
            write_cstr(err, err_cap, "region start was refused by the engine");
            return 1;
        }
        // The slice's work is done (or the handler was preempted). A lane
        // call parked the script mid-slice: stop the drive, the lane owns
        // the session now. The host function's force-yield surfaces as
        // Preempted, so the park is only visible here, in the record.
        if (session.record.lane_parked) {
            out.lane_parked = true;
            return 0;
        }
        // The host function refused the call (an argument it cannot read, or
        // a second lane call while one is parked): stop the drive so the
        // session closes with the says it made.
        if (session.record.lane_error) {
            write_cstr(err, err_cap, "lane call arguments are not readable");
            return 1;
        }
    }
    // The cap stopped the drive. Say whether work is left, and report a
    // sleep the last slice set: the sleep check at the top of each slice
    // would have parked it, but the cap ended the loop first.
    out.sleep = script->getSleep();
    out.more = script->isHandlerActive() || script->isStateChangePending() ||
               (script->getCurrentEvents() &
                   (Luau::LSLEventBit::StateExit | Luau::LSLEventBit::StateEntry)) != 0 ||
               (session.changed_owed && session.has_changed) ||
               !session.record.lane_events.empty();
    out.finished = !out.more;
    return 0;
}

// Copies the drive's outbox out. The next drive empties it, so every say
// leaves the shim once. Returns 0, or 2 when the packed outbox does not fit
// says_cap (the caps make this unreachable; the check bounds the copy).
int copy_region_record(RegionSession &session, uint8_t *says, size_t says_cap, size_t *says_len,
                       int *truncated, int *trunc_says, int *trunc_bytes, size_t *trunc_observed,
                       char *err, size_t err_cap) {
    StartRecord &record = session.record;
    *says_len = record.packed.size();
    *truncated = record.truncated ? 1 : 0;
    *trunc_says = record.trunc_says ? 1 : 0;
    *trunc_bytes = (record.truncated && !record.trunc_says && record.trunc_bytes) ? 1 : 0;
    *trunc_observed = record.truncated ? record.trunc_observed : 0;
    if (says != nullptr) {
        if (record.packed.size() > says_cap) {
            write_cstr(err, err_cap, "say record exceeds the buffer");
            return 2;
        }
        // An empty outbox (a fault before the first say) has no storage, and
        // memcpy needs valid pointers even for zero bytes; the length and
        // flags above still go out.
        if (!record.packed.empty()) {
            std::memcpy(says, record.packed.data(), record.packed.size());
        }
    }
    return 0;
}

// Copies a faulted drive's outbox out beside the fault, so the says the
// script made before it are delivered once, in order, and then the fault.
// A record the say callback flagged (off the thread, or not valid) is not
// copied; neither is one that does not fit (unreachable under the caps).
// The fault text in err is left as the drive wrote it.
void copy_faulted_record(RegionSession &session, uint8_t *says, size_t says_cap, size_t *says_len,
                         int *truncated, int *trunc_says, int *trunc_bytes, size_t *trunc_observed) {
    if (session.record.off_thread || session.record.bad) {
        return;
    }
    char ignored[1];
    if (copy_region_record(session, says, says_cap, says_len, truncated, trunc_says, trunc_bytes,
                           trunc_observed, ignored, sizeof ignored) != 0) {
        *says_len = 0;
        *truncated = 0;
        *trunc_says = 0;
        *trunc_bytes = 0;
        *trunc_observed = 0;
    }
}

} // namespace

extern "C" FerroanRegion *ferroan_executor_region_open(const uint8_t *source, size_t len, int32_t change,
                                                       int run, float sim_fps, float time_dilation,
                                                       uint8_t *says, size_t says_cap, size_t *says_len,
                                                       int *truncated, int *trunc_says, int *trunc_bytes,
                                                       size_t *trunc_observed, int *queued_state_entry,
                                                       int *queued_changed, int *ran_state_entry,
                                                       int *ran_changed, float *sleep, int *finished,
                                                       int *lane_parked, char *err, size_t err_cap) {
    if (says_len == nullptr || truncated == nullptr || trunc_says == nullptr || trunc_bytes == nullptr ||
        trunc_observed == nullptr || queued_state_entry == nullptr || queued_changed == nullptr ||
        ran_state_entry == nullptr || ran_changed == nullptr || sleep == nullptr || finished == nullptr ||
        lane_parked == nullptr) {
        write_cstr(err, err_cap, "missing start record");
        return nullptr;
    }
    *says_len = 0;
    *truncated = 0;
    *trunc_says = 0;
    *trunc_bytes = 0;
    *trunc_observed = 0;
    *queued_state_entry = 0;
    *queued_changed = 0;
    *ran_state_entry = 0;
    *ran_changed = 0;
    *sleep = 0.0f;
    *finished = 0;
    *lane_parked = 0;
    if (source == nullptr && len != 0) {
        write_cstr(err, err_cap, "missing source");
        return nullptr;
    }
    if (len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        write_cstr(err, err_cap, "source exceeds the byte cap");
        return nullptr;
    }
    if (run != 0 && run != 1) {
        write_cstr(err, err_cap, "unknown run flag");
        return nullptr;
    }
    auto *session = new RegionSession();
    try {
        init_builtins();
        const char *text = source == nullptr ? "" : reinterpret_cast<const char *>(source);
        size_t out_len = 0;
        bool is_error = false;
        FreeBuf asset;
        asset.bytes = luau_lsl_compile_asset(text, len, 0, &out_len, &is_error);
        if (asset.bytes == nullptr || is_error) {
            write_err(err, err_cap, asset.bytes, out_len);
            delete session;
            return nullptr;
        }
        session->record.owner = std::this_thread::get_id();
        session->record.sim_fps = sim_fps;
        session->record.time_dilation = time_dilation;
        session->change = change;
        HostCallbacks callbacks;
        callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
        callbacks.populateEnvironment = populate_start;
        session->provisioner = std::make_shared<Provisioner<Script>>(callbacks);
        auto environment = session->provisioner->createEnvironment(true, 0);
        if (!environment || environment->getBaseState() == nullptr) {
            write_cstr(err, err_cap, "script environment did not open");
            delete session;
            return nullptr;
        }
        ImageConfig image_config;
        image_config.asset = asset.bytes;
        image_config.assetSize = out_len;
        image_config.name = "region-start";
        session->image = session->provisioner->buildImage(std::move(environment), image_config);
        if (!session->image || !session->image->isValid()) {
            const char *why = session->image ? session->image->getError().c_str() : "script image did not build";
            if (why == nullptr || why[0] == '\0') {
                why = "script image did not build";
            }
            write_cstr(err, err_cap, why);
            delete session;
            return nullptr;
        }
        ScriptConfig script_config;
        script_config.hostContext = &session->record;
        session->script = session->provisioner->instantiateScript(session->image, script_config);
        if (!session->script || !session->script->loadDefaultState()) {
            write_cstr(err, err_cap, "default state did not load");
            delete session;
            return nullptr;
        }
        // The default state's handler set is known here: LSL takes it off
        // the asset header (Script.cpp loadDefaultState). The start posts
        // state_entry always, and changed only when the state handles it,
        // as the pin's scheduler posts them.
        session->has_changed =
            (session->script->getEventHandlers() & Luau::LSLEventBit::Changed) != 0;
        session->changed_owed = session->has_changed;
        *queued_state_entry = 1;
        *queued_changed = session->has_changed ? 1 : 0;
        if (run != 0) {
            DriveOutcome out;
            session->record.begin_drive();
            if (drive_region_start(*session, out, err, err_cap) != 0) {
                // The says the drive made before the fault leave the shim
                // with it, as the pin's llSay has already published them
                // (LSLSystemAPI.cs 1542). The fault text stays in err.
                copy_faulted_record(*session, says, says_cap, says_len, truncated, trunc_says,
                                    trunc_bytes, trunc_observed);
                delete session;
                return nullptr;
            }
            session->finished = out.finished;
            session->more = out.more;
            if (session->record.off_thread) {
                write_cstr(err, err_cap, "say ran off the calling thread");
                delete session;
                return nullptr;
            }
            if (session->record.bad) {
                write_cstr(err, err_cap, "say record is not valid");
                delete session;
                return nullptr;
            }
            *sleep = out.sleep;
            *finished = out.finished ? 1 : 0;
            *lane_parked = out.lane_parked ? 1 : 0;
        }
        *ran_state_entry = session->ran_state_entry ? 1 : 0;
        *ran_changed = session->ran_changed ? 1 : 0;
        if (copy_region_record(*session, says, says_cap, says_len, truncated, trunc_says, trunc_bytes,
                               trunc_observed, err, err_cap) != 0) {
            delete session;
            return nullptr;
        }
        return reinterpret_cast<FerroanRegion *>(session);
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        delete session;
        return nullptr;
    } catch (...) {
        write_cstr(err, err_cap, "region start failed");
        delete session;
        return nullptr;
    }
}

extern "C" int ferroan_executor_region_continue(FerroanRegion *handle, float sim_fps, float time_dilation,
                                                uint8_t *says, size_t says_cap, size_t *says_len,
                                                int *truncated, int *trunc_says, int *trunc_bytes,
                                                size_t *trunc_observed, int *queued_state_entry,
                                                int *queued_changed, int *ran_state_entry,
                                                int *ran_changed, float *sleep, int *finished,
                                                int *lane_parked, char *err, size_t err_cap) {
    if (handle == nullptr || says_len == nullptr || truncated == nullptr || trunc_says == nullptr ||
        trunc_bytes == nullptr || trunc_observed == nullptr || queued_state_entry == nullptr ||
        queued_changed == nullptr || ran_state_entry == nullptr || ran_changed == nullptr ||
        sleep == nullptr || finished == nullptr || lane_parked == nullptr) {
        write_cstr(err, err_cap, "missing start record");
        return 1;
    }
    *says_len = 0;
    *truncated = 0;
    *trunc_says = 0;
    *trunc_bytes = 0;
    *trunc_observed = 0;
    *queued_state_entry = 0;
    *queued_changed = 0;
    *ran_state_entry = 0;
    *ran_changed = 0;
    *sleep = 0.0f;
    *finished = 0;
    *lane_parked = 0;
    auto *session = reinterpret_cast<RegionSession *>(handle);
    try {
        // The scheduler served the sleep: clear it before the window, the
        // same shape as the pin's resume (Script.h getSleep: the host
        // zeroes it once the sleep is served). A finished script's drive is
        // a no-op that reports finished.
        session->script->setSleep(0.0f);
        session->record.sim_fps = sim_fps;
        session->record.time_dilation = time_dilation;
        session->record.begin_drive();
        DriveOutcome out;
        int code = drive_region_start(*session, out, err, err_cap);
        session->finished = out.finished;
        session->more = out.more;
        if (code != 0) {
            // The says the drive made before the fault leave the shim with
            // it, as the pin's llSay has already published them
            // (LSLSystemAPI.cs 1542). The fault text stays in err.
            copy_faulted_record(*session, says, says_cap, says_len, truncated, trunc_says,
                                trunc_bytes, trunc_observed);
            return code;
        }
        if (session->record.off_thread) {
            write_cstr(err, err_cap, "say ran off the calling thread");
            return 1;
        }
        if (session->record.bad) {
            write_cstr(err, err_cap, "say record is not valid");
            return 1;
        }
        *queued_state_entry = 1;
        *queued_changed = session->has_changed ? 1 : 0;
        *ran_state_entry = session->ran_state_entry ? 1 : 0;
        *ran_changed = session->ran_changed ? 1 : 0;
        *sleep = out.sleep;
        *finished = out.finished ? 1 : 0;
        *lane_parked = out.lane_parked ? 1 : 0;
        return copy_region_record(*session, says, says_cap, says_len, truncated, trunc_says,
                                  trunc_bytes, trunc_observed, err, err_cap);
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "region start failed");
        return 1;
    }
}

extern "C" void ferroan_executor_region_close(FerroanRegion *handle) {
    if (handle == nullptr) {
        return;
    }
    delete reinterpret_cast<RegionSession *>(handle);
}

// The request the parked host function recorded, for the scheduler (lane.rs)
// to take once, after the drive that parked the session. The wire is
// [u32 fn_len][fn bytes][u32 count][args...], each argument either
// [u8 kind][u32 len][bytes] (LANE_ARG_STRING / LANE_ARG_KEY) or
// [u8 kind][i64 value] (LANE_ARG_INT), little endian; the kinds are the
// `LaneArgKind` values above.
//
// The call is two-phase: with `buf` null or `cap` below the request's size,
// the size goes out in `*out_needed` and the request stays for the retry;
// with the buffer sized, the request is copied out and cleared. The copy is
// the script's own strings and keys, bounded by the engine's memory account
// before the wire carried them (the same basis the say record copies on);
// the scheduler parses every length before it copies.
//
// Returns 0 when the request was copied out, 1 when the buffer is too small,
// 2 when the session is not parked with a request or the call is off the
// script thread. The text in err says which.
extern "C" int ferroan_executor_lane_take_request(FerroanRegion *handle, uint8_t *buf, size_t cap,
                                                  size_t *out_len, size_t *out_needed,
                                                  char *err, size_t err_cap) {
    if (out_len == nullptr || out_needed == nullptr) {
        write_cstr(err, err_cap, "missing take buffer");
        return 2;
    }
    *out_len = 0;
    *out_needed = 0;
    if (handle == nullptr) {
        write_cstr(err, err_cap, "missing region session");
        return 2;
    }
    auto *session = reinterpret_cast<RegionSession *>(handle);
    StartRecord &record = session->record;
    // The scheduler takes the request on the script thread, the thread that
    // drove the session and owns its record.
    if (std::this_thread::get_id() != record.owner) {
        write_cstr(err, err_cap, "the lane request was taken off the script thread");
        return 2;
    }
    if (!record.lane_parked || !record.lane_request) {
        write_cstr(err, err_cap, "the session is not parked in a lane call");
        return 2;
    }
    // The wire: the function name, then the packed arguments (the count
    // prefix is already in lane_args).
    size_t needed = 4 + record.lane_function.size() + record.lane_args.size();
    *out_needed = needed;
    if (buf == nullptr || cap < needed) {
        return 1;
    }
    size_t at = 0;
    put_u32(buf + at, static_cast<uint32_t>(record.lane_function.size()));
    at += 4;
    std::memcpy(buf + at, record.lane_function.data(), record.lane_function.size());
    at += record.lane_function.size();
    std::memcpy(buf + at, record.lane_args.data(), record.lane_args.size());
    *out_len = needed;
    record.lane_request = false;
    return 0;
}

// Stores the answer the lane ran for the parked call. The scheduler stores
// it after its sequence guard passed (the pin's ProcessSyscallReturns
// 3048-3050) and before it puts the session back on the run queue or the
// sleep heap; the next drive resumes the host function, which pushes the
// value (or nothing for LANE_VALUE_NONE, the pin's null result pushing
// nothing).
//
// The pin carries a deferred call's result by reference and caps no piece of
// it anywhere on the path (`SyscallContext.Result` is a plain `object`,
// `PostSyscallReturn` 1112-1116 enqueues it, `ProcessSyscallReturns`
// 3065-3066 pushes it), so there is no pin bound to inherit. Ferroan copies
// the pieces into the session record and into the queued events, which makes
// that copy Ferroan's own retained state: each piece is checked against
// FERROAN_EXECUTOR_LANE_ANSWER_BYTES before it is copied, and one above the
// cap is refused with nothing stored. The cap is the pin's budget for one
// script, 131072 bytes (`MemoryInfo.MAX_MEMORY` 0x20000, the 131072
// `llGetMemoryLimit` returns), because an answer the script's own memory
// budget could not hold is not one to keep.
//
// What the queue retains in total is bounded on a number of its own, because
// the per-piece cap does not bound the aggregate: 64 queued events with two
// pieces each are 16 MiB for one session and about 1 GiB across the held
// sessions. That number is the pin's own worst case for its queue, not one
// script's memory budget — the pin bounds the queue by count alone
// (MAX_EVENT_QUEUE_SIZE 64, RuntimeState.cs 23, 477-484) and the longest text
// its dataserver calls post is 4,097 bytes ("1," on a MAX_EXPERIENCE_VALUE_BYTES
// 4,095 value, LSLSystemAPI.cs 20571, 20596) or MAX_KEYS_REPLY_CHARS 4,096
// (:20651) against a 36-character query key (:19545), so 64 queued events are
// 264,512 bytes there. FERROAN_EXECUTOR_LANE_EVENT_BYTES is 1 MiB, four times
// that: sizing the aggregate on one script's 131,072 instead drops the 32nd of
// those events, which the pin delivers. `lane_event_bytes` carries the total,
// and an event that would carry it above FERROAN_EXECUTOR_LANE_EVENT_BYTES is
// dropped — the answer itself still lands, as the pin drops an incoming
// ordinary event when its queue is full — with `event_bytes_dropped` set to 1
// and `event_bytes_seen` carrying the total that event would have made, for the
// scheduler's report.
//
// `value_kind` is LANE_VALUE_NONE / LANE_VALUE_STRING / LANE_VALUE_KEY;
// `has_event` with `event_key`/`event_data` is the dataserver event the
// call's body posted (the pin's PostDataserverEvent): it joins the session's
// event queue in answer order and dispatches when the handler goes inactive,
// up to FERROAN_EXECUTOR_LANE_EVENTS; an event arriving past the cap is
// dropped and `events_dropped` is set to 1 for the scheduler's report. An
// answer without an event leaves the pending events in place: the handler
// may park on another lane call before the queue dispatches. Returns 0, 1 with
// the reason in err when the session is not parked or a piece does not fit the
// contract, or 2 when a piece is above the byte cap and nothing was stored.
extern "C" int ferroan_executor_lane_answer(FerroanRegion *handle, uint8_t value_kind,
                                            const uint8_t *value, size_t value_len, int has_event,
                                            const uint8_t *event_key, size_t event_key_len,
                                            const uint8_t *event_data, size_t event_data_len,
                                            char *err, size_t err_cap, int *events_dropped,
                                            int *event_bytes_dropped, size_t *event_bytes_seen) {
    if (handle == nullptr) {
        write_cstr(err, err_cap, "missing region session");
        return 1;
    }
    if (events_dropped == nullptr) {
        write_cstr(err, err_cap, "missing drop counter");
        return 1;
    }
    if (event_bytes_dropped == nullptr) {
        write_cstr(err, err_cap, "missing byte drop counter");
        return 1;
    }
    if (event_bytes_seen == nullptr) {
        write_cstr(err, err_cap, "missing byte total");
        return 1;
    }
    auto *session = reinterpret_cast<RegionSession *>(handle);
    StartRecord &record = session->record;
    if (std::this_thread::get_id() != record.owner) {
        write_cstr(err, err_cap, "the lane answer was stored off the script thread");
        return 1;
    }
    if (!record.lane_parked) {
        write_cstr(err, err_cap, "the session is not parked in a lane call");
        return 1;
    }
    if (value_kind > LANE_VALUE_KEY) {
        write_cstr(err, err_cap, "unknown lane value kind");
        return 1;
    }
    if (has_event != 0 && has_event != 1) {
        write_cstr(err, err_cap, "unknown lane event flag");
        return 1;
    }
    if (has_event != 0 && (event_key == nullptr || event_data == nullptr)) {
        write_cstr(err, err_cap, "missing lane event pieces");
        return 1;
    }
    // Bound every piece before it is copied, so nothing is stored and nothing
    // is allocated while one is above the cap. The return is 2 rather than 1
    // so the scheduler can tell a bound from a malformed answer and report it
    // on script.lane-answer-bytes; the text below names the piece.
    if (value_len > FERROAN_EXECUTOR_LANE_ANSWER_BYTES) {
        write_cstr(err, err_cap, "the lane answer value exceeds the byte cap");
        return 2;
    }
    if (has_event != 0) {
        if (event_key_len > FERROAN_EXECUTOR_LANE_ANSWER_BYTES) {
            write_cstr(err, err_cap, "the lane event key exceeds the byte cap");
            return 2;
        }
        if (event_data_len > FERROAN_EXECUTOR_LANE_ANSWER_BYTES) {
            write_cstr(err, err_cap, "the lane event data exceeds the byte cap");
            return 2;
        }
    }
    // The total the queue would hold with this event in it. Every piece is
    // already inside the per-piece cap and the running total is inside the
    // aggregate cap, so the sum fits a size_t on every supported target.
    const size_t event_bytes = has_event != 0 ? event_key_len + event_data_len : 0;
    const size_t aggregate = record.lane_event_bytes + event_bytes;
    record.lane_value_kind = value_kind;
    if (value_len > 0 && value != nullptr) {
        record.lane_value.assign(value, value + value_len);
    } else {
        record.lane_value.clear();
    }
    *events_dropped = 0;
    *event_bytes_dropped = 0;
    *event_bytes_seen = has_event != 0 ? aggregate : 0;
    if (has_event != 0) {
        if (record.lane_events.size() >= FERROAN_EXECUTOR_LANE_EVENTS) {
            // The pin's script event queue holds 64 and drops an incoming
            // ordinary event when full; a dataserver event is ordinary there.
            // Count this one for the scheduler's report.
            *events_dropped = 1;
        } else if (aggregate > FERROAN_EXECUTOR_LANE_EVENT_BYTES) {
            // The per-piece cap left the aggregate open: 64 events with two
            // pieces each are 16 MiB for one session. The bound on what the
            // queue retains together is the pin's own worst case for it, and
            // this event is the one that would carry it over. Drop it as the
            // pin drops an incoming event when its queue is full — the answer
            // lands — and carry the total it would have made for the report.
            *event_bytes_dropped = 1;
        } else {
            record.lane_events.push_back(LaneEventData{
                std::vector<uint8_t>(event_key, event_key + event_key_len),
                std::vector<uint8_t>(event_data, event_data + event_data_len),
            });
            record.lane_event_bytes += event_bytes;
        }
    }
    record.lane_answered = true;
    record.lane_parked = false;
    record.lane_request = false;
    return 0;
}

double still_clock() { return 0.0; }

// Pin9 declares the four memory functions as LSL integers (LSLSystemAPI.cs
// 3134-3142). `lua_pushinteger` pushes a double (lapi.cpp 748-753), which an
// LSL `==` against an integer literal does not match. `luaSL_pushnativeinteger`
// pushes the LSL integer on an LSL VM and a number otherwise (llsl.cpp
// 1374-1385).
int push_memory_int(lua_State *L, int value) {
    return luaSL_pushnativeinteger(L, value);
}

int ll_get_memory_limit(lua_State *L) {
    return push_memory_int(L, kDefaultMemoryLimit);
}

struct MemorySample {
    int at_free_limit = -1;
    int at_free_used = -1;
    int at_used = -1;
};

thread_local MemorySample memory_sample;

int ll_get_used_memory(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    int used = script == nullptr ? 0 : script->getUsedMemory();
    memory_sample.at_used = used;
    return push_memory_int(L, used);
}

int ll_get_free_memory(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    int limit = 0;
    int used = 0;
    if (script != nullptr) {
        limit = script->getMemoryLimit();
        used = script->getUsedMemory();
    }
    memory_sample.at_free_limit = limit;
    memory_sample.at_free_used = used;
    return push_memory_int(L, limit - used);
}

int ll_set_memory_limit(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    int is_integer = 0;
    int limit = lua_tointegerx(L, 1, &is_integer);
    // Pin9 returns 1 for 131072 on any state, including ordinary evaluation
    // of the base state, which has no script instance (LSLSystemAPI.cs
    // 3136-3142). The instance is updated only when one is present.
    int result = 0;
    if (is_integer != 0 && limit == kDefaultMemoryLimit) {
        if (script != nullptr) {
            script->setMemoryLimit(limit);
        }
        result = 1;
    }
    return push_memory_int(L, result);
}

void register_memory(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_get_memory_limit, "GetMemoryLimit");
        lua_rawsetfield(L, -2, "GetMemoryLimit");
        lua_pushcfunction(L, ll_set_memory_limit, "SetMemoryLimit");
        lua_rawsetfield(L, -2, "SetMemoryLimit");
        lua_pushcfunction(L, ll_get_free_memory, "GetFreeMemory");
        lua_rawsetfield(L, -2, "GetFreeMemory");
        lua_pushcfunction(L, ll_get_used_memory, "GetUsedMemory");
        lua_rawsetfield(L, -2, "GetUsedMemory");
    }
    lua_pop(L, 1);
}

void populate_memory(IEnvironment &, lua_State *L) {
    register_memory(L, "ll");
    register_memory(L, "llcompat");
}

void reset_memory_sample() {
    memory_sample = MemorySample{};
}

// 0 finished, 1 fault (text in fault), 2 did not finish.
int drive_script(Script &script, char *fault, size_t fault_cap) {
    RunResult result;
    for (int slice = 0; slice < 8; slice += 1) {
        if (slice > 0 && !script.isHandlerActive()) {
            break;
        }
        RunWindow window(script, 1.0);
        result = script.resumeEventHandler();
        if (result.status != HandlerRunStatus::Preempted) {
            break;
        }
    }
    if (result.status == HandlerRunStatus::Fault) {
        const char *text = script.getFaultString().c_str();
        if (text == nullptr || text[0] == '\0') {
            text = "script faulted";
        }
        write_cstr(fault, fault_cap, text);
        return 1;
    }
    if (result.status != HandlerRunStatus::Ok) {
        return 2;
    }
    return 0;
}

int finish_handler(Script &script, char *err, size_t err_cap, bool event, int event_index) {
    RunResult result;
    if (event) {
        RunWindow window(script, 1.0);
        result = script.callEventHandler(event_index, nullptr);
    } else {
        for (int slice = 0; slice < 8; slice += 1) {
            if (slice > 0 && !script.isHandlerActive()) {
                break;
            }
            RunWindow window(script, 1.0);
            result = script.resumeEventHandler();
            if (result.status != HandlerRunStatus::Preempted) {
                break;
            }
        }
    }
    if (result.status == HandlerRunStatus::Fault) {
        const char *fault = script.getFaultString().c_str();
        if (fault == nullptr || fault[0] == '\0') {
            fault = "script faulted";
        }
        write_cstr(err, err_cap, fault);
        return 1;
    }
    if (result.status != HandlerRunStatus::Ok) {
        write_cstr(err, err_cap, "script did not finish");
        return 1;
    }
    return 0;
}

bool read_global(Script &script, const char *name, int *out) {
    lua_State *L = script.getInstanceState();
    if (L == nullptr || out == nullptr) {
        return false;
    }
    lua_getglobal(L, name);
    int is_integer = 0;
    int value = lua_tointegerx(L, -1, &is_integer);
    lua_pop(L, 1);
    if (is_integer == 0) {
        return false;
    }
    *out = value;
    return true;
}

struct Image {
    std::shared_ptr<Provisioner<Script>> provisioner;
    std::shared_ptr<Luau::Executor::IImage> image;
};

int compile_luau(const uint8_t *source, size_t len, std::string &asset, char *err, size_t err_cap) {
    if (source == nullptr && len != 0) {
        write_cstr(err, err_cap, "missing source");
        return 1;
    }
    if (len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        write_cstr(err, err_cap, "source exceeds the byte cap");
        return 1;
    }
    init_builtins();
    const char *text = source == nullptr ? "" : reinterpret_cast<const char *>(source);
    asset = Luau::compileAssetOrThrow(std::string(text, len), 0);
    Luau::BytecodeHeader header;
    size_t bytecode_start = 0;
    if (!Luau::readBytecodeHeader(asset.data(), asset.size(), header, bytecode_start) || header.isLSL ||
        header.apiVersion != 0) {
        write_cstr(err, err_cap, "asset header does not match the environment");
        return 1;
    }
    return 0;
}

int open_image(const std::string &asset, Image &out, char *err, size_t err_cap) {
    HostCallbacks callbacks;
    callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
    callbacks.quantaClockProvider = still_clock;
    callbacks.populateEnvironment = populate_memory;
    auto provisioner = std::make_shared<Provisioner<Script>>(callbacks);
    auto environment = provisioner->createEnvironment(false, 0);
    if (!environment || environment->getBaseState() == nullptr) {
        write_cstr(err, err_cap, "script environment did not open");
        return 1;
    }
    ImageConfig image_config;
    image_config.asset = asset.data();
    image_config.assetSize = asset.size();
    image_config.name = "memory";
    auto image = provisioner->buildImage(std::move(environment), image_config);
    if (!image || !image->isValid()) {
        const char *why = image ? image->getError().c_str() : "script image did not build";
        if (why == nullptr || why[0] == '\0') {
            why = "script image did not build";
        }
        write_cstr(err, err_cap, why);
        return 1;
    }
    out.provisioner = std::move(provisioner);
    out.image = std::move(image);
    return 0;
}

std::shared_ptr<Script> start_script(Image &image, char *err, size_t err_cap) {
    ScriptConfig script_config;
    auto script = image.provisioner->instantiateScript(image.image, script_config);
    if (!script || !script->loadDefaultState()) {
        write_cstr(err, err_cap, "default state did not load");
        return nullptr;
    }
    if (finish_handler(*script, err, err_cap, false, 0) != 0) {
        return nullptr;
    }
    return script;
}

} // namespace

extern "C" int ferroan_executor_run_script(const uint8_t *source, size_t len, int is_lsl, float sim_fps,
                                           float time_dilation, int32_t *channel, uint8_t *message,
                                           size_t message_cap, size_t *message_len, char *err, size_t err_cap) {
    if (channel == nullptr || message_len == nullptr) {
        write_cstr(err, err_cap, "missing say record");
        return 1;
    }
    if (source == nullptr && len != 0) {
        write_cstr(err, err_cap, "missing source");
        return 1;
    }
    if (len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        write_cstr(err, err_cap, "source exceeds the byte cap");
        return 1;
    }
    if (is_lsl != 0 && is_lsl != 1) {
        write_cstr(err, err_cap, "unknown script kind");
        return 1;
    }
    try {
        init_builtins();
        const char *text = source == nullptr ? "" : reinterpret_cast<const char *>(source);
        if (is_lsl == 1) {
            size_t out_len = 0;
            bool is_error = false;
            FreeBuf asset;
            asset.bytes = luau_lsl_compile_asset(text, len, 0, &out_len, &is_error);
            if (asset.bytes == nullptr || is_error) {
                write_err(err, err_cap, asset.bytes, out_len);
                return 1;
            }
            return run_compiled(asset.bytes, out_len, true, sim_fps, time_dilation, channel, message, message_cap,
                                message_len, err, err_cap);
        }
        std::string asset = Luau::compileAssetOrThrow(std::string(text, len), 0);
        return run_compiled(asset.data(), asset.size(), false, sim_fps, time_dilation, channel, message,
                            message_cap, message_len, err, err_cap);
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "script failed");
        return 1;
    }
}

extern "C" int ferroan_executor_memory_grow(const uint8_t *source, size_t len, int *grew, int *kept, int *used,
                                            int *limit, char *err, size_t err_cap) {
    if (grew == nullptr || kept == nullptr || used == nullptr || limit == nullptr) {
        write_cstr(err, err_cap, "missing memory record");
        return 1;
    }
    try {
        std::string asset;
        if (compile_luau(source, len, asset, err, err_cap) != 0) {
            return 1;
        }
        Image image;
        if (open_image(asset, image, err, err_cap) != 0) {
            return 1;
        }
        auto script = start_script(image, err, err_cap);
        if (!script) {
            return 1;
        }
        if (!read_global(*script, "grew", grew) || !read_global(*script, "kept", kept)) {
            write_cstr(err, err_cap, "memory globals are missing");
            return 1;
        }
        *used = script->getUsedMemory();
        *limit = script->getMemoryLimit();
        return 0;
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "script failed");
        return 1;
    }
}

extern "C" int ferroan_executor_memory_host(const uint8_t *source, size_t len, int *limit, int *same, int *other,
                                            int *free_mem, int *used, int *vm_limit, int *vm_used, int *at_free_used,
                                            char *err, size_t err_cap) {
    if (limit == nullptr || same == nullptr || other == nullptr || free_mem == nullptr || used == nullptr ||
        vm_limit == nullptr || vm_used == nullptr || at_free_used == nullptr) {
        write_cstr(err, err_cap, "missing memory record");
        return 1;
    }
    try {
        reset_memory_sample();
        std::string asset;
        if (compile_luau(source, len, asset, err, err_cap) != 0) {
            return 1;
        }
        Image image;
        if (open_image(asset, image, err, err_cap) != 0) {
            return 1;
        }
        auto script = start_script(image, err, err_cap);
        if (!script) {
            return 1;
        }
        if (!read_global(*script, "limit", limit) || !read_global(*script, "same", same) ||
            !read_global(*script, "other", other) || !read_global(*script, "free", free_mem) ||
            !read_global(*script, "used", used)) {
            write_cstr(err, err_cap, "memory globals are missing");
            return 1;
        }
        *vm_limit = script->getMemoryLimit();
        *vm_used = memory_sample.at_used;
        if (at_free_used != nullptr) {
            *at_free_used = memory_sample.at_free_used;
        }
        return 0;
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "script failed");
        return 1;
    }
}

extern "C" int ferroan_executor_memory_pair(const uint8_t *source, size_t len, int *first_base, int *second_base,
                                            int *first_after, int *second_after, int *first_reading,
                                            int *second_reading, char *err, size_t err_cap) {
    if (first_base == nullptr || second_base == nullptr || first_after == nullptr || second_after == nullptr ||
        first_reading == nullptr || second_reading == nullptr) {
        write_cstr(err, err_cap, "missing memory record");
        return 1;
    }
    try {
        std::string asset;
        if (compile_luau(source, len, asset, err, err_cap) != 0) {
            return 1;
        }
        Image image;
        if (open_image(asset, image, err, err_cap) != 0) {
            return 1;
        }
        auto first = start_script(image, err, err_cap);
        auto second = start_script(image, err, err_cap);
        if (!first || !second) {
            return 1;
        }
        *first_base = first->getUsedMemory();
        *second_base = second->getUsedMemory();
        if (finish_handler(*first, err, err_cap, true, Luau::LSLEvent::MovingStart) != 0) {
            return 1;
        }
        *first_after = first->getUsedMemory();
        if (finish_handler(*second, err, err_cap, true, Luau::LSLEvent::MovingEnd) != 0) {
            return 1;
        }
        *second_after = second->getUsedMemory();
        if (!read_global(*first, "reading", first_reading) || !read_global(*second, "reading", second_reading)) {
            write_cstr(err, err_cap, "memory globals are missing");
            return 1;
        }
        return 0;
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "script failed");
        return 1;
    }
}

extern "C" int ferroan_executor_memory_fault(const uint8_t *source, size_t len, int *seen, char *fault,
                                             size_t fault_cap, char *err, size_t err_cap) {
    if (seen == nullptr) {
        write_cstr(err, err_cap, "missing memory record");
        return 1;
    }
    try {
        std::string asset;
        if (compile_luau(source, len, asset, err, err_cap) != 0) {
            return 1;
        }
        Image image;
        if (open_image(asset, image, err, err_cap) != 0) {
            return 1;
        }
        ScriptConfig script_config;
        auto script = image.provisioner->instantiateScript(image.image, script_config);
        if (!script || !script->loadDefaultState()) {
            write_cstr(err, err_cap, "default state did not load");
            return 1;
        }
        int drove = drive_script(*script, fault, fault_cap);
        if (drove != 1) {
            write_cstr(err, err_cap, drove == 0 ? "script did not fault" : "script did not finish");
            return 1;
        }
        if (!read_global(*script, "seen", seen)) {
            *seen = -1;
        }
        return 0;
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "script failed");
        return 1;
    }
}

namespace {

// Last installed clock wins for the duration of one call. The mutex keeps a
// second call from stepping the same clock. This is not a watchdog thread.
struct StepClock {
    double clock = 0.0;
    double step = 0.0;
    static StepClock *current;

    static double read() {
        if (current == nullptr) {
            return 0.0;
        }
        current->clock += current->step;
        return current->clock;
    }
};

StepClock *StepClock::current = nullptr;

struct ClockUse {
    StepClock *previous = nullptr;
    StepClock clock;

    explicit ClockUse(double step) : previous(StepClock::current) {
        clock.step = step;
        StepClock::current = &clock;
    }

    ~ClockUse() { StepClock::current = previous; }

    ClockUse(const ClockUse &) = delete;
    ClockUse &operator=(const ClockUse &) = delete;
};

struct PrintRecord {
    std::string text;
    bool bad = false;
};

int capture_print(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0;
    }
    auto *record = static_cast<PrintRecord *>(script->getHostContext());
    if (record == nullptr || record->bad) {
        return 0;
    }
    if (lua_type(L, 1) != LUA_TSTRING) {
        record->bad = true;
        return 0;
    }
    size_t text_len = 0;
    const char *text = lua_tolstring(L, 1, &text_len);
    if (text == nullptr) {
        record->bad = true;
        return 0;
    }
    size_t extra = record->text.empty() ? 0 : 1;
    if (text_len > FERROAN_EXECUTOR_CHUNK_BYTES || record->text.size() + extra + text_len > 4096) {
        record->bad = true;
        return 0;
    }
    if (extra != 0) {
        record->text.push_back('\n');
    }
    record->text.append(text, text_len);
    return 0;
}

// A quanta script sees the memory functions too, the same bindings the
// default script and ordinary evaluation install.
void populate_print(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    lua_pushcfunction(L, capture_print, "capture_print");
    lua_setglobal(L, "print");
}

std::mutex &quanta_mutex() {
    static std::mutex mu;
    return mu;
}

// One live script. The clock accumulates across resumes of this script only.
// `record` is declared first so it outlives `script`, which holds its address.
struct QuantaSession {
    PrintRecord record;
    StepClock clock;
    double quanta = 0.0;
    int status = 0;
    bool ran = false;
    std::shared_ptr<Provisioner<Script>> provisioner;
    std::shared_ptr<IImage> image;
    std::shared_ptr<Script> script;
};

int copy_session_print(const QuantaSession *session, uint8_t *printed, size_t printed_cap, size_t *printed_len,
                       char *err, size_t err_cap) {
    if (session->record.bad) {
        write_cstr(err, err_cap, "print record is not a string");
        return 1;
    }
    *printed_len = session->record.text.size();
    if (printed == nullptr || session->record.text.size() > printed_cap) {
        write_cstr(err, err_cap, "print record exceeds the buffer");
        return 1;
    }
    if (!session->record.text.empty()) {
        std::memcpy(printed, session->record.text.data(), session->record.text.size());
    }
    return 0;
}

void session_flags(const QuantaSession *session, int *yield_due, int *handler_active, float *sleep_after) {
    if (yield_due != nullptr) {
        *yield_due = session->script->isYieldDue() ? 1 : 0;
    }
    if (handler_active != nullptr) {
        *handler_active = session->script->isHandlerActive() ? 1 : 0;
    }
    if (sleep_after != nullptr) {
        *sleep_after = session->script->getSleep();
    }
}

int step_session(QuantaSession *session, bool clear_sleep, char *err, size_t err_cap) {
    if (session->ran && session->status == static_cast<int>(HandlerRunStatus::Ok)) {
        write_cstr(err, err_cap, "script has finished");
        return 3;
    }
    if (clear_sleep) {
        session->script->setSleep(0.0f);
    }
    StepClock *previous = StepClock::current;
    StepClock::current = &session->clock;
    RunResult result;
    {
        RunWindow window(*session->script, session->quanta);
        result = session->script->resumeEventHandler();
    }
    StepClock::current = previous;
    session->ran = true;
    session->status = static_cast<int>(result.status);
    if (result.status == HandlerRunStatus::Fault) {
        const char *fault = session->script->getFaultString().c_str();
        if (fault == nullptr || fault[0] == '\0') {
            fault = "script faulted";
        }
        write_cstr(err, err_cap, fault);
        return 1;
    }
    return 0;
}

} // namespace

extern "C" int ferroan_executor_run_quanta(const uint8_t *source, size_t len, double clock_step, double quanta,
                                           int max_resumes, int *first_status, int *yield_due, int *handler_active,
                                           int *preemptions, int *resumes, float *sleep_after, uint8_t *printed,
                                           size_t printed_cap, size_t *printed_len, char *err, size_t err_cap) {
    if (resumes != nullptr) {
        *resumes = 0;
    }
    if (first_status == nullptr || yield_due == nullptr || handler_active == nullptr || preemptions == nullptr ||
        resumes == nullptr || sleep_after == nullptr || printed_len == nullptr) {
        write_cstr(err, err_cap, "missing quanta record");
        return 1;
    }
    if (source == nullptr && len != 0) {
        write_cstr(err, err_cap, "missing source");
        return 1;
    }
    if (len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        write_cstr(err, err_cap, "source exceeds the byte cap");
        return 1;
    }
    if (!std::isfinite(clock_step) || !std::isfinite(quanta) || clock_step < 0.0 || quanta <= 0.0) {
        write_cstr(err, err_cap, "clock is not finite");
        return 1;
    }
    if (max_resumes < 1) {
        write_cstr(err, err_cap, "quanta resume did not finish");
        return 2;
    }

    std::lock_guard<std::mutex> guard(quanta_mutex());
    ClockUse clock(clock_step);

    try {
        init_builtins();
        const char *text = source == nullptr ? "" : reinterpret_cast<const char *>(source);
        std::string asset = Luau::compileAssetOrThrow(std::string(text, len), 0);
        Luau::BytecodeHeader header;
        size_t bytecode_start = 0;
        if (!Luau::readBytecodeHeader(asset.data(), asset.size(), header, bytecode_start)) {
            write_cstr(err, err_cap, "asset header did not parse");
            return 1;
        }
        if (header.isLSL || header.apiVersion != 0) {
            write_cstr(err, err_cap, "asset header does not match the environment");
            return 1;
        }

        PrintRecord record;
        HostCallbacks callbacks;
        callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
        callbacks.quantaClockProvider = StepClock::read;
        callbacks.populateEnvironment = populate_print;
        auto provisioner = std::make_shared<Provisioner<Script>>(callbacks);
        auto environment = provisioner->createEnvironment(false, 0);
        if (!environment || environment->getBaseState() == nullptr) {
            write_cstr(err, err_cap, "script environment did not open");
            return 1;
        }

        ImageConfig image_config;
        image_config.asset = asset.data();
        image_config.assetSize = asset.size();
        image_config.name = "quanta";
        auto image = provisioner->buildImage(std::move(environment), image_config);
        if (!image || !image->isValid()) {
            const char *why = image ? image->getError().c_str() : "script image did not build";
            if (why == nullptr || why[0] == '\0') {
                why = "script image did not build";
            }
            write_cstr(err, err_cap, why);
            return 1;
        }

        ScriptConfig script_config;
        script_config.hostContext = &record;
        auto script = provisioner->instantiateScript(image, script_config);
        if (!script || !script->loadDefaultState()) {
            write_cstr(err, err_cap, "default state did not load");
            return 1;
        }

        // The first resume is the staged main. Later resumes zero the sleep
        // before the window, which is the pin's resumeToCompletion shape.
        // Neither call is lua_gc or luaSL_may_interrupt.
        int taken = 0;
        auto step = [&](RunResult &result) -> int {
            if (taken >= max_resumes) {
                *resumes = taken;
                write_cstr(err, err_cap, "quanta resume did not finish");
                return 2;
            }
            RunWindow window(*script, quanta);
            result = script->resumeEventHandler();
            taken += 1;
            *resumes = taken;
            return 0;
        };

        RunResult first;
        if (int capped = step(first)) {
            return capped;
        }
        *first_status = static_cast<int>(first.status);
        *yield_due = script->isYieldDue() ? 1 : 0;
        *handler_active = script->isHandlerActive() ? 1 : 0;

        int preempts = 0;
        RunResult result = first;
        while (result.status == HandlerRunStatus::Preempted) {
            script->setSleep(0.0f);
            if (int capped = step(result)) {
                *preemptions = preempts;
                return capped;
            }
            if (result.status == HandlerRunStatus::Preempted) {
                preempts += 1;
            }
        }
        *preemptions = preempts;
        if (result.status == HandlerRunStatus::Fault) {
            const char *fault = script->getFaultString().c_str();
            if (fault == nullptr || fault[0] == '\0') {
                fault = "script faulted";
            }
            write_cstr(err, err_cap, fault);
            return 1;
        }
        if (result.status != HandlerRunStatus::Ok) {
            write_cstr(err, err_cap, "script did not finish");
            return 1;
        }
        if (record.bad) {
            write_cstr(err, err_cap, "print record is not a string");
            return 1;
        }
        *sleep_after = script->getSleep();
        *printed_len = record.text.size();
        if (printed == nullptr || record.text.size() > printed_cap) {
            write_cstr(err, err_cap, "print record exceeds the buffer");
            return 1;
        }
        if (!record.text.empty()) {
            std::memcpy(printed, record.text.data(), record.text.size());
        }
        return 0;
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "script failed");
        return 1;
    }
}

extern "C" FerroanQuanta *ferroan_executor_quanta_open(const uint8_t *source, size_t len, double clock_step,
                                                       double quanta, int *status, int *yield_due, int *handler_active,
                                                       float *sleep_after, uint8_t *printed, size_t printed_cap,
                                                       size_t *printed_len, char *err, size_t err_cap) {
    if (status != nullptr) {
        *status = 0;
    }
    if (printed_len != nullptr) {
        *printed_len = 0;
    }
    if (status == nullptr || yield_due == nullptr || handler_active == nullptr || sleep_after == nullptr ||
        printed_len == nullptr) {
        write_cstr(err, err_cap, "missing quanta record");
        return nullptr;
    }
    if (source == nullptr && len != 0) {
        write_cstr(err, err_cap, "missing source");
        return nullptr;
    }
    if (len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        write_cstr(err, err_cap, "source exceeds the byte cap");
        return nullptr;
    }
    if (!std::isfinite(clock_step) || !std::isfinite(quanta) || clock_step < 0.0 || quanta <= 0.0) {
        write_cstr(err, err_cap, "clock is not finite");
        return nullptr;
    }

    std::lock_guard<std::mutex> guard(quanta_mutex());
    auto *session = new QuantaSession();
    session->clock.step = clock_step;
    session->quanta = quanta;
    try {
        init_builtins();
        const char *text = source == nullptr ? "" : reinterpret_cast<const char *>(source);
        std::string asset = Luau::compileAssetOrThrow(std::string(text, len), 0);
        Luau::BytecodeHeader header;
        size_t bytecode_start = 0;
        if (!Luau::readBytecodeHeader(asset.data(), asset.size(), header, bytecode_start)) {
            write_cstr(err, err_cap, "asset header did not parse");
            delete session;
            return nullptr;
        }
        if (header.isLSL || header.apiVersion != 0) {
            write_cstr(err, err_cap, "asset header does not match the environment");
            delete session;
            return nullptr;
        }
        HostCallbacks callbacks;
        callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
        callbacks.quantaClockProvider = StepClock::read;
        callbacks.populateEnvironment = populate_print;
        session->provisioner = std::make_shared<Provisioner<Script>>(callbacks);
        auto environment = session->provisioner->createEnvironment(false, 0);
        if (!environment || environment->getBaseState() == nullptr) {
            write_cstr(err, err_cap, "script environment did not open");
            delete session;
            return nullptr;
        }
        ImageConfig image_config;
        image_config.asset = asset.data();
        image_config.assetSize = asset.size();
        image_config.name = "quanta";
        session->image = session->provisioner->buildImage(std::move(environment), image_config);
        if (!session->image || !session->image->isValid()) {
            const char *why = session->image ? session->image->getError().c_str() : "script image did not build";
            if (why == nullptr || why[0] == '\0') {
                why = "script image did not build";
            }
            write_cstr(err, err_cap, why);
            delete session;
            return nullptr;
        }
        ScriptConfig script_config;
        script_config.hostContext = &session->record;
        session->script = session->provisioner->instantiateScript(session->image, script_config);
        if (!session->script || !session->script->loadDefaultState()) {
            write_cstr(err, err_cap, "default state did not load");
            delete session;
            return nullptr;
        }
        if (int code = step_session(session, false, err, err_cap)) {
            delete session;
            return nullptr;
        }
        *status = session->status;
        session_flags(session, yield_due, handler_active, sleep_after);
        if (copy_session_print(session, printed, printed_cap, printed_len, err, err_cap) != 0) {
            delete session;
            return nullptr;
        }
        return reinterpret_cast<FerroanQuanta *>(session);
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        delete session;
        return nullptr;
    } catch (...) {
        write_cstr(err, err_cap, "script failed");
        delete session;
        return nullptr;
    }
}

extern "C" int ferroan_executor_quanta_resume(FerroanQuanta *handle, int *status, int *yield_due, int *handler_active,
                                              float *sleep_after, uint8_t *printed, size_t printed_cap,
                                              size_t *printed_len, char *err, size_t err_cap) {
    if (printed_len != nullptr) {
        *printed_len = 0;
    }
    if (handle == nullptr || status == nullptr || yield_due == nullptr || handler_active == nullptr ||
        sleep_after == nullptr || printed_len == nullptr) {
        write_cstr(err, err_cap, "missing quanta record");
        return 1;
    }
    std::lock_guard<std::mutex> guard(quanta_mutex());
    auto *session = reinterpret_cast<QuantaSession *>(handle);
    // A preempted script is parked. The next slice clears that sleep, which is
    // the pin's resume shape, and runs one window. The caller can run a
    // different script between these calls.
    bool clear = session->ran && session->status == static_cast<int>(HandlerRunStatus::Preempted);
    int code = step_session(session, clear, err, err_cap);
    *status = session->status;
    session_flags(session, yield_due, handler_active, sleep_after);
    if (code != 0) {
        return code;
    }
    return copy_session_print(session, printed, printed_cap, printed_len, err, err_cap);
}

extern "C" void ferroan_executor_quanta_close(FerroanQuanta *handle) {
    if (handle == nullptr) {
        return;
    }
    std::lock_guard<std::mutex> guard(quanta_mutex());
    delete reinterpret_cast<QuantaSession *>(handle);
}
