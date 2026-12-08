// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later
//
// C++ shim over Linden's Executor. This is the D13 exception in D123.
// It is GPL-3.0-or-later and links the MIT engine. It does not go back
// into that tree. The Rust crate calls only the functions in
// ferroan_executor.h.
//
// The test-only conformance section ports code from Linden's SLua at
// a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1 (docs/REFERENCES.md):
// tests/SLConformance.test.cpp (the test closures and helpers) and
// VM/include/lyieldablemacros.h (the four yield status macros that
// section redefines). Those files carry the notice
// "This file is part of the Luau programming language and is licensed
// under MIT License; see LICENSE.txt for details", and the tree's
// LICENSE.txt copyright lines:
// Copyright (c) 2025 Linden Lab
// Copyright (c) 2019-2026 Roblox Corporation
// Copyright (c) 1994–2019 Lua.org, PUC-Rio.
// The licence text ships at licenses/slua-MIT.txt; NOTICE.md records
// the port. The ported sections keep their upstream notice at the
// section header below.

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
#include "Luau/Common.h"
#include "Luau/Compiler.h"
#include "Luau/Executor.h"
#include "Luau/LSLBuiltins.h"
#include "Luau/Script.h"

#include <chrono>
#include <cmath>
#include <cstddef>
#include <cstdint>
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
// functions and the region clock pair, the same bindings the default-script
// run installs beside the sleep.
void populate_start(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    register_start_say(L, "ll");
    register_start_say(L, "llcompat");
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
    for (int slice = 0; slice < kRegionStartSlices; slice += 1) {
        // A sleep the host has not served parks the script: beginRunWindow
        // requires the sleep to have been served, so resuming here would be
        // the host's bug, not the script's.
        if (script->getSleep() > 0.0f) {
            out.sleep = script->getSleep();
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
            } else {
                out.finished = true;
                return 0;
            }
            if (event != Luau::LSLEvent::Changed) {
                const uint64_t bit = Luau::lslEventBit(event);
                if ((script->getEventHandlers() & bit) == 0) {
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
    }
    // The cap stopped the drive. Say whether work is left, and report a
    // sleep the last slice set: the sleep check at the top of each slice
    // would have parked it, but the cap ended the loop first.
    out.sleep = script->getSleep();
    out.more = script->isHandlerActive() || script->isStateChangePending() ||
               (script->getCurrentEvents() &
                   (Luau::LSLEventBit::StateExit | Luau::LSLEventBit::StateEntry)) != 0 ||
               (session.changed_owed && session.has_changed);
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
                                                       char *err, size_t err_cap) {
    if (says_len == nullptr || truncated == nullptr || trunc_says == nullptr || trunc_bytes == nullptr ||
        trunc_observed == nullptr || queued_state_entry == nullptr || queued_changed == nullptr ||
        ran_state_entry == nullptr || ran_changed == nullptr || sleep == nullptr || finished == nullptr) {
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
                                                char *err, size_t err_cap) {
    if (handle == nullptr || says_len == nullptr || truncated == nullptr || trunc_says == nullptr ||
        trunc_bytes == nullptr || trunc_observed == nullptr || queued_state_entry == nullptr ||
        queued_changed == nullptr || ran_state_entry == nullptr || ran_changed == nullptr ||
        sleep == nullptr || finished == nullptr) {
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

// ---------------------------------------------------------------------------
// Test-only conformance host (P4.28a1).
//
// The functions in this section are ported from tests/SLConformance.test.cpp
// in Linden's SLua at a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1, and the four
// yield status macros redefined below from that tree's
// VM/include/lyieldablemacros.h at the same revision. Those files' notice:
// "This file is part of the Luau programming language and is licensed under
// MIT License; see LICENSE.txt for details". The tree is MIT, named by its
// LICENSE.txt (the copyright lines are in the file header; NOTICE.md). These
// run only for the conformance cases of
// the Phase 4 plan's conformance paragraph, on Ferroan's Executor host
// through this shim, and are not part of the region host. The build defines
// FERROAN_CONFORMANCE only for the crate's `conformance` feature, so the
// default library carries neither this section nor the entry point.
// ---------------------------------------------------------------------------
#ifdef FERROAN_CONFORMANCE
// The yieldable closure framework and the ruleset builder, both public
// headers of the pinned tree (VM/include). They carry the P4.28a4 Lyieldable
// and llparticle cases' test-only code below.
#include "llruleset_builder.h"
#include "lyieldablemacros.h"

// The pinned macros read the thread's status field directly, `(L)->status`,
// which needs the complete lua_State of the VM-internal lstate.h
// (SLConformance.test.cpp 26). The shim does not include VM internals, so
// the four status-touching macros are redefined below to read the same
// field through the engine's public lua_status (lua.h 363, whose body is
// `return L->status;`, lapi.cpp 1348-1351). Every other line of the four
// bodies is the pinned header's own. The closures copied below call the
// macros by name and stay byte-identical to the pinned file.
#undef YIELD_STATUS_CHECK
#define YIELD_STATUS_CHECK(L)                                                       \
    if (lua_status(L) != LUA_YIELD && lua_status(L) != LUA_BREAK)                   \
        _yieldable_slots.badStatus()

#undef YIELD_CHECK
#define YIELD_CHECK(L, phase_name, reason)                                          \
    do                                                                              \
    {                                                                               \
        (_yieldable_phase) = Phase::phase_name;                                     \
        if (lua_status(L) == LUA_OK)                                                \
        {                                                                           \
            void (*_yc_int)(lua_State *, int) =                                     \
                Luau::opaque_load(&_yieldable_slots.callbacks->interrupt);          \
            if (LUAU_LIKELY(!!_yc_int))                                             \
                _yc_int((L), (reason));                                             \
        }                                                                           \
        if (lua_status(L) != LUA_OK)                                                \
        {                                                                           \
            YIELD_STATUS_CHECK(L);                                                  \
            _yieldable_slots.flushForYield(true);                                   \
            return _yieldable_on_yield();                                           \
        }                                                                           \
    _yieldable_label_##phase_name: ;                                                \
    } while (0)

#undef YIELD_CALL
#define YIELD_CALL(L, nargs, nresults, phase_name)                                  \
    do                                                                              \
    {                                                                               \
        (_yieldable_phase) = Phase::phase_name;                                     \
        lua_call(L, nargs, nresults);                                               \
        if (lua_status(L) != LUA_OK)                                                \
        {                                                                           \
            YIELD_STATUS_CHECK(L);                                                  \
            _yieldable_slots.flushForYield(false);                                  \
            return _yieldable_on_yield();                                           \
        }                                                                           \
    _yieldable_label_##phase_name: ;                                                \
    } while (0)

#undef YIELD_HELPER
#define YIELD_HELPER(L, phase_name, ...)                                            \
    do                                                                              \
    {                                                                               \
        (_yieldable_phase) = Phase::phase_name;                                     \
    _yieldable_label_##phase_name:                                                  \
        __VA_ARGS__;                                                                \
        if (lua_status(L) != LUA_OK)                                                \
        {                                                                           \
            YIELD_STATUS_CHECK(L);                                                  \
            return _yieldable_on_yield();                                           \
        }                                                                           \
    } while (0)

namespace {

struct ConformanceRecord {
    std::string result;
    bool have_result = false;
    // The caller's result buffer size. The recorded value is copied only when
    // its length does not pass it; `result_len` then keeps the full length
    // for the limit readout and `overflow` marks that the copy was refused.
    size_t result_cap = 0;
    size_t result_len = 0;
    bool overflow = false;
};

// The conformance host runs the script above the engine's 128 KiB default.
// The bare VM ran these scripts with no limit, and the conformance paragraph
// gives a no-limit script the limit its test used through the script's limit
// setter. The engine's public setMemoryLimit only lowers (it refuses a value
// above the current limit, Script.cpp 1163-1172), so the raised limit is the
// host-configured one: instantiateScript keeps whatever ScriptConfig carries,
// and a first load keeps it. Measured on this host: slfunctions.lua, the
// largest of the corpus, returns OK at 320 KiB and faults at 256 KiB, so 512
// KiB is the next power of two above the peak with room over it. The engine's
// allocation callback enforces this limit only inside the engine's execution
// scopes, which the direct resume does not enter, so the shim enforces it
// itself around the resume loop with ConformanceMemoryGuard below: a script
// past the limit is refused at the allocating growth, and the row sees the
// refusal on its limit id.
const int kConformanceMemoryLimit = 512 * 1024;

// lua_test_integer, SLConformance.test.cpp 138-145. Nothing in Lua-land can
// make an integer, so the conformance scripts get this helper. It takes a
// number, or a decimal string for values a double can't hold. The pin casts
// the number straight to int64, which is undefined for a nonfinite value or
// one whose truncated result is outside the destination range; this port
// refuses those values as a script error and keeps the pinned result for
// every input the cast is defined on.
int conformance_integer(lua_State *L) {
    if (lua_type(L, 1) == LUA_TSTRING) {
        lua_pushinteger64(L, strtoll(lua_tostring(L, 1), nullptr, 10));
    } else {
        // A double converts to int64 when it is finite and truncates inside
        // the range: -2^63 <= x < 2^63. Both bounds are exact as doubles,
        // and the NaN comparisons are false, so this also refuses NaN and
        // both infinities.
        double number = luaL_checknumber(L, 1);
        if (!(number >= -9223372036854775808.0 && number < 9223372036854775808.0)) {
            luaL_error(L, "integer: the value is not representable as a 64-bit integer");
        }
        lua_pushinteger64(L, static_cast<int64_t>(number));
    }
    return 1;
}

// lua_collectgarbage, SLConformance.test.cpp 147-171.
int conformance_collectgarbage(lua_State *L) {
    static const char *const opts[] = {"stop",
                                       "restart",
                                       "collect",
                                       "count",
                                       "isrunning",
                                       "step",
                                       "setgoal",
                                       "setstepmul",
                                       "setstepsize",
                                       nullptr};
    static const int optsnum[] = {LUA_GCSTOP,
                                  LUA_GCRESTART,
                                  LUA_GCCOLLECT,
                                  LUA_GCCOUNT,
                                  LUA_GCISRUNNING,
                                  LUA_GCSTEP,
                                  LUA_GCSETGOAL,
                                  LUA_GCSETSTEPMUL,
                                  LUA_GCSETSTEPSIZE};

    int o = luaL_checkoption(L, 1, "collect", opts);
    int ex = luaL_optinteger(L, 2, 0);
    int res = lua_gc(L, optsnum[o], ex);
    switch (optsnum[o]) {
    case LUA_GCSTEP:
    case LUA_GCISRUNNING: {
        lua_pushboolean(L, res);
        return 1;
    }
    default: {
        lua_pushnumber(L, res);
        return 1;
    }
    }
}

// give_uuid, SLConformance.test.cpp 362-371. The doctest REQUIRE lines become
// script errors, so a check that fails faults the case with a readable
// message instead of ending the process.
int give_uuid(lua_State *L) {
    luaSL_pushuuidstring(L, "12345678-9abc-def0-1234-56789abcdef0");
    bool compressed = false;
    const char *uuid = luaSL_checkuuid(L, -1, &compressed);
    if (!compressed) {
        luaL_error(L, "give_uuid: the pushed uuid is not compressed");
    }
    // Check the in-memory form of the UUID
    if (std::memcmp(uuid, "\x12\x34\x56\x78\x9a\xbc\xde\xf0\x12\x34\x56\x78\x9a\xbc\xde\xf0", 16) != 0) {
        luaL_error(L, "give_uuid: the pushed uuid has the wrong in-memory form");
    }
    return 1;
}

// give_quaternion, SLConformance.test.cpp 381-385.
int give_quaternion(lua_State *L) {
    luaSL_pushquaternion(L, 1.0, 2.0, 3.0, 4.0);
    return 1;
}

// ---------------------------------------------------------------------------
// P4.28a4: the event, timer and prim cases.
//
// The five cases below register, in the test-only part of the shim, what
// each case's setup registers on the bare VM (tests/SLConformance.test.cpp):
// the LLEvents case (1076) the breaker global, the event registration
// callback that refuses "disallowed" (1082-1089) and the AdjustDamage stub
// (1071-1074, 1091); the LLTimers case (1097) the breaker global and the
// setclock, getclock and get_last_interval globals (1102-1124) with the
// clock provider and the timer event callback; the Lyieldable case (1740)
// the yieldable closures (1374-1627, 1729-1739) and their registration
// (1741-1768); the llprim case (1155) the SetLinkPrimitiveParamsFast stub
// (1140-1153, 1157); and the llparticle case (1836) serialize_particles
// (1826-1833, 1837-1867). The interrupt-between-handlers case (1161) and
// LyieldableCheck (1774) stay on P4.28b: the first drives the run through
// the bare VM's yield hook, and the second replaces
// lua_callbacks(L)->interrupt (1812), which on the Executor is
// Script::interruptHandler (Script.cpp 177).
//
// The Executor's openVM runs luaopen_sl with expose_internal_funcs false
// (Executor/src/Executor.cpp 102), so its LLEvents and LLTimers metatables
// carry no _handleEvent or _tick (lllevents.cpp 752-756, llltimers.cpp
// 748-752). The bare VM opens the library with the flag true (245), and the
// LLEvents and LLTimers scripts call both. The two cases below re-open the
// sl library with the engine's own public luaopen_sl and the flag true, the
// same pull runConformance makes: it re-creates the module tables and
// re-pins the two metatables with the internal functions exposed, before
// the sandbox and the GC fixing openVM runs after the populate callback.
//
// The pin keeps the LLTimers clock and the Lyieldable ABI version in file
// statics. This port keeps them thread-local: the conformance host runs one
// script per VM on the calling thread, and two ScriptThreads could run the
// same case at the same time. Everything the callbacks read runs on the
// script thread that opened the environment.
// ---------------------------------------------------------------------------

// The AdjustDamage stub, SLConformance.test.cpp 1071-1074, copied as
// shipped. DetectedEvent:adjustDamage routes through ll.AdjustDamage
// (lllevents.cpp 71-82).
static const luaL_Reg test_ll_events_lib[] = {
    {"AdjustDamage", [](lua_State *L) { return 0; }},
    {nullptr, nullptr}};

// eventHandlerRegistrationCb, 1082-1089: reject any attempt to work with an
// event named "disallowed", allow everything else. The bare VM's setup
// writes it on the SL VM state; the Executor copies HostCallbacks' field
// into the script's runtime state (Script.cpp 133), the same field
// lllevents.cpp 265 and 315 consult.
bool conformance_event_registration(lua_State *, const char *event_name, bool) {
    if (!std::strcmp(event_name, "disallowed")) {
        // reject any attempt to work with an event named "disallowed".
        return false;
    }
    return true;
}

// The LLTimers clock and the last interval, 1094-1095, thread-local for the
// reason the section header gives. The pinned case resets both before each
// run (1099-1100); the entry below does the same.
thread_local double conformance_test_clock_time = 0.0;
thread_local double conformance_last_timer_interval = -1.0;

// setclock and getclock, 1108-1116, copied as shipped.
int conformance_setclock(lua_State *L) {
    conformance_test_clock_time = luaL_checknumber(L, 1);
    return 0;
}

int conformance_getclock(lua_State *L) {
    lua_pushnumber(L, conformance_test_clock_time);
    return 1;
}

// get_last_interval, 1118-1123, copied as shipped.
int conformance_get_last_interval(lua_State *L) {
    lua_pushnumber(L, conformance_last_timer_interval);
    return 1;
}

// The clock provider and the timer event callback, 1118-1123's setup. The
// pinned setup writes performanceClockProvider, clockProvider and
// setTimerEventCb on the SL VM state; the Executor copies the same three
// from HostCallbacks into the script's runtime state (Script.cpp 129-133).
double conformance_timer_clock(lua_State *) {
    return conformance_test_clock_time;
}

void conformance_timer_event(lua_State *, double interval) {
    // In real usage, this would schedule a timer event.
    // For tests, we manually call _tick() and capture the interval.
    conformance_last_timer_interval = interval;
}

// The ABI version the test yieldables write and answer with, so a test can
// move it between persisting and unpersisting, 1374-1376, thread-local for
// the reason the section header gives. The pinned Lyieldable setup resets
// it to 0 before registering (1742).
thread_local uint8_t conformance_test_abi_version = 0;

// Checked 32-bit arithmetic for the copied yieldable helpers (P4.28a4
// third re-review). The pinned test code adds script values with plain `+=`
// and `+` on int32_t (SLConformance.test.cpp 1378-1431 and 1433-1470):
// lua_Integer is `int` at this pin (lua.h 188), so a callback result that
// pushes the accumulator past the int32 range, or a start/count pair whose
// sum leaves it, is undefined behavior in C++ — and the helpers run on
// Ferroan's script thread, where UB is not acceptable. The port keeps the
// pinned shape and refuses an unrepresentable value as a script error
// instead, through the same path the section's own helpers use
// (conformance_integer's luaL_error). The loop increments are guarded for
// the same reason: `++i` past INT32_MAX is undefined even when the range
// itself is representable.
int32_t conformance_checked_add(lua_State *L, int32_t a, int32_t b) {
    int64_t sum = static_cast<int64_t>(a) + static_cast<int64_t>(b);
    if (sum < INT32_MIN || sum > INT32_MAX) {
        luaL_error(L, "yieldable sum overflowed 32 bits");
    }
    return static_cast<int32_t>(sum);
}

int32_t conformance_checked_range_end(lua_State *L, int32_t start, int32_t count) {
    int64_t end = static_cast<int64_t>(start) + static_cast<int64_t>(count);
    if (end < INT32_MIN || end > INT32_MAX) {
        luaL_error(L, "yieldable range end overflowed 32 bits");
    }
    return static_cast<int32_t>(end);
}

// Yieldable C function test using lyieldable.h framework.
// Takes a callback and a count n, calls callback(i) for i=1..n,
// accumulates return values and returns the sum, 1378-1431, copied as
// shipped except the accumulation and the loop increment, which the
// checked helpers above make defined (P4.28a4 third re-review).
DEFINE_YIELDABLE(test_yieldable_sum, conformance_test_abi_version)
{
    YIELDABLE_RETURNS_DEFAULT;

    // If you want to be able to yield at this function call level,
    // you need to define names for all the places you might yield.
    // So we know where to jump to when we resume.
    enum class Phase : uint8_t {
        DEFAULT = 0,
        CALL_CALLBACK = 1,
    };

    // All slots must be finalized before we do any init code.
    SlotManager slots(L, is_init, abi_version);

    // Phase storage is explicit
    DEFINE_SLOT(Phase, phase, Phase::DEFAULT);
    DEFINE_SLOT(int32_t, i, 1);
    DEFINE_SLOT(int32_t, n, 0);
    DEFINE_SLOT(int32_t, accumulator, 0);

    slots.finalize();

    // Args always start at position 2.
    if (is_init)
    {
        luaL_checktype(L, 2, LUA_TFUNCTION);
        n = luaL_checkinteger(L, 3);
    }

    // Denotes where we can actually begin yielding. Any setup should be
    // done by this point.
    YIELD_DISPATCH_BEGIN(phase, slots);
    YIELD_DISPATCH(CALL_CALLBACK);
    YIELD_DISPATCH_END();

    for (; i <= n;)
    {
        // Push callback and argument
        lua_pushvalue(L, 2);
        lua_pushinteger(L, i);
        YIELD_CALL(L, 1, 1, CALL_CALLBACK);
        // Accumulate the return value
        accumulator = conformance_checked_add(L, accumulator, lua_tointeger(L, -1));
        lua_pop(L, 1);
        // The increment past the last iteration overflows at n ==
        // INT32_MAX; the loop ends there with the whole range run
        // (P4.28a4 third re-review).
        if (i == INT32_MAX)
        {
            break;
        }
        ++i;
    }

    lua_pushinteger(L, accumulator);
    return 1;
}

// Helper function with chained SlotManager. Calls callback(i) for
// i=start..start+count-1, accumulates results into the parent's accumulator
// slot (passed by reference), 1433-1470, copied as shipped except the range
// end and the accumulation, which the checked helpers make defined (P4.28a4
// third re-review). The loop increment cannot overflow once the range end is
// checked: i < end <= INT32_MAX keeps ++i inside the type.
static void test_yieldable_inner(lua_State *L, SlotManager &parentSlots, int32_t &accumulator) {
    YIELDABLE_RETURNS_VOID;
    enum class Phase : uint8_t {
        DEFAULT = 0,
        CALL_CALLBACK = 1,
    };

    SlotManager slots(parentSlots);
    DEFINE_SLOT(Phase, phase, Phase::DEFAULT);
    DEFINE_SLOT(int32_t, i, 0);
    DEFINE_SLOT(int32_t, end, 0);
    slots.finalize();

    if (slots.isInit()) {
        // Args: [2: callback] [3: start] [4: count]
        i = luaL_checkinteger(L, 3);
        end = conformance_checked_range_end(L, i, luaL_checkinteger(L, 4));
    }

    YIELD_DISPATCH_BEGIN(phase, slots);
    YIELD_DISPATCH(CALL_CALLBACK);
    YIELD_DISPATCH_END();

    for (; i < end; ++i) {
        lua_pushvalue(L, 2);
        lua_pushinteger(L, i);
        YIELD_CALL(L, 1, 1, CALL_CALLBACK);
        accumulator = conformance_checked_add(L, accumulator, lua_tointeger(L, -1));
        lua_pop(L, 1);
    }
}

// Outer yieldable function that delegates to test_yieldable_inner.
// Takes (callback, start, count) and returns accumulated sum.
// Calls callback(0) first (a yieldable call in the parent) before
// delegating to the helper — this proves that slots.isInit() in the
// helper returns true even when the parent has already yielded & resumed,
// 1472-1509, copied as shipped.
DEFINE_YIELDABLE(test_yieldable_chained, conformance_test_abi_version)
{
    YIELDABLE_RETURNS_DEFAULT;
    enum class Phase : uint8_t {
        DEFAULT = 0,
        PRE_CALL = 1,
        HELPER_CALL = 2,
    };

    SlotManager slots(L, is_init, abi_version);
    DEFINE_SLOT(Phase, phase, Phase::DEFAULT);
    DEFINE_SLOT(int32_t, accumulator, 0);
    slots.finalize();

    YIELD_DISPATCH_BEGIN(phase, slots);
    YIELD_DISPATCH(PRE_CALL);
    YIELD_DISPATCH(HELPER_CALL);
    YIELD_DISPATCH_END();

    // Call callback(0) in the parent before entering the helper.
    // The result is added to accumulator, but callback(0) typically
    // returns 0 so it doesn't affect the sum.
    lua_pushvalue(L, 2);
    lua_pushinteger(L, 0);
    YIELD_CALL(L, 1, 1, PRE_CALL);
    accumulator = conformance_checked_add(L, accumulator, lua_tointeger(L, -1));
    lua_pop(L, 1);

    YIELD_HELPER(L, HELPER_CALL, test_yieldable_inner(L, slots, accumulator));

    lua_pushinteger(L, accumulator);
    return 1;
}

// The recursion depth bound for the copied recursive yieldable helper
// (P4.28a4 third re-review self-review; the nested-chain budget and the
// per-frame release are the fix-check review's). test_yieldable_recursive_sum
// recurses once per
// unit of n — a direct C++ call whose frame chain the deadline hook
// cannot cut (the hook fires at VM safepoints, and the frames between
// resumes are C++) — and a script passing a large count drives the
// script thread's stack to a fault, a process abort rather than a
// reported limit. The per-chain check refuses a count past
// kConformanceRecursionDepthLimit at the read every level's isInit()
// makes. That check alone does not bound the stack: a callback at a
// chain's bottom can start another full chain, the engine's own
// C-call-depth check (nCcalls against LUAI_MAXCCALLS, 200) allows far
// more nesting than the stack holds, and the fix-check review's probe —
// eight nested 1,024-count chains under one pcall — overflowed the
// script thread's stack and aborted the process, where four completed.
// The second bound therefore counts the run's live helper frames: every
// frame instance joins the run-wide counter when its
// ConformanceRecursionFrame guard constructs it, before the frame
// descends, and the instance that would push the run past
// kConformanceRecursionFrameBudget is refused. The guard releases the
// frame on every return path a C++ frame takes — the yield paths
// included, which return through the copied macros — so a chain that
// completes releases its frames and any number of sequential in-limit
// chains fit. Only an error longjmp skips the release, and that
// over-counts live frames rather than under-counting, so the count never
// lets a frame past the budget; the entry resets it per run. The budget
// is one full in-limit chain's frames — a chain of n descends n + 1
// levels, its count down to 1 and the n = 0 sentinel — so the worst case
// never passes the one the per-chain check already allows. The flag
// records the hit for the entry, which reports it through
// script.conformance-recursion-depth even when the script catches the
// error, as the memory bound does. The state is thread-local like the
// section's other conformance statics: the helper runs on the thread
// resuming the VM, which is the script thread calling the entry, and two
// script threads can run a case at once. The corpus's deepest recursion
// is 10 (lyieldable.luau), a hundredfold under the bound; 1,025 frames
// at a few hundred bytes each stay far inside the script thread's stack
// on every platform CI builds.
const int32_t kConformanceRecursionDepthLimit = 1024;
// One full in-limit chain: a count of kConformanceRecursionDepthLimit
// descends that many levels plus the n = 0 sentinel (comment above).
const int32_t kConformanceRecursionFrameBudget = kConformanceRecursionDepthLimit + 1;
const char kConformanceRecursionBoundMessage[] = "yieldable recursion exceeds the depth bound";
thread_local int32_t conformance_recursion_depth_hit = 0;
thread_local int32_t conformance_live_recursion_frames = 0;

// The per-chain count check at the level's isInit() read (comment above).
void conformance_check_recursion(lua_State *L, int32_t n) {
    if (n > kConformanceRecursionDepthLimit) {
        conformance_recursion_depth_hit = n;
        luaL_error(L, kConformanceRecursionBoundMessage);
    }
}

// The run-wide live-frame budget as a per-frame guard (comment above): the
// constructor joins this frame instance to the run's count, refusing the
// instance that would push the run past the budget before the frame
// descends, and the destructor releases it on every return path a C++
// frame takes — the yield paths included, which return through the copied
// macros. An error longjmp skips the destructor, so after a caught script
// error the count over-counts live frames rather than under-counting, and
// the entry resets it per run. The count belongs to one frame instance:
// the copy operations are deleted.
struct ConformanceRecursionFrame {
    ConformanceRecursionFrame(lua_State *lua) {
        if (conformance_live_recursion_frames >= kConformanceRecursionFrameBudget) {
            conformance_recursion_depth_hit = conformance_live_recursion_frames + 1;
            luaL_error(lua, kConformanceRecursionBoundMessage);
        }
        ++conformance_live_recursion_frames;
    }
    ~ConformanceRecursionFrame() { --conformance_live_recursion_frames; }
    ConformanceRecursionFrame(const ConformanceRecursionFrame &) = delete;
    ConformanceRecursionFrame &operator=(const ConformanceRecursionFrame &) = delete;
};

// Recursive helper: calls callback(n), accumulates result, then recurses
// with n-1. Stack layout: [1: nil/buf] [2: callback] [3: n],
// 1511-1553, copied as shipped except the depth bound the function above
// adds: the per-chain count at the read, and the run-wide live-frame
// guard the frame carries (P4.28a4 third re-review self-review; the
// nested-chain budget and the per-frame release are the fix-check
// review's).
static void test_yieldable_recursive_sum(lua_State *L, SlotManager &parentSlots, int32_t &accumulator) {
    YIELDABLE_RETURNS_VOID;
    enum class Phase : uint8_t {
        DEFAULT = 0,
        CALL_CALLBACK = 1,
        RECURSE = 2,
    };

    SlotManager slots(parentSlots);
    DEFINE_SLOT(Phase, phase, Phase::DEFAULT);
    DEFINE_SLOT(int32_t, n, 0);
    slots.finalize();

    if (slots.isInit()) {
        n = luaL_checkinteger(L, 3);
        // The per-chain count before the first descent (P4.28a4 third
        // re-review self-review; the comment above gives the gap).
        conformance_check_recursion(L, n);
    }
    // The run-wide live-frame budget: this frame instance joins the count
    // before any descent, and the guard releases it on every return path
    // the copied macros take (the guard type's comment). It sits before
    // the dispatch switch so a resumed instance — rebuilt here with its
    // slots restored, isInit() false — joins the count again exactly
    // once, as its own instance.
    ConformanceRecursionFrame recursion_guard(L);

    YIELD_DISPATCH_BEGIN(phase, slots);
    YIELD_DISPATCH(CALL_CALLBACK);
    YIELD_DISPATCH(RECURSE);
    YIELD_DISPATCH_END();

    if (n > 0) {
        // Call callback(n) — callback is at position 2
        lua_pushvalue(L, 2);
        lua_pushinteger(L, n);
        YIELD_CALL(L, 1, 1, CALL_CALLBACK);
        accumulator = conformance_checked_add(L, accumulator, lua_tointeger(L, -1));
        lua_pop(L, 1);

        // Recurse with n-1
        lua_pushinteger(L, n - 1);
        lua_replace(L, 3);
        YIELD_HELPER(L, RECURSE, test_yieldable_recursive_sum(L, slots, accumulator));
    }
}

// Outer yieldable: takes (callback, n), returns sum of callback(i) for
// i=n..1, 1555-1577, copied as shipped.
DEFINE_YIELDABLE(test_yieldable_recursive, 0)
{
    YIELDABLE_RETURNS_DEFAULT;
    enum class Phase : uint8_t {
        DEFAULT = 0,
        HELPER_CALL = 1,
    };

    SlotManager slots(L, is_init, abi_version);
    DEFINE_SLOT(Phase, phase, Phase::DEFAULT);
    DEFINE_SLOT(int32_t, accumulator, 0);
    slots.finalize();

    YIELD_DISPATCH_BEGIN(phase, slots);
    YIELD_DISPATCH(HELPER_CALL);
    YIELD_DISPATCH_END();

    YIELD_HELPER(L, HELPER_CALL, test_yieldable_recursive_sum(L, slots, accumulator));

    lua_pushinteger(L, accumulator);
    return 1;
}

// A slot wide enough that two of them across a chain overflow the uint16
// region offsets. finalize has to refuse the layout, 1579-1583, copied as
// shipped.
struct YieldPad {
    char bytes[40000];
};

static void test_yieldable_wide_inner(lua_State *L, SlotManager &parentSlots) {
    YIELDABLE_RETURNS_VOID;
    enum class Phase : uint8_t {
        DEFAULT = 0,
    };

    SlotManager slots(parentSlots);
    DEFINE_SLOT(Phase, phase, Phase::DEFAULT);
    DEFINE_SLOT(YieldPad, pad, {});
    slots.finalize();

    YIELD_DISPATCH_BEGIN(phase, slots);
    YIELD_DISPATCH_END();
}

DEFINE_YIELDABLE(test_yieldable_wide, 0)
{
    YIELDABLE_RETURNS_DEFAULT;
    enum class Phase : uint8_t {
        DEFAULT = 0,
        HELPER_CALL = 1,
    };

    SlotManager slots(L, is_init, abi_version);
    DEFINE_SLOT(Phase, phase, Phase::DEFAULT);
    DEFINE_SLOT(YieldPad, pad, {});
    slots.finalize();

    YIELD_DISPATCH_BEGIN(phase, slots);
    YIELD_DISPATCH(HELPER_CALL);
    YIELD_DISPATCH_END();

    YIELD_HELPER(L, HELPER_CALL, test_yieldable_wide_inner(L, slots));

    lua_pushboolean(L, true);
    return 1;
}

// Runs test_yieldable_sum's continuation over hand-built yield state bytes:
// (bytes, callback, n, pending callback result) -> whatever the resume
// returns, 1729-1739, copied as shipped. The length comes from the script's
// own string; SlotManager::finalize bounds every region it reads and the
// engine refuses a corrupt buffer, which the script's assertions check.
static int call_test_sum_k(lua_State *L) {
    size_t len;
    const char *bytes = luaL_checklstring(L, 1, &len);
    void *buffer = lua_newuserdatatagged(L, len, UTAG_YIELD_STATE);
    std::memcpy(buffer, bytes, len);
    lua_replace(L, 1);
    return test_yieldable_sum_k(L, 0);
}

// set_test_abi_version, 1757-1765, copied as shipped.
int conformance_set_test_abi_version(lua_State *L) {
    conformance_test_abi_version = (uint8_t)luaL_checkinteger(L, 1);
    return 0;
}

// The SetLinkPrimitiveParamsFast stub, 1140-1153, copied as shipped.
static const luaL_Reg test_ll_prim_lib[] = {
    // llprim.ParamSetter:apply() routes through this on the base globals.
    // We capture its args into Lua globals so the test can verify them.
    {"SetLinkPrimitiveParamsFast", [](lua_State *L) {
         luaL_checkinteger(L, 1);
         luaL_checktype(L, 2, LUA_TTABLE);
         lua_pushvalue(L, 1);
         lua_setglobal(L, "captured_apply_link");
         lua_pushvalue(L, 2);
         lua_setglobal(L, "captured_apply_rules");
         return 0;
     }},
    {nullptr, nullptr}};

// The llparticle descriptor tables and builder, 1837-1852, copied as
// shipped. The builder's pointer has process lifetime, as
// llruleset_builder.h says, and the names are interned into each VM by
// slua_ruleset_fix_names during that VM's setup.
static const RulesetParamDescriptor kConformanceParticleDescs[] = {
    {"flags", 'i', 0},
    {"color_begin", 'v', 1},
    {"alpha_begin", 'f', 2},
    {"burst_rate", 'f', 13},
};
static const RulesetFlagDescriptor kConformanceParticleFlagDescs[] = {
    {"color_interp", 0x1, 0},
    {"scale_interp", 0x2, 0},
    {"bounce", 0x4, 0},
    {"emissive", 0x100, 0},
};

RulesetBuilderDef *conformance_particle_def() {
    static RulesetBuilderDef *def = [] {
        auto *d = ruleset_builder_def_build(kConformanceParticleDescs, std::size(kConformanceParticleDescs));
        ruleset_builder_def_add_flags(d, kConformanceParticleFlagDescs, std::size(kConformanceParticleFlagDescs));
        return d;
    }();
    return def;
}

// Expose fn as a global with def as upvalue 1, registerRulesetTestFn,
// 1826-1833, copied as shipped.
static void register_ruleset_test_fn(lua_State *L, const char *name, lua_CFunction fn,
                                     const RulesetBuilderDef *def) {
    lua_pushlightuserdata(L, (void *)def);
    lua_pushcclosurek(L, fn, name, 1, nullptr);
    lua_setglobal(L, name);
}

// The serialize_particles body, 1861-1865, copied as shipped.
int conformance_serialize_particles(lua_State *L) {
    const auto *def = (const RulesetBuilderDef *)lua_tolightuserdata(L, lua_upvalueindex(1));
    slua_ruleset_serialize(L, 1, def);
    return 1;
}

// The conformance environment. The bare VM opens the libraries, then calls
// luaSL_set_constant_globals, then registers collectgarbage and integer
// before the chunk; the test library helpers come from luaopen_ll's testing
// flag, the same pull CLI/src/Harness.cpp makes. The Executor's openVM runs
// before this callback, and loadDefaultState leaves LLEvents and LLTimers to
// the Executor. The shim does not set GL->userdata.
// expose_sl_internals re-opens the sl library with the engine's public
// luaopen_sl and its expose_internal_funcs flag true, for the P4.28a4
// LLEvents and LLTimers cases, whose scripts call _handleEvent and _tick.
// luaopen_sl balances its own stack and leaves nothing to pop (llsl.cpp
// 1876-1877); the bare VM and openVM both call it without a pop (245,
// Executor.cpp 102).
void populate_conformance_core(IEnvironment &, lua_State *L, bool expose_sl_internals) {
    // P4.28a3: the Executor's environment withholds two things the bare VM's
    // luaL_openlibs gives every conformance script, and the require and Ares
    // cases read both. open_safe_libs nils getfenv and setfenv (Executor.cpp
    // kGlobalsToRemove), and its kSafeLuaLibs entry for the ares library is
    // commented out; runConformance has both, ares from the linit.cpp preload
    // list and getfenv and setfenv from the base library. Re-open the base
    // library and the ares library here. luaopen_base merges into the existing
    // _G — luaL_register finds it under _LOADED["_G"] (laux.cpp) — so the
    // re-open restores getfenv and setfenv exactly as luaL_openlibs leaves
    // them and re-registers the other base globals to the same functions.
    // The re-open would also put the base gcinfo over the Executor's
    // per-script replacement (Executor.cpp 44-54 and 74-75), and the Ares
    // Scavenger case walks the globals and round-trips every function it
    // finds, gcinfo included (ares_scavenger.lua 69 and 146), so the host
    // keeps the Executor's binding: the saved gcinfo rides on the stack below
    // the re-open's own values — luaL_register works at relative indices —
    // and goes back into the global right after. The re-registered print is
    // the same base function the environment already carries; nothing in the
    // Executor replaces print. luaopen_eris registers the global `ares`
    // (persist, unpersist, settings); openVM then sets its strict mode as
    // usual, after this callback. Neither call copies a C function: both are
    // the engine's own openers, declared in lualib.h.
    lua_getglobal(L, "gcinfo"); // the Executor's per-script replacement
    luaopen_base(L);
    lua_pop(L, 1);
    lua_setglobal(L, "gcinfo");
    luaopen_eris(L);
    lua_pop(L, 1);
    if (expose_sl_internals) {
        luaopen_sl(L, true);
    }
    luaSL_set_constant_globals(L);
    luaopen_ll(L, true);
    lua_pop(L, 1);
    lua_pushcfunction(L, conformance_integer, "integer");
    lua_setglobal(L, "integer");
    lua_pushcfunction(L, conformance_collectgarbage, "collectgarbage");
    lua_setglobal(L, "collectgarbage");
    lua_pushcfunction(L, give_uuid, "give_uuid");
    lua_setglobal(L, "give_uuid");
    lua_pushcfunction(L, give_quaternion, "give_quaternion");
    lua_setglobal(L, "give_quaternion");
}

// The P4.28a1 to P4.28a3 cases: the environment above, nothing else.
void populate_conformance_values(IEnvironment &environment, lua_State *L) {
    populate_conformance_core(environment, L, false);
}

// The LLEvents case (1076-1092): the environment with the internal functions
// exposed, the breaker global (1079-1080) and the AdjustDamage stub (1091),
// copied as shipped. The registration callback is a HostCallbacks field the
// entry below sets, not a registration here.
void populate_conformance_llevents(IEnvironment &environment, lua_State *L) {
    populate_conformance_core(environment, L, true);
    lua_pushcfunction(L, lua_break, "breaker");
    lua_setglobal(L, "breaker");
    luaL_register_noclobber(L, LUA_LLLIBNAME, test_ll_events_lib);
}

// The LLTimers case (1097-1124): the environment with the internal
// functions exposed, the breaker global (1103-1104) and the setclock,
// getclock and get_last_interval globals (1106-1124), copied as shipped.
// The clock provider, the performance clock provider and the timer event
// callback are HostCallbacks fields the entry below sets.
void populate_conformance_lltimers(IEnvironment &environment, lua_State *L) {
    populate_conformance_core(environment, L, true);
    lua_pushcfunction(L, lua_break, "breaker");
    lua_setglobal(L, "breaker");
    lua_pushcfunction(L, conformance_setclock, "setclock");
    lua_setglobal(L, "setclock");
    lua_pushcfunction(L, conformance_getclock, "getclock");
    lua_setglobal(L, "getclock");
    lua_pushcfunction(L, conformance_get_last_interval, "get_last_interval");
    lua_setglobal(L, "get_last_interval");
}

// The Lyieldable case (1740-1768): the environment, the ABI version reset
// (1742) and the four yieldable closures, the version setter and the raw
// bytes runner (1744-1768), copied as shipped. LyieldableCheck's closures
// and interrupt replacement stay on P4.28b.
void populate_conformance_lyieldable(IEnvironment &environment, lua_State *L) {
    populate_conformance_core(environment, L, false);
    conformance_test_abi_version = 0;
    lua_pushcclosurek(L, test_yieldable_sum, "test_yieldable_sum", 0, test_yieldable_sum_k);
    lua_setglobal(L, "yieldable_sum");
    lua_pushcclosurek(L, test_yieldable_chained, "test_yieldable_chained", 0, test_yieldable_chained_k);
    lua_setglobal(L, "yieldable_chained");
    lua_pushcclosurek(L, test_yieldable_recursive, "test_yieldable_recursive", 0, test_yieldable_recursive_k);
    lua_setglobal(L, "yieldable_recursive");
    lua_pushcclosurek(L, test_yieldable_wide, "test_yieldable_wide", 0, test_yieldable_wide_k);
    lua_setglobal(L, "yieldable_wide");
    lua_pushcfunction(L, conformance_set_test_abi_version, "set_test_abi_version");
    lua_setglobal(L, "set_test_abi_version");
    lua_pushcfunction(L, call_test_sum_k, "call_test_sum_k");
    lua_setglobal(L, "call_test_sum_k");
}

// The llprim case (1155-1159): the environment and the
// SetLinkPrimitiveParamsFast stub (1157), copied as shipped.
void populate_conformance_llprim(IEnvironment &environment, lua_State *L) {
    populate_conformance_core(environment, L, false);
    luaL_register_noclobber(L, LUA_LLLIBNAME, test_ll_prim_lib);
}

// The llparticle case (1836-1867): the environment, the name interning
// (1860) and serialize_particles (1867), copied as shipped. The pinned
// REQUIRE that the interned name is fixed (1859) reads VM internals
// (isfixed, gcvalue, luaA_toobject) and is not copied, as the row says.
void populate_conformance_llparticle(IEnvironment &environment, lua_State *L) {
    populate_conformance_core(environment, L, false);
    slua_ruleset_fix_names(L, conformance_particle_def());
    register_ruleset_test_fn(L, "serialize_particles", conformance_serialize_particles,
                             conformance_particle_def());
}

// The run bound for the direct resume (P4.28a4 review fix). The bare VM's
// conformance loop has no interrupt and no bound (SLConformance.test.cpp
// 331-338), and the windowed host this entry replaced ran each slice under a
// one-second RunWindow and cut a script that never completed after eight
// windows. The direct resume runs outside the engine's handler scope, where
// Script::interruptHandler returns early (Script.cpp 907-915), so the eight
// resumes alone do not stop a script that loops without breaking: a resume
// does not return until the chunk completes, yields, breaks or errors. The
// entry installs its own interrupt callback for the loop instead — a
// wall-clock deadline on this thread's steady clock, which the case's fake
// timer clock cannot move, checked at every safepoint the VM fires the
// callback (lua.h 918: "loop back edges, call/ret, gc"). Past the deadline
// the hook ends the run the way the engine's own timeout does
// (Script::tryYield, Script.cpp 1049-1145): at a yieldable safepoint it
// lua_breaks and the resume returns LUA_BREAK (Script.cpp 1079-1081's own
// move); deeper than a yieldable point a break would raise "attempt to break
// across metamethod/C-call boundary" (ldo.cpp 954-959), so it kills
// uncatchably with the engine's lua_killerror (ldebug.cpp 418-425), which
// lua_resume catches at its API boundary and returns as LUA_ERRKILL with the
// message on the stack (ldo.cpp 886-896). The entry tells the cutoff apart
// from a script's own breaker() by the flag, not the status: both come back
// LUA_BREAK. Eight seconds is the windowed host's worst case — eight
// one-second windows — and the pinned corpus finishes in milliseconds. The
// state is thread-local like the section's other conformance statics: the
// hook runs on the thread that resumes, which is the script thread calling
// the entry, and two script threads can run a case at once.
const double kConformanceRunSeconds = 8.0;
const char kConformanceTimeBoundMessage[] = "conformance script exceeded its time bound";

struct ConformanceDeadline {
    bool armed = false;
    bool cut = false;
    std::chrono::steady_clock::time_point start;
};
thread_local ConformanceDeadline conformance_deadline;

void conformance_deadline_interrupt(lua_State *L, int code) {
    // The VM fires the callback from GC checks with a non-negative code and
    // from safepoints with a negative one; Script::interruptHandler treats
    // the GC firings as not its own (Script.cpp 915-917), and so does this.
    if (code >= 0 || !conformance_deadline.armed) {
        return;
    }
    auto elapsed = std::chrono::steady_clock::now() - conformance_deadline.start;
    if (elapsed < std::chrono::duration<double>(kConformanceRunSeconds)) {
        return;
    }
    conformance_deadline.cut = true;
    if (luaSL_may_interrupt(L) == YieldableStatus::OK) {
        // The engine's preemption: the resume returns LUA_BREAK, which the
        // VM_INTERRUPT site turns into a loop exit (lvmexecute.cpp 107-121).
        lua_break(L);
    } else {
        // Not at a yieldable point: kill uncatchably, as the engine's own
        // timeout kill does. The hook runs under the VM's protection, which
        // saves the pc for the backtrace and does not catch (lvmexecute.cpp
        // 65-77), and lua_resume catches the kill at its API boundary.
        lua_killerror(L, kConformanceTimeBoundMessage);
    }
}

// Installs the deadline hook around the resume loop and puts the VM's own
// callback back when the guard goes out of scope, including on the exception
// paths the entry catches. The callback table is per-VM (Executor.h build()
// installs it once per environment), the entry owns this VM exclusively on
// this thread for the run, and the engine's handler is inert outside a
// handler scope, so nothing is lost by the swap for the length of the loop
// and the VM is left as the entry found it.
class ConformanceDeadlineGuard {
public:
    explicit ConformanceDeadlineGuard(lua_State *handler) : m_callbacks(lua_callbacks(handler)) {
        m_saved = Luau::opaque_load(&m_callbacks->interrupt);
        m_callbacks->interrupt = conformance_deadline_interrupt;
        conformance_deadline = ConformanceDeadline {};
        conformance_deadline.armed = true;
        conformance_deadline.start = std::chrono::steady_clock::now();
    }
    ~ConformanceDeadlineGuard() {
        conformance_deadline.armed = false;
        m_callbacks->interrupt = m_saved;
    }
    ConformanceDeadlineGuard(const ConformanceDeadlineGuard &) = delete;
    ConformanceDeadlineGuard &operator=(const ConformanceDeadlineGuard &) = delete;

    // True when the hook cut the run.
    bool cut() const { return conformance_deadline.cut; }
    // Milliseconds from the arm to now, for the limit readout's observed
    // value.
    uint64_t elapsed_millis() const {
        auto elapsed = std::chrono::steady_clock::now() - conformance_deadline.start;
        return static_cast<uint64_t>(
            std::chrono::duration_cast<std::chrono::milliseconds>(elapsed).count());
    }

private:
    lua_Callbacks *m_callbacks;
    void (*m_saved)(lua_State *, int);
};

// The memory bound of the run (P4.28a4 re-review). The engine enforces a
// script's memory limit through its `beforeallocate` callback
// (Script::memoryLimitCallback, installed per VM by Script::installVMCallbacks,
// Script.cpp 173-181), which returns early unless `mInExecution` (Script.cpp
// 985-987) — a flag only the private ExecutionScope/HandlerScope set, and the
// direct resume enters neither, so the engine's callback refuses nothing
// during a conformance run. The engine's execution scopes are not reachable
// from the host, and the pinned tree is fingerprinted and read-only, so this
// section re-implements the callback's accounting against the engine's public
// API instead: `Script::getMemoryLimit` is the live limit field the engine's
// callback compares against (Script.cpp 1005, 1012, 1032), and the exact-size
// walk is the engine's own — `lua_userthreadgc` (lua.h 606, the walk
// GetUsedMemory's stub runs at lll.cpp 968-972) over the image's
// pristine-pre-fork free-object set (`IImage::getFreeObjects`, Executor.h
// 373) plus the image's full asset charge (`IImage::getChargedBytecodeSize`,
// Executor.h 370), the same two inputs Script.cpp 1025 sums. The accounting
// mirrors Script.cpp 981-1041 line for line: a net shrink is not the
// script's growth and is ignored (995-999); a single allocation larger than
// the whole limit is refused without a walk (1003-1006); the running
// max-possible estimate is re-anchored by the walk when there is no anchor
// yet or the estimate passes the limit (1008-1035); the re-anchored usage
// plus the gain past the limit is refused (1031-1033).
// A refusal fails the allocation the way the engine's does — the VM throws
// LUA_ERRMEM at the refusing site (lmem.cpp 658-661). What the engine does
// here and this does not: the window-allocation count and the walk-time
// exclusion are quanta billing, and this run carries no window.
//
// The guard installs the callback around the resume loop and puts the VM's
// own back when it goes out of scope, including on the exception paths the
// entry catches, for the same reasons the deadline guard's swap is safe: the
// callback table is per-VM, the entry owns this VM exclusively on this thread
// for the run, and the engine's own callback is inert outside a handler
// scope, so nothing is lost by the swap for the length of the loop. The
// captured pointers belong to the entry's frame — the script, the image and
// their instance and handler threads outlive the guard — and the state is
// thread-local like the deadline's and the section's other conformance
// statics: the callback fires on the thread resuming this VM, which is the
// script thread calling the entry, and two script threads can run a case at
// once, each with its own VM, guard and state.
const char kConformanceMemoryBoundMessage[] = "conformance script exceeded its memory bound";

struct ConformanceMemory {
    bool armed = false;
    bool breached = false;
    // The bytes that crossed the bound at the refusal, for the limit
    // readout's observed value.
    size_t observed = 0;
    // The engine's running estimate and anchor (mMaxPossibleSize,
    // mExactSize); exact == 0 is the engine's "no anchor yet".
    size_t max_possible = 0;
    size_t exact = 0;
    // The accounting inputs, captured at the guard's construction.
    Script *script = nullptr;
    lua_State *walk_root = nullptr;
    const lua_OpaqueGCObjectSet *free_objects = nullptr;
    size_t charged_bytecode = 0;
};
thread_local ConformanceMemory conformance_memory;

int conformance_before_allocate(lua_State *L, size_t osize, size_t nsize) {
    ConformanceMemory &m = conformance_memory;
    if (!m.armed) {
        return 0;
    }
    // A net shrink is not the script's growth; the engine ignores it for the
    // same reason (Script.cpp 995-999): freed memory may belong to anything.
    if (osize >= nsize) {
        return 0;
    }
    size_t net_gain = nsize - osize;
    // The limit the engine reads live: a script that lowers it through its
    // limit setter is held to the lowered one, as the engine's callback
    // holds it (Script.cpp 1005).
    size_t limit = static_cast<size_t>(m.script->getMemoryLimit());
    // A single allocation larger than the whole limit can never fit; the
    // engine refuses it here so its int-typed accounting cannot overflow
    // (Script.cpp 1003-1006). This port keeps size_t, the refusal is the
    // same, and the observed value is the refused allocation's size.
    if (net_gain > limit) {
        m.breached = true;
        m.observed = net_gain;
        return 1;
    }
    m.max_possible += net_gain;
    if (m.exact == 0 || m.max_possible > limit) {
        // The engine's walk (Script.cpp 1008-1035), anchored before the
        // comparison exactly as the engine anchors it.
        size_t current = lua_userthreadgc(m.walk_root, m.free_objects) + m.charged_bytecode;
        m.exact = m.max_possible = current;
        size_t new_size = current + net_gain;
        if (new_size > limit) {
            m.breached = true;
            m.observed = new_size;
            return 1;
        }
        m.max_possible = m.exact = new_size;
    }
    return 0;
}

class ConformanceMemoryGuard {
public:
    ConformanceMemoryGuard(lua_State *handler, Script *script, const IImage &image)
        : m_callbacks(lua_callbacks(handler)) {
        m_saved = Luau::opaque_load(&m_callbacks->beforeallocate);
        m_callbacks->beforeallocate = conformance_before_allocate;
        conformance_memory = ConformanceMemory {};
        conformance_memory.armed = true;
        conformance_memory.script = script;
        conformance_memory.walk_root = script->getInstanceState();
        conformance_memory.free_objects = &image.getFreeObjects();
        conformance_memory.charged_bytecode = image.getChargedBytecodeSize();
        // The initial charge, before the first resume (P4.28a4 third
        // re-review). The engine anchors its accounting on the first
        // allocation inside a scope (Script.cpp 1008-1035), so a script
        // that retains a large chunk — a live string literal in its
        // constants, charged like any other object — and allocates nothing
        // during the run never fires the callback's anchor, and the
        // callback alone lets it complete above the bound. This host's
        // bound is a host bound, so the guard measures the same sum the
        // callback sums (Script.cpp 1025) when it arms — the walk over the
        // instance's reachable user allocations and the image's charged
        // bytecode — and marks the run breached before it resumes when
        // that initial charge already passes the script's live limit. The
        // entry reads breached() before the loop and does not resume; the
        // observed value is the initial total, as at any refusal.
        size_t initial =
            lua_userthreadgc(conformance_memory.walk_root, conformance_memory.free_objects) +
            conformance_memory.charged_bytecode;
        size_t limit = static_cast<size_t>(conformance_memory.script->getMemoryLimit());
        if (initial > limit) {
            conformance_memory.breached = true;
            conformance_memory.observed = initial;
        }
    }
    ~ConformanceMemoryGuard() {
        conformance_memory.armed = false;
        m_callbacks->beforeallocate = m_saved;
    }
    ConformanceMemoryGuard(const ConformanceMemoryGuard &) = delete;
    ConformanceMemoryGuard &operator=(const ConformanceMemoryGuard &) = delete;

    // True when the run is past the bound: the initial charge measured at
    // the guard's construction, or the callback refused a growth during
    // the run.
    bool breached() const { return conformance_memory.breached; }
    // The bytes that crossed the bound — the initial total, or the growth
    // at the refusal — for the limit readout's observed value.
    size_t observed() const { return conformance_memory.observed; }

private:
    lua_Callbacks *m_callbacks;
    int (*m_saved)(lua_State *, size_t, size_t);
};

} // namespace

// The pinned suite runs dangerouslyexecuterequiredmodule.lua under both
// values of FFlag::LuauCoroutineFinally (SLConformance.test.cpp 1038-1045):
// the flag selects the finish path the yield rejection takes (lcorolib.cpp
// 666-669, auxsandboxedfinishy versus auxsandboxedfinish) and the coroutine
// table's shape at VM open (800-814: the `finally` global only under the
// flag). The flag is a process-wide VM global defined with a false default
// (lapi.cpp 27), and the engine never sets it — only the pinned test tree's
// ScopedFastFlag does (ScopedFlags.h assigns FValue<bool>::value and
// restores it at scope exit). The second configuration therefore runs in
// its own test process, which sets the flag before the script thread
// starts; this entry is that set. The extern declaration is the macro the
// tree's own readers use (lcorolib.cpp 18).
LUAU_FASTFLAG(LuauCoroutineFinally)

extern "C" void ferroan_executor_conformance_coroutine_finally(int set) {
    FFlag::LuauCoroutineFinally.value = set != 0;
}

extern "C" int ferroan_executor_conformance(const uint8_t *source, size_t len, const char *name,
                                            size_t name_len, int conformance_case, uint8_t *result,
                                            size_t result_cap, size_t *result_len, char *err,
                                            size_t err_cap) {
    if (result_len == nullptr) {
        write_cstr(err, err_cap, "missing conformance record");
        return 1;
    }
    *result_len = 0;
    if (source == nullptr && len != 0) {
        write_cstr(err, err_cap, "missing source");
        return 1;
    }
    if (len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        write_cstr(err, err_cap, "source exceeds the byte cap");
        return 1;
    }
    if (conformance_case < FERROAN_CONFORMANCE_CASE_VALUE ||
        conformance_case > FERROAN_CONFORMANCE_CASE_LLPARTICLE) {
        write_cstr(err, err_cap, "unknown conformance case");
        return 1;
    }
    // The name is bounded and NUL-free: the entry builds "=" + name into a
    // stack buffer of that cap for luau_load.
    if (name == nullptr || name_len == 0 || name_len > FERROAN_CONFORMANCE_NAME_BYTES ||
        std::memchr(name, 0, name_len) != nullptr) {
        write_cstr(err, err_cap, "the conformance script name is invalid");
        return 1;
    }
    try {
        init_builtins();
        const char *text = source == nullptr ? "" : reinterpret_cast<const char *>(source);
        size_t asset_len = 0;
        FreeBuf asset;
        asset.bytes = luau_compile_asset(text, len, nullptr, 0, &asset_len);
        if (asset.bytes == nullptr || asset_len == 0) {
            write_cstr(err, err_cap, "compile failed");
            return 1;
        }
        if (static_cast<unsigned char>(asset.bytes[0]) == 0) {
            write_err(err, err_cap, asset.bytes + 1, asset_len - 1);
            return 1;
        }

        // The pinned LLTimers case resets the clock and the last interval
        // before each run (1099-1100).
        if (conformance_case == FERROAN_CONFORMANCE_CASE_LLTIMERS) {
            conformance_test_clock_time = 0.0;
            conformance_last_timer_interval = -1.0;
        }

        ConformanceRecord record;
        record.result_cap = result_cap;
        HostCallbacks callbacks;
        callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
        switch (conformance_case) {
        case FERROAN_CONFORMANCE_CASE_LLEVENTS:
            callbacks.eventHandlerRegistrationCb = conformance_event_registration;
            callbacks.populateEnvironment = populate_conformance_llevents;
            break;
        case FERROAN_CONFORMANCE_CASE_LLTIMERS:
            callbacks.clockProvider = conformance_timer_clock;
            callbacks.performanceClockProvider = conformance_timer_clock;
            callbacks.setTimerEventCb = conformance_timer_event;
            callbacks.populateEnvironment = populate_conformance_lltimers;
            break;
        case FERROAN_CONFORMANCE_CASE_LYIELDABLE:
            callbacks.populateEnvironment = populate_conformance_lyieldable;
            break;
        case FERROAN_CONFORMANCE_CASE_LLPRIM:
            callbacks.populateEnvironment = populate_conformance_llprim;
            break;
        case FERROAN_CONFORMANCE_CASE_LLPARTICLE:
            callbacks.populateEnvironment = populate_conformance_llparticle;
            break;
        default:
            callbacks.populateEnvironment = populate_conformance_values;
            break;
        }
        auto provisioner = std::make_shared<Provisioner<Script>>(callbacks);
        auto environment = provisioner->createEnvironment(false, 0);
        if (!environment || environment->getBaseState() == nullptr) {
            write_cstr(err, err_cap, "script environment did not open");
            return 1;
        }

        // The Lyieldable case persists a coroutine suspended inside a
        // yieldable call, and the LLTimers case persists the timer manager
        // (lltimers.lua 486: ares.unpersist(ares.persist(LLTimers))); those
        // stacks hold closures the serializer must write by value. openVM
        // turns ares strict mode on after the populate callback (Executor.cpp
        // 121-127), and strict refuses protos by value (ares.cpp 2195, 2321);
        // the bare VM runs the engine's default kStrict = false (ares.cpp 94)
        // and both pinned cases pass under it. These cases restore that
        // setting through the engine's public eris_set_setting (lua.h 832,
        // ares.cpp 4562) on the base state, before the image is built: the
        // setting lives in the registry (get/set_setting, ares.cpp 783-801),
        // which every thread of the VM shares, so the instance's persist and
        // unpersist read it. The other cases
        // keep the Executor's strict configuration, which P4.28a3's cases
        // pass under.
        if (conformance_case == FERROAN_CONFORMANCE_CASE_LYIELDABLE ||
            conformance_case == FERROAN_CONFORMANCE_CASE_LLTIMERS) {
            lua_State *base = environment->getBaseState();
            lua_pushboolean(base, false);
            eris_set_setting(base, "strict", -1);
            lua_pop(base, 1);
        }

        ImageConfig image_config;
        image_config.asset = asset.bytes;
        image_config.assetSize = asset_len;
        image_config.name = "conformance";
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
        script_config.memoryLimit = kConformanceMemoryLimit;
        auto script = provisioner->instantiateScript(image, script_config);
        if (!script || !script->loadDefaultState()) {
            write_cstr(err, err_cap, "default state did not load");
            return 1;
        }

        // loadDefaultState stages the image's main closure on the handler
        // thread: the instance stack holds that thread at 1 and the handler
        // holds the main closure at 1. The named chunk replaces it in the
        // staged slot, and the resume below runs that chunk as the outermost
        // frame, which is the shape the bare VM resumes.
        lua_State *instance = script->getInstanceState();
        lua_State *handler = instance != nullptr ? lua_tothread(instance, 1) : nullptr;
        if (handler == nullptr || !lua_isfunction(handler, 1)) {
            write_cstr(err, err_cap, "the staged main is not a function");
            return 1;
        }
        // The bare VM loads each chunk under "=" + the case's file name
        // (SLConformance.test.cpp: chunkname = "=" + name), and the lltimers
        // script reads that name back through debug.info; the Executor's
        // image load hardcodes "=lua_script" (Executor.cpp 200). Compile the
        // source again as raw bytecode and load it on the handler thread
        // under the pinned name; the named chunk takes the staged slot. The
        // handler thread carries the user memcat (loadDefaultState asserts
        // it), so the chunk's protos and constants are charged to the
        // script's memory like the image's are.
        char chunkname[FERROAN_CONFORMANCE_NAME_BYTES + 2];
        chunkname[0] = '=';
        std::memcpy(chunkname + 1, name, name_len);
        chunkname[name_len + 1] = '\0';
        size_t raw_len = 0;
        FreeBuf raw_asset;
        raw_asset.bytes = luau_compile(text, len, nullptr, &raw_len);
        if (raw_asset.bytes == nullptr || raw_len == 0 ||
            static_cast<unsigned char>(raw_asset.bytes[0]) == 0) {
            write_cstr(err, err_cap, "the conformance source did not compile");
            return 1;
        }
        if (luau_load(handler, chunkname, raw_asset.bytes, raw_len, 0) != 0) {
            const char *msg = lua_tolstring(handler, -1, nullptr);
            write_cstr(err, err_cap,
                       msg != nullptr ? msg : "the conformance source did not load");
            lua_settop(handler, 0);
            return 1;
        }
        // The named chunk sits above the image main and takes its slot.
        lua_replace(handler, 1);

        // The bare VM resumes the chunk itself and loops on LUA_BREAK
        // (SLConformance.test.cpp 331-338), then reads the last value off
        // the resumed thread's stack (342-344). The entry mirrors that loop
        // with the public lua_resume, and no wrapper stands between the
        // resume and the chunk:
        // - a wrapper frame would sit one level below the chunk where the
        //   lltimers debug section expects no frame at all (its debug.info
        //   walk ends at level 4);
        // - a C frame between the resume and the chunk adds one nCcalls
        //   level that lua_break and lua_yield refuse to cross (ldo.cpp
        //   954-959, 942-952), which faulted the llevents and lltimers
        //   breaker sections; and
        // - the Executor's own resume path destroys the handler thread when
        //   the script completes, taking the returned values with it, while
        //   a direct resume leaves them on the handler's stack for the
        //   entry to read.
        // The loop carries no resume cap (P4.28a4 third re-review): it
        // resumes after every break, exactly as the pinned loop does, so a
        // finite script's voluntary breaks never exhaust a bound — the
        // eight-resume cap this entry carried failed the review's own
        // scenario, seven breaks passing and eight failing with "conformance
        // script did not finish". What stops a script that keeps breaking or
        // never completes is the wall-time bound: lua_resume does not return
        // until the chunk completes, yields, breaks or errors, and the
        // engine's interrupt callback is inert outside a handler scope
        // (Script::interruptHandler returns early, Script.cpp 907-915), so
        // the windowed host's quanta cutoff is not there to fire. The
        // deadline guard bounds the loop's wall time: the hook ends a run
        // that never completes at the next safepoint — a break at a
        // yieldable point or an uncatchable kill deeper than one — and the
        // entry reports the cutoff through its own limit id. The memory
        // guard bounds what the loop retains: its allocation callback
        // enforces the script's memory limit with the engine's own
        // accounting, and the entry reports a refused growth through its own
        // limit id. The run carries no quanta window, as the bare VM's has
        // none.
        int status = 0;
        bool cut = false;
        uint64_t elapsed_millis = 0;
        bool memory_breached = false;
        size_t memory_observed = 0;
        // The recursive helper's depth bound records its hit here, and its
        // run-wide live-frame counter starts from zero: a caught error's
        // longjmp can leave the counter above the frames still live, so
        // both reset per run (P4.28a4 third re-review self-review; the
        // counter and its per-frame release are the fix-check review's).
        conformance_recursion_depth_hit = 0;
        conformance_live_recursion_frames = 0;
        {
            ConformanceMemoryGuard memory_guard(handler, script.get(), *image);
            ConformanceDeadlineGuard guard(handler);
            // The guard's initial charge check runs before the first resume
            // (P4.28a4 third re-review): a run whose loaded chunk already
            // sits above the bound is refused without resuming, and the
            // breach reports below with the code the callback's refusals
            // use.
            if (!memory_guard.breached()) {
                // The pinned loop: resume, loop while LUA_BREAK, then read
                // the last value off the completed thread's stack
                // (SLConformance.test.cpp 331-344). The loop ends only on a
                // non-break status or the deadline's cut, so every exit
                // path reports below.
                for (;;) {
                    status = lua_resume(handler, nullptr, 0);
                    if (guard.cut()) {
                        // The hook cut this run: any LUA_BREAK it left belongs
                        // to the deadline, not to the script's breaker, and
                        // resuming again would only be cut again.
                        break;
                    }
                    if (status != LUA_BREAK) {
                        break;
                    }
                }
            }
            cut = guard.cut();
            elapsed_millis = guard.elapsed_millis();
            memory_breached = memory_guard.breached();
            memory_observed = memory_guard.observed();
        }
        if (memory_breached) {
            // The run is past the script's memory bound: the guard's
            // initial charge at arming, or the allocation callback's refusal
            // of a growth during the run. The breach reports through
            // script.conformance-memory-bytes: the observed bytes go out in
            // result_len, as the record cap and the time bound put their
            // observed values there, and the return code tells the caller to
            // refuse the run on that id. A breach reports even when the
            // script caught the engine's memory error and completed: a limit
            // hit always leaves a readout. It reports ahead of the time
            // cutoff, which a caught breach looping to the deadline can also
            // set.
            *result_len = memory_observed;
            write_cstr(err, err_cap, kConformanceMemoryBoundMessage);
            return 4;
        }
        if (cut) {
            // The cutoff reports through script.conformance-run-milliseconds:
            // the elapsed time goes out in result_len, as the record cap puts
            // the overlong length there, and the return code tells the caller
            // to refuse the run on that id.
            *result_len = static_cast<size_t>(elapsed_millis);
            write_cstr(err, err_cap, kConformanceTimeBoundMessage);
            return 3;
        }
        if (conformance_recursion_depth_hit != 0) {
            // The recursive yieldable helper refused a descent past the depth
            // bound (P4.28a4 third re-review self-review; the nested-chain
            // budget is the fix-check review's). The hit reports through
            // script.conformance-recursion-depth: the refused count — or, on
            // a nesting hit, the live-frame count that crossed the run's
            // budget — goes out in result_len, as the other bounds put their
            // observed values there, and the return code tells the caller to
            // refuse the run on that id. It reports even when the script
            // caught the helper's error and completed: a limit hit always
            // leaves a readout.
            *result_len = static_cast<size_t>(conformance_recursion_depth_hit);
            write_cstr(err, err_cap, kConformanceRecursionBoundMessage);
            return 5;
        }
        // A LUA_BREAK status cannot reach this point: the loop above ends
        // only on a non-break status or the deadline's cut, and the cut
        // reports ahead of here (P4.28a4 third re-review removed the
        // resume cap that made "did not finish" reachable).
        if (status == LUA_YIELD) {
            write_cstr(err, err_cap, "thread yielded unexpectedly");
            return 1;
        }
        if (status != LUA_OK) {
            const char *msg = lua_tolstring(handler, -1, nullptr);
            write_cstr(err, err_cap, msg != nullptr ? msg : "Unknown error");
            return 1;
        }
        // The last value on the completed thread's stack is the record, as
        // the bare VM reads it (342-344). A chunk that returns nothing, or
        // whose last value is not a string or a number, leaves the record
        // empty; the bare VM's REQUIRE(lua_gettop(L)) and REQUIRE(lua_isstring)
        // fail those cases, and so does a compare against the expected
        // result. An overlong last value was never copied; the full length
        // is reported so the caller can refuse it through its limit id.
        int top = lua_gettop(handler);
        if (top >= 1) {
            size_t len = 0;
            const char *value = lua_tolstring(handler, top, &len);
            if (value != nullptr) {
                record.result_len = len;
                // The cap is enforced before the host copy: an overlong
                // value is never assigned, only its full length is kept.
                if (len > record.result_cap) {
                    record.overflow = true;
                } else {
                    record.result.assign(value, len);
                    record.have_result = true;
                }
            }
        }
        *result_len = record.result_len;
        if (record.overflow) {
            write_cstr(err, err_cap, "result exceeds the conformance record cap");
            return 2;
        }
        if (!record.have_result || result == nullptr) {
            return 0;
        }
        if (!record.result.empty()) {
            std::memcpy(result, record.result.data(), record.result.size());
        }
        return 0;
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "conformance script failed");
        return 1;
    }
}
#endif // FERROAN_CONFORMANCE
