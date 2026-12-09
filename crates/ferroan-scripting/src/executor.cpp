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
#include <cstdlib>
#include <cstring>
#include <exception>
#include <limits>
#include <memory>
#include <mutex>
#include <string>
#include <stdexcept>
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

// Tailslide's own builtins loader (Tailslide/tailslide/builtins.cc 265-274),
// declared in its internal lslmini.hh 788, which this shim does not include.
// The declaration sits at file scope, not inside the anonymous namespace
// below: the definition the engine links against is `Tailslide::…`, and a
// declaration nested in an anonymous namespace mangles to a symbol the
// archive does not have. The first load wins: the loaded flag is set before
// parsing, so the compiler's own later load (LSLCompiler.cpp 2312-2318) is a
// no-op that reports success. init_builtins uses it to load the embedded
// text with the F1.9 additions instead.
namespace Tailslide {
bool tailslide_init_builtins_from_data(const char *data);
} // namespace Tailslide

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

// Defined with the F1.9 hash family. The same three run sites the say and
// integer-conversion bindings install at (Q336): the default-script run, the
// region start and the quanta sessions.
void populate_hashes(IEnvironment &, lua_State *);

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

// Where the pin's ShoutError (LSLSystemAPI.cs 658-662) goes in this
// environment: the default-script run captures the first chat as the run's
// say whatever its channel, a region session appends to the drive's outbox,
// and the quanta runner has no chat and drops the shout.
enum class ChatSink { None = 0, FirstSay = 1, Outbox = 2 };

// The part of every host record the hash family's shout path reads. Each
// record below inherits it as its first base, so the shout path reaches the
// sink through a `HostRecord *` cast of the opaque host context.
struct HostRecord {
    ChatSink chat_sink = ChatSink::None;
};

struct SayRecord : HostRecord {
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

// The F1.2 integer conversion and modular power family (Q336). Phlox at
// Pin10 7dbaf74dd6 declares the four at LSLSystemAPI.cs 1377-1379 and
// 1518-1527. `llFloor` and `llCeil` pass `Math.Floor` and `Math.Ceiling`
// through `LslConvert.FloatToInteger` (LslConvert.cs 22-27): NaN, a value
// at or above 2147483648.0 or at or below -2147483649.0 give int.MinValue,
// and anything else truncates toward zero. `llRound` passes `Math.Round`
// with `MidpointRounding.AwayFromZero` through the same converter. The
// engine's own `Floor` and `Ceil` builtins (VM/src/lll.cpp 630-645) answer
// the same values through `lsl_float_to_int` (llsl.h 140-149); the
// replacements below state the pin's rule itself and keep the contract in
// one place, and the engine has no `Round` or `ModPow` builtin at all.
// `llModPow` with modulus 0 is the row's kill case: the pin's first
// statement `la %= c` throws `DivideByZeroException` ("Attempted to divide
// by zero." on .NET 10), the tick catch (PhloxExecutionScheduler.cs
// 1441-1452) calls `TerminateWithError` (3452-3476), and the script stops
// with the shout on DEBUG_CHANNEL. The builtin marks that fault and raises
// the error; `handler_killed` below is the one reader, and the region pair
// reports the kill as its own code so the host can stop the script and
// speak the pin's shout (Q336).

// `LslConvert.FloatToInteger` (LslConvert.cs 22-27). The guard leaves
// integral values inside the int32 range, so the cast below is in range on
// every input the three conversion bodies can hand it: `Math.Floor`,
// `Math.Ceiling` and `Math.Round` answer integral doubles.
int32_t float_to_integer(double f) {
    if (std::isnan(f) || f >= 2147483648.0 || f <= -2147483649.0) {
        return std::numeric_limits<int32_t>::min();
    }
    return static_cast<int32_t>(f);
}

int ll_floor(lua_State *L) {
    // Phlox: FloatToInteger(Math.Floor(f)), the float argument widened to
    // the double `Math.Floor` runs on (LSLSystemAPI.cs 1377).
    float f = (float)luaL_checknumber(L, 1);
    luaSL_pushnativeinteger(L, float_to_integer(std::floor((double)f)));
    return 1;
}

int ll_ceil(lua_State *L) {
    // Phlox: FloatToInteger(Math.Ceiling(f)) (LSLSystemAPI.cs 1378).
    float f = (float)luaL_checknumber(L, 1);
    luaSL_pushnativeinteger(L, float_to_integer(std::ceil((double)f)));
    return 1;
}

int ll_round(lua_State *L) {
    // Phlox: FloatToInteger(Math.Round(f, MidpointRounding.AwayFromZero))
    // (LSLSystemAPI.cs 1379). std::round rounds halfway cases away from
    // zero, the pin's rule on every value the recording names; the
    // conversion's guard, not the rounding, answers the bounds.
    float f = (float)luaL_checknumber(L, 1);
    luaSL_pushnativeinteger(L, float_to_integer(std::round((double)f)));
    return 1;
}

// The kill message: the pin's `DivideByZeroException.Message`
// ("Attempted to divide by zero." on .NET 10), which `TerminateWithError`
// carries in the shout (PhloxExecutionScheduler.cs 3475). One constant is
// the signal and the payload: `handler_killed` reads it back off the fault
// the builtin set, and the region pair reports the fault text, which is
// this string, as the engine's message.
const char kModPowDivideByZero[] = "Attempted to divide by zero.";

// The one reader of the kill marker. `FaultKind::Unknown` is the engine's
// host-marked kind (Script.h 35-43); its other producer is `abortHandler`
// (Script.cpp 611-620), which the shim never calls, and the string check
// separates the two even if that changes. Both sides live in this file.
bool handler_killed(Script *script) {
    return script != nullptr &&
           script->getFaultKind() == Luau::Executor::FaultKind::Unknown &&
           script->getFaultString() == kModPowDivideByZero;
}

int ll_modpow(lua_State *L) {
    // Phlox: `long la = a, result = 1; la %= c;` then square-multiply
    // while `b > 0` (LSLSystemAPI.cs 1518-1527). A negative or zero
    // exponent skips the loop and returns 1, and the reduction of `a`
    // happens before it, so modulus 0 throws for every exponent. The
    // products stay inside int64: every factor's magnitude is below the
    // modulus, and the modulus is at most 2^31 in magnitude.
    int32_t a = luaL_checkinteger(L, 1);
    int32_t b = luaL_checkinteger(L, 2);
    int32_t c = luaL_checkinteger(L, 3);
    if (c == 0) {
        // The pin's first statement throws. Mark the fault first so the
        // engine keeps it (Script.cpp setLuaFaultFromStatus does not
        // clobber an existing fault), then unwind the handler with the
        // same text. The engine's `luaL_error` is a void longjmp
        // (lualib.h 7), as the engine's own builtins raise (lll.cpp 32).
        Script *script = Script::fromLuaState(L);
        if (script != nullptr) {
            script->setFault(Luau::Executor::FaultKind::Unknown, kModPowDivideByZero);
        }
        luaL_error(L, "%s", kModPowDivideByZero);
        return 0;
    }
    int64_t la = a;
    int64_t result = 1;
    la %= c;
    while (b > 0) {
        if ((b & 1) == 1) {
            result = (result * la) % c;
        }
        b >>= 1;
        la = (la * la) % c;
    }
    luaSL_pushnativeinteger(L, static_cast<int32_t>(result));
    return 1;
}

void register_intconv(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_floor, "Floor");
        lua_rawsetfield(L, -2, "Floor");
        lua_pushcfunction(L, ll_ceil, "Ceil");
        lua_rawsetfield(L, -2, "Ceil");
        lua_pushcfunction(L, ll_round, "Round");
        lua_rawsetfield(L, -2, "Round");
        lua_pushcfunction(L, ll_modpow, "ModPow");
        lua_rawsetfield(L, -2, "ModPow");
    }
    lua_pop(L, 1);
}

// The F1.2 family installs into both builtin tables from this one setup
// (Q336), at the same three sites the say and memory bindings install: the
// default-script run, the region start and the quanta sessions, so a
// scheduled script and a default script resolve the four the same way.
void populate_intconv(IEnvironment &, lua_State *L) {
    register_intconv(L, "ll");
    register_intconv(L, "llcompat");
}

// A script run here sees the memory functions, the F1.2 family and the F1.9
// hash family, so LSL `llGetMemoryLimit` and SLua `ll.GetMemoryLimit` work
// beside `Say`, `GetRegionFPS`, `GetRegionTimeDilation` and the hashes.
void populate_say(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    register_say(L, "ll");
    register_say(L, "llcompat");
    populate_intconv(environment, L);
    populate_hashes(environment, L);
}

// The engine's builtins.txt declares the F1.9 `ll*` hash names (lines 39,
// 241, 244, 308 and 395-396 at the pin) but no `os*` or `iw*` names, so an
// LSL script calling `osSHA256` or `iwSHA256String` fails to compile against
// it alone. The two declarations below extend the embedded text with them.
// The compiler resolves a builtin by stripping the name's first two
// characters and importing the rest from the `ll` table (LSLCompiler.cpp
// 1694-1701 and 2066-2071); the `ll`-prefix assert on that path is a no-op
// under the -DNDEBUG this crate always compiles the engine with (build.rs),
// so the two extra names import `ll.SHA256` and `ll.SHA256String` — entries
// the hash family installs. The loader declaration is the file-scope
// `Tailslide::tailslide_init_builtins_from_data` above.
const char kExtraBuiltins[] =
    "string osSHA256( string input )\n"
    "string iwSHA256String( string src )\n";

// Both builtin tables are process-global and their loaders are not
// thread-safe. Tailslide's loader marks itself loaded before it fills the
// symbol table (Tailslide/tailslide/builtins.cc 265-285), so a second script
// thread could compile LSL against a half-filled table. The first LSL compile
// loads it (LSLCompiler.cpp 2312-2318), so one compile runs inside the once —
// and the extended load runs here, before the warm compile that would
// otherwise load the unextended text first. `luauSL_init_global_builtins`
// parses its own copy of the embedded text into the constant folder's maps
// (LSLBuiltins.cpp 71 and 227-245); the two declarations are functions, not
// constants, so that side needs no extension.
void init_builtins() {
    static std::once_flag once;
    std::call_once(once, [] {
        std::string builtins = luauSL_default_builtins_text();
        builtins += "\n";
        builtins += kExtraBuiltins;
        if (!Tailslide::tailslide_init_builtins_from_data(builtins.c_str())) {
            // A fixed compile-time text that does not parse is engine-level
            // corruption; every caller of this once block catches and
            // reports the failure as its error text.
            throw std::runtime_error("the builtin symbol table did not parse");
        }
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
    // The pin's ShoutError speaks through the same chat path llSay does, so
    // this run captures a shout as its first say when one comes first
    // (LSLSystemAPI.cs 658-662).
    record.chat_sink = ChatSink::FirstSay;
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
struct StartRecord : HostRecord {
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
// functions, the region clock pair, the F1.2 family and the F1.9 hash
// family, the same bindings the default-script run installs beside the
// sleep.
void populate_start(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    register_start_say(L, "ll");
    register_start_say(L, "llcompat");
    populate_intconv(environment, L);
    populate_hashes(environment, L);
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
            // A kill leaves as 3, the code the region pair reads as the
            // pin's TerminateWithError stop (Q336). The fault text stays
            // in err: it is the engine's message, the pin's `e.Message`.
            if (handler_killed(script)) {
                return 3;
            }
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

// ── The F1.9 hash family (Q343) ──
//
// Phlox at Pin10 7dbaf74dd6 declares the eight at ILSLSystemAPI.cs 525,
// 796-801, 1008 and 1019 and implements them at LSLSystemAPI.cs 12436-12439
// (osSHA256), 15923-15928 (llMD5String), 15931-15935 (llSHA1String),
// 15937-15941 (iwSHA256String), 15943-15984 (llComputeHash), 15985-15988
// (llSHA256String with a nonce), 15990-16022 (llHMAC), 21408-21419 (llHash)
// and 21560-21564 (llSHA256String, one argument). Every hex form is the
// pin's `BitConverter.ToString(hash).Replace("-", "").ToLower()` or
// `Convert.ToHexString(...).ToLowerInvariant()`: lowercase ASCII hex.
// llHMAC ends in `Convert.ToBase64String(hash)`: RFC 4648 base64 with
// padding. The two functions that do not know the algorithm call the pin's
// ShoutError (658-662: "Script error: " plus the detail, cut to the 1024
// UTF-8 bytes CapChatBytes allows (1563, 1573-1582), spoken as Say chat on
// DEBUG_CHANNEL (SlConst.cs 77), no chat sleep) and return the empty
// string; the script keeps running.
//
// The bodies below are original code written from the public specifications
// (RFC 1321 for MD5, FIPS 180-4 for SHA-1 and SHA-2, RFC 2104 for HMAC,
// RFC 4648 for base64). During development they were cross-checked against
// Python's hashlib, hmac and base64 over block-boundary lengths, empty
// inputs, over-long HMAC keys, surrogate pairs and invalid UTF-8 runs. The
// committed evidence is the Phlox recording (fixtures/script-oracle/hash.txt,
// hash.lsl and hash-cases.txt), not that cross-check.
//
// The three divergences that cannot be closed here are recorded in
// docs/found/Q343.md: the raw VM bytes versus a .NET string's re-encoding
// (identical for every string the pin can hold), the two-argument
// `llSHA256String` being unreachable from an LSL compile (builtins.txt 396
// declares one argument, and a second equal declaration in the compiler's
// unordered symbol multimap would make the lookup order platform-dependent)
// while remaining reachable from an SLua-level script, and the ASCII-only
// algorithm lowercasing proven equivalent to `ToLowerInvariant` below.

// ── The digest cores ──

uint32_t rotl32(uint32_t v, unsigned n) { return (v << n) | (v >> (32 - n)); }
uint32_t rotr32(uint32_t v, unsigned n) { return (v >> n) | (v << (32 - n)); }
uint64_t rotr64(uint64_t v, unsigned n) { return (v >> n) | (v << (64 - n)); }

uint32_t be32(const uint8_t *p) {
    return ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) | ((uint32_t)p[2] << 8) | (uint32_t)p[3];
}
uint64_t be64(const uint8_t *p) {
    uint64_t v = 0;
    for (int i = 0; i < 8; i++) v = (v << 8) | p[i];
    return v;
}
uint32_t le32(const uint8_t *p) {
    return (uint32_t)p[0] | ((uint32_t)p[1] << 8) | ((uint32_t)p[2] << 16) | ((uint32_t)p[3] << 24);
}

// MD5 (RFC 1321). The working words rotate: each step updates w[j] for
// j = 0, 3, 2, 1 (the RFC's call order FF(a,b,c,d), FF(d,a,b,c), FF(c,d,a,b),
// FF(b,c,d,a)), with the round function over the three words that follow it
// in the cycle and the first of those added after the rotation. The K table
// is the RFC's `T[i] = floor(abs(sin(i + 1)) * 2^32)`; both it and the round
// functions were checked against that definition at the full precision the
// floor needs.
void md5_transform(uint32_t state[4], const uint8_t block[64]) {
    static const uint32_t k[64] = {
        0xd76aa478u, 0xe8c7b756u, 0x242070dbu, 0xc1bdceeeu,
        0xf57c0fafu, 0x4787c62au, 0xa8304613u, 0xfd469501u,
        0x698098d8u, 0x8b44f7afu, 0xffff5bb1u, 0x895cd7beu,
        0x6b901122u, 0xfd987193u, 0xa679438eu, 0x49b40821u,
        0xf61e2562u, 0xc040b340u, 0x265e5a51u, 0xe9b6c7aau,
        0xd62f105du, 0x02441453u, 0xd8a1e681u, 0xe7d3fbc8u,
        0x21e1cde6u, 0xc33707d6u, 0xf4d50d87u, 0x455a14edu,
        0xa9e3e905u, 0xfcefa3f8u, 0x676f02d9u, 0x8d2a4c8au,
        0xfffa3942u, 0x8771f681u, 0x6d9d6122u, 0xfde5380cu,
        0xa4beea44u, 0x4bdecfa9u, 0xf6bb4b60u, 0xbebfbc70u,
        0x289b7ec6u, 0xeaa127fau, 0xd4ef3085u, 0x04881d05u,
        0xd9d4d039u, 0xe6db99e5u, 0x1fa27cf8u, 0xc4ac5665u,
        0xf4292244u, 0x432aff97u, 0xab9423a7u, 0xfc93a039u,
        0x655b59c3u, 0x8f0ccc92u, 0xffeff47du, 0x85845dd1u,
        0x6fa87e4fu, 0xfe2ce6e0u, 0xa3014314u, 0x4e0811a1u,
        0xf7537e82u, 0xbd3af235u, 0x2ad7d2bbu, 0xeb86d391u,
    };
    static const uint8_t s[64] = {
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
        5, 9,  14, 20, 5, 9,  14, 20, 5, 9,  14, 20, 5, 9,  14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    };
    uint32_t m[16];
    for (int i = 0; i < 16; i++) m[i] = le32(block + 4 * i);
    uint32_t w[4] = {state[0], state[1], state[2], state[3]};
    for (int i = 0; i < 64; i++) {
        int r = i % 4;
        int j = r == 0 ? 0 : r == 1 ? 3 : r == 2 ? 2 : 1;
        uint32_t x = w[(j + 1) % 4];
        uint32_t y = w[(j + 2) % 4];
        uint32_t z = w[(j + 3) % 4];
        uint32_t f;
        int g;
        if (i < 16) {
            f = (x & y) | (~x & z);
            g = i;
        } else if (i < 32) {
            f = (x & z) | (y & ~z);
            g = (5 * i + 1) & 15;
        } else if (i < 48) {
            f = x ^ y ^ z;
            g = (3 * i + 5) & 15;
        } else {
            f = y ^ (x | ~z);
            g = (7 * i) & 15;
        }
        w[j] = rotl32(w[j] + f + m[g] + k[i], s[i]) + x;
    }
    state[0] += w[0];
    state[1] += w[1];
    state[2] += w[2];
    state[3] += w[3];
}

// SHA-1 (FIPS 180-4).
void sha1_transform(uint32_t state[5], const uint8_t block[64]) {
    uint32_t w[80];
    for (int i = 0; i < 16; i++) w[i] = be32(block + 4 * i);
    for (int i = 16; i < 80; i++) w[i] = rotl32(w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16], 1);
    uint32_t a = state[0], b = state[1], c = state[2], d = state[3], e = state[4];
    for (int t = 0; t < 80; t++) {
        uint32_t f, k;
        if (t < 20) {
            f = (b & c) | (~b & d);
            k = 0x5a827999u;
        } else if (t < 40) {
            f = b ^ c ^ d;
            k = 0x6ed9eba1u;
        } else if (t < 60) {
            f = (b & c) | (b & d) | (c & d);
            k = 0x8f1bbcdcu;
        } else {
            f = b ^ c ^ d;
            k = 0xca62c1d6u;
        }
        uint32_t tmp = rotl32(a, 5) + f + e + k + w[t];
        e = d;
        d = c;
        c = rotl32(b, 30);
        b = a;
        a = tmp;
    }
    state[0] += a;
    state[1] += b;
    state[2] += c;
    state[3] += d;
    state[4] += e;
}

// SHA-256 (FIPS 180-4). The K table is the first 32 bits of the fractional
// parts of the cube roots of the first 64 primes.
void sha256_transform(uint32_t state[8], const uint8_t block[64]) {
    static const uint32_t k[64] = {
        0x428a2f98u, 0x71374491u, 0xb5c0fbcfu, 0xe9b5dba5u, 0x3956c25bu, 0x59f111f1u, 0x923f82a4u,
        0xab1c5ed5u, 0xd807aa98u, 0x12835b01u, 0x243185beu, 0x550c7dc3u, 0x72be5d74u, 0x80deb1feu,
        0x9bdc06a7u, 0xc19bf174u, 0xe49b69c1u, 0xefbe4786u, 0x0fc19dc6u, 0x240ca1ccu, 0x2de92c6fu,
        0x4a7484aau, 0x5cb0a9dcu, 0x76f988dau, 0x983e5152u, 0xa831c66du, 0xb00327c8u, 0xbf597fc7u,
        0xc6e00bf3u, 0xd5a79147u, 0x06ca6351u, 0x14292967u, 0x27b70a85u, 0x2e1b2138u, 0x4d2c6dfcu,
        0x53380d13u, 0x650a7354u, 0x766a0abbu, 0x81c2c92eu, 0x92722c85u, 0xa2bfe8a1u, 0xa81a664bu,
        0xc24b8b70u, 0xc76c51a3u, 0xd192e819u, 0xd6990624u, 0xf40e3585u, 0x106aa070u, 0x19a4c116u,
        0x1e376c08u, 0x2748774cu, 0x34b0bcb5u, 0x391c0cb3u, 0x4ed8aa4au, 0x5b9cca4fu, 0x682e6ff3u,
        0x748f82eeu, 0x78a5636fu, 0x84c87814u, 0x8cc70208u, 0x90befffau, 0xa4506cebu, 0xbef9a3f7u,
        0xc67178f2u,
    };
    uint32_t w[64];
    for (int i = 0; i < 16; i++) w[i] = be32(block + 4 * i);
    for (int i = 16; i < 64; i++) {
        uint32_t s0 = rotr32(w[i - 15], 7) ^ rotr32(w[i - 15], 18) ^ (w[i - 15] >> 3);
        uint32_t s1 = rotr32(w[i - 2], 17) ^ rotr32(w[i - 2], 19) ^ (w[i - 2] >> 10);
        w[i] = s1 + w[i - 7] + s0 + w[i - 16];
    }
    uint32_t a = state[0], b = state[1], c = state[2], d = state[3];
    uint32_t e = state[4], f = state[5], g = state[6], h = state[7];
    for (int t = 0; t < 64; t++) {
        uint32_t s1 = rotr32(e, 6) ^ rotr32(e, 11) ^ rotr32(e, 25);
        uint32_t ch = (e & f) ^ (~e & g);
        uint32_t t1 = h + s1 + ch + k[t] + w[t];
        uint32_t s0 = rotr32(a, 2) ^ rotr32(a, 13) ^ rotr32(a, 22);
        uint32_t maj = (a & b) ^ (a & c) ^ (b & c);
        uint32_t t2 = s0 + maj;
        h = g;
        g = f;
        f = e;
        e = d + t1;
        d = c;
        c = b;
        b = a;
        a = t1 + t2;
    }
    state[0] += a;
    state[1] += b;
    state[2] += c;
    state[3] += d;
    state[4] += e;
    state[5] += f;
    state[6] += g;
    state[7] += h;
}

// SHA-384 and SHA-512 (FIPS 180-4), one transform: SHA-384 differs from
// SHA-512 only in its initial values. The K tables are the first 64 bits of
// the fractional parts of the cube roots of the first 64 (SHA-256's,
// widened) and 80 primes.
void sha512_transform(uint64_t state[8], const uint8_t block[128]) {
    static const uint64_t k[80] = {
        0x428a2f98d728ae22ull, 0x7137449123ef65cdull, 0xb5c0fbcfec4d3b2full, 0xe9b5dba58189dbbcull,
        0x3956c25bf348b538ull, 0x59f111f1b605d019ull, 0x923f82a4af194f9bull, 0xab1c5ed5da6d8118ull,
        0xd807aa98a3030242ull, 0x12835b0145706fbeull, 0x243185be4ee4b28cull, 0x550c7dc3d5ffb4e2ull,
        0x72be5d74f27b896full, 0x80deb1fe3b1696b1ull, 0x9bdc06a725c71235ull, 0xc19bf174cf692694ull,
        0xe49b69c19ef14ad2ull, 0xefbe4786384f25e3ull, 0x0fc19dc68b8cd5b5ull, 0x240ca1cc77ac9c65ull,
        0x2de92c6f592b0275ull, 0x4a7484aa6ea6e483ull, 0x5cb0a9dcbd41fbd4ull, 0x76f988da831153b5ull,
        0x983e5152ee66dfabull, 0xa831c66d2db43210ull, 0xb00327c898fb213full, 0xbf597fc7beef0ee4ull,
        0xc6e00bf33da88fc2ull, 0xd5a79147930aa725ull, 0x06ca6351e003826full, 0x142929670a0e6e70ull,
        0x27b70a8546d22ffcull, 0x2e1b21385c26c926ull, 0x4d2c6dfc5ac42aedull, 0x53380d139d95b3dfull,
        0x650a73548baf63deull, 0x766a0abb3c77b2a8ull, 0x81c2c92e47edaee6ull, 0x92722c851482353bull,
        0xa2bfe8a14cf10364ull, 0xa81a664bbc423001ull, 0xc24b8b70d0f89791ull, 0xc76c51a30654be30ull,
        0xd192e819d6ef5218ull, 0xd69906245565a910ull, 0xf40e35855771202aull, 0x106aa07032bbd1b8ull,
        0x19a4c116b8d2d0c8ull, 0x1e376c085141ab53ull, 0x2748774cdf8eeb99ull, 0x34b0bcb5e19b48a8ull,
        0x391c0cb3c5c95a63ull, 0x4ed8aa4ae3418acbull, 0x5b9cca4f7763e373ull, 0x682e6ff3d6b2b8a3ull,
        0x748f82ee5defb2fcull, 0x78a5636f43172f60ull, 0x84c87814a1f0ab72ull, 0x8cc702081a6439ecull,
        0x90befffa23631e28ull, 0xa4506cebde82bde9ull, 0xbef9a3f7b2c67915ull, 0xc67178f2e372532bull,
        0xca273eceea26619cull, 0xd186b8c721c0c207ull, 0xeada7dd6cde0eb1eull, 0xf57d4f7fee6ed178ull,
        0x06f067aa72176fbaull, 0x0a637dc5a2c898a6ull, 0x113f9804bef90daeull, 0x1b710b35131c471bull,
        0x28db77f523047d84ull, 0x32caab7b40c72493ull, 0x3c9ebe0a15c9bebcull, 0x431d67c49c100d4cull,
        0x4cc5d4becb3e42b6ull, 0x597f299cfc657e2aull, 0x5fcb6fab3ad6faecull, 0x6c44198c4a475817ull,
    };
    uint64_t w[80];
    for (int i = 0; i < 16; i++) w[i] = be64(block + 8 * i);
    for (int i = 16; i < 80; i++) {
        uint64_t s0 = rotr64(w[i - 15], 1) ^ rotr64(w[i - 15], 8) ^ (w[i - 15] >> 7);
        uint64_t s1 = rotr64(w[i - 2], 19) ^ rotr64(w[i - 2], 61) ^ (w[i - 2] >> 6);
        w[i] = s1 + w[i - 7] + s0 + w[i - 16];
    }
    uint64_t a = state[0], b = state[1], c = state[2], d = state[3];
    uint64_t e = state[4], f = state[5], g = state[6], h = state[7];
    for (int t = 0; t < 80; t++) {
        uint64_t s1 = rotr64(e, 14) ^ rotr64(e, 18) ^ rotr64(e, 41);
        uint64_t ch = (e & f) ^ (~e & g);
        uint64_t t1 = h + s1 + ch + k[t] + w[t];
        uint64_t s0 = rotr64(a, 28) ^ rotr64(a, 34) ^ rotr64(a, 39);
        uint64_t maj = (a & b) ^ (a & c) ^ (b & c);
        uint64_t t2 = s0 + maj;
        h = g;
        g = f;
        f = e;
        e = d + t1;
        d = c;
        c = b;
        b = a;
        a = t1 + t2;
    }
    state[0] += a;
    state[1] += b;
    state[2] += c;
    state[3] += d;
    state[4] += e;
    state[5] += f;
    state[6] += g;
    state[7] += h;
}

// ── The streaming shell ──

enum class Digest { Md5, Sha1, Sha256, Sha384, Sha512 };

size_t digest_bytes(Digest algo) {
    switch (algo) {
    case Digest::Md5:
        return 16;
    case Digest::Sha1:
        return 20;
    case Digest::Sha256:
        return 32;
    case Digest::Sha384:
        return 48;
    case Digest::Sha512:
        return 64;
    }
    return 0;
}

struct DigestState {
    Digest algo = Digest::Md5;
    uint32_t state32[8];
    uint64_t state64[8];
    uint64_t bytes = 0;
    uint8_t block[128];
    size_t used = 0;

    void init(Digest a);
    void update(const uint8_t *data, size_t len);
    void final(uint8_t *out);

private:
    void feed(const uint8_t *data, size_t len);
    void transform_block();
};

void DigestState::init(Digest a) {
    algo = a;
    bytes = 0;
    used = 0;
    switch (a) {
    case Digest::Md5:
        state32[0] = 0x67452301u;
        state32[1] = 0xefcdab89u;
        state32[2] = 0x98badcfeu;
        state32[3] = 0x10325476u;
        break;
    case Digest::Sha1:
        state32[0] = 0x67452301u;
        state32[1] = 0xefcdab89u;
        state32[2] = 0x98badcfeu;
        state32[3] = 0x10325476u;
        state32[4] = 0xc3d2e1f0u;
        break;
    case Digest::Sha256: {
        // The first 32 bits of the fractional parts of the square roots of
        // the first 8 primes.
        static const uint32_t h[8] = {0x6a09e667u, 0xbb67ae85u, 0x3c6ef372u, 0xa54ff53au,
                                      0x510e527fu, 0x9b05688cu, 0x1f83d9abu, 0x5be0cd19u};
        memcpy(state32, h, sizeof(h));
        break;
    }
    case Digest::Sha384: {
        // The same rule over the 9th through 16th primes.
        static const uint64_t h[8] = {0xcbbb9d5dc1059ed8ull, 0x629a292a367cd507ull, 0x9159015a3070dd17ull,
                                      0x152fecd8f70e5939ull, 0x67332667ffc00b31ull, 0x8eb44a8768581511ull,
                                      0xdb0c2e0d64f98fa7ull, 0x47b5481dbefa4fa4ull};
        memcpy(state64, h, sizeof(h));
        break;
    }
    case Digest::Sha512: {
        static const uint64_t h[8] = {0x6a09e667f3bcc908ull, 0xbb67ae8584caa73bull, 0x3c6ef372fe94f82bull,
                                      0xa54ff53a5f1d36f1ull, 0x510e527fade682d1ull, 0x9b05688c2b3e6c1full,
                                      0x1f83d9abfb41bd6bull, 0x5be0cd19137e2179ull};
        memcpy(state64, h, sizeof(h));
        break;
    }
    }
}

void DigestState::feed(const uint8_t *data, size_t len) {
    const size_t block_size = (algo == Digest::Sha384 || algo == Digest::Sha512) ? 128 : 64;
    while (len > 0) {
        size_t take = block_size - used;
        if (take > len) take = len;
        memcpy(block + used, data, take);
        used += take;
        data += take;
        len -= take;
        if (used == block_size) {
            transform_block();
            used = 0;
        }
    }
}

void DigestState::transform_block() {
    switch (algo) {
    case Digest::Md5:
        md5_transform(state32, block);
        break;
    case Digest::Sha1:
        sha1_transform(state32, block);
        break;
    case Digest::Sha256:
        sha256_transform(state32, block);
        break;
    case Digest::Sha384:
    case Digest::Sha512:
        sha512_transform(state64, block);
        break;
    }
}

void DigestState::update(const uint8_t *data, size_t len) {
    bytes += len;
    feed(data, len);
}

void DigestState::final(uint8_t *out) {
    const bool wide = algo == Digest::Sha384 || algo == Digest::Sha512;
    const size_t block_size = wide ? 128 : 64;
    const size_t len_field = wide ? 16 : 8;
    // The length in bits. The VM heap bounds the length fed far below 2^61
    // bytes, so the count cannot overflow.
    const uint64_t bits = bytes * 8;
    uint8_t pad0 = 0x80;
    feed(&pad0, 1);
    size_t zeros = (block_size - len_field - used % block_size) % block_size;
    static const uint8_t zero = 0;
    for (size_t i = 0; i < zeros; i++) feed(&zero, 1);
    uint8_t lenbuf[16] = {0};
    if (algo == Digest::Md5) {
        // MD5 carries a 64-bit little-endian bit count.
        for (int i = 0; i < 8; i++) lenbuf[i] = static_cast<uint8_t>(bits >> (8 * i));
    } else {
        // SHA-1 and SHA-2 carry a 128-bit big-endian bit count; the high
        // word cannot be set at the lengths the VM heap allows.
        for (int i = 0; i < 8; i++) lenbuf[(wide ? 16 : 8) - 8 + i] = static_cast<uint8_t>(bits >> (8 * (7 - i)));
    }
    feed(lenbuf, len_field);
    size_t dlen = digest_bytes(algo);
    if (algo == Digest::Md5) {
        // MD5 states serialize little endian; the SHA family big endian.
        for (size_t i = 0; i < 4; i++)
            for (int j = 0; j < 4; j++) out[4 * i + j] = static_cast<uint8_t>(state32[i] >> (8 * j));
    } else if (!wide) {
        for (size_t i = 0; i < dlen / 4; i++)
            for (int j = 0; j < 4; j++) out[4 * i + j] = static_cast<uint8_t>(state32[i] >> (8 * (3 - j)));
    } else {
        for (size_t i = 0; i < dlen / 8; i++)
            for (int j = 0; j < 8; j++) out[8 * i + j] = static_cast<uint8_t>(state64[i] >> (8 * (7 - j)));
    }
}

void digest(Digest algo, const uint8_t *data, size_t len, uint8_t *out) {
    DigestState state;
    state.init(algo);
    state.update(data, len);
    state.final(out);
}

// HMAC (RFC 2104, as .NET's HMAC classes run it): a key longer than the
// block is hashed first, then the inner and outer passes run over the
// block-sized key with the 0x36 and 0x5c pads.
void hmac(Digest algo, const uint8_t *key, size_t key_len, const uint8_t *msg, size_t msg_len, uint8_t *out) {
    const size_t block = (algo == Digest::Sha384 || algo == Digest::Sha512) ? 128 : 64;
    const size_t dlen = digest_bytes(algo);
    uint8_t key_block[128];
    memset(key_block, 0, block);
    if (key_len > block) {
        digest(algo, key, key_len, key_block);
    } else {
        memcpy(key_block, key, key_len);
    }
    uint8_t inner[64];
    uint8_t pad[128];
    DigestState state;
    state.init(algo);
    for (size_t i = 0; i < block; i++) pad[i] = static_cast<uint8_t>(key_block[i] ^ 0x36);
    state.update(pad, block);
    state.update(msg, msg_len);
    state.final(inner);
    state.init(algo);
    for (size_t i = 0; i < block; i++) pad[i] = static_cast<uint8_t>(key_block[i] ^ 0x5c);
    state.update(pad, block);
    state.update(inner, dlen);
    state.final(out);
}

// ── hex, base64 and the UTF-16 walk ──

// The pin's hex form: lowercase ASCII (LSLSystemAPI.cs 15928 and the other
// return sites named above).
void hex_lower(const uint8_t *data, size_t len, char *out) {
    static const char digits[] = "0123456789abcdef";
    for (size_t i = 0; i < len; i++) {
        out[2 * i] = digits[data[i] >> 4];
        out[2 * i + 1] = digits[data[i] & 15];
    }
    out[2 * len] = '\0';
}

// RFC 4648 base64 with padding — `Convert.ToBase64String` (LSLSystemAPI.cs
// 16021).
std::string base64_encode(const uint8_t *data, size_t len) {
    static const char alphabet[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string out;
    out.reserve(((len + 2) / 3) * 4);
    size_t i = 0;
    for (; i + 3 <= len; i += 3) {
        uint32_t v = ((uint32_t)data[i] << 16) | ((uint32_t)data[i + 1] << 8) | (uint32_t)data[i + 2];
        out.push_back(alphabet[(v >> 18) & 63]);
        out.push_back(alphabet[(v >> 12) & 63]);
        out.push_back(alphabet[(v >> 6) & 63]);
        out.push_back(alphabet[v & 63]);
    }
    size_t rest = len - i;
    if (rest == 1) {
        uint32_t v = (uint32_t)data[i] << 16;
        out.push_back(alphabet[(v >> 18) & 63]);
        out.push_back(alphabet[(v >> 12) & 63]);
        out.push_back('=');
        out.push_back('=');
    } else if (rest == 2) {
        uint32_t v = ((uint32_t)data[i] << 16) | ((uint32_t)data[i + 1] << 8);
        out.push_back(alphabet[(v >> 18) & 63]);
        out.push_back(alphabet[(v >> 12) & 63]);
        out.push_back(alphabet[(v >> 6) & 63]);
        out.push_back('=');
    }
    return out;
}

// The UTF-16 code units `llHash` walks: the units a .NET string holds for
// these bytes, surrogate pairs for the supplementary ones. Invalid runs take
// one U+FFFD per maximal subpart, the rule .NET's UTF-8 decoder replaces
// with; the digests never see invalid bytes from the pin, which cannot hold
// them, but a VM string can, and this is the closest rule to it (found
// file).
struct Utf16Walk {
    const uint8_t *data;
    size_t len;
    size_t pos = 0;
    uint16_t pending = 0;

    bool next(uint16_t &unit) {
        if (pending != 0) {
            unit = pending;
            pending = 0;
            return true;
        }
        if (pos >= len) return false;
        uint8_t b = data[pos];
        if (b < 0x80) {
            pos++;
            unit = b;
            return true;
        }
        if (b >= 0xc2 && b <= 0xdf) {
            if (pos + 1 < len && (data[pos + 1] & 0xc0) == 0x80) {
                unit = static_cast<uint16_t>(((b & 0x1f) << 6) | (data[pos + 1] & 0x3f));
                pos += 2;
                return true;
            }
            pos++;
            unit = 0xfffd;
            return true;
        }
        if (b >= 0xe0 && b <= 0xef) {
            if (pos + 1 >= len) {
                pos++;
                unit = 0xfffd;
                return true;
            }
            uint8_t b1 = data[pos + 1];
            bool ok1 = b == 0xe0 ? (b1 >= 0xa0 && b1 <= 0xbf)
                     : b == 0xed ? (b1 >= 0x80 && b1 <= 0x9f)
                                 : (b1 >= 0x80 && b1 <= 0xbf);
            if (!ok1) {
                pos++;
                unit = 0xfffd;
                return true;
            }
            if (pos + 2 >= len || (data[pos + 2] & 0xc0) != 0x80) {
                pos += 2;
                unit = 0xfffd;
                return true;
            }
            uint32_t cp = ((uint32_t)(b & 0x0f) << 12) | ((uint32_t)(b1 & 0x3f) << 6) | (data[pos + 2] & 0x3f);
            pos += 3;
            unit = static_cast<uint16_t>(cp);
            return true;
        }
        if (b >= 0xf0 && b <= 0xf4) {
            if (pos + 1 >= len) {
                pos++;
                unit = 0xfffd;
                return true;
            }
            uint8_t b1 = data[pos + 1];
            bool ok1 = b == 0xf0 ? (b1 >= 0x90 && b1 <= 0xbf)
                     : b == 0xf4 ? (b1 >= 0x80 && b1 <= 0x8f)
                                 : (b1 >= 0x80 && b1 <= 0xbf);
            if (!ok1) {
                pos++;
                unit = 0xfffd;
                return true;
            }
            if (pos + 2 >= len || (data[pos + 2] & 0xc0) != 0x80) {
                pos += 2;
                unit = 0xfffd;
                return true;
            }
            if (pos + 3 >= len || (data[pos + 3] & 0xc0) != 0x80) {
                pos += 3;
                unit = 0xfffd;
                return true;
            }
            uint32_t cp =
                ((uint32_t)(b & 0x07) << 18) | ((uint32_t)(b1 & 0x3f) << 12) |
                ((uint32_t)(data[pos + 2] & 0x3f) << 6) | (data[pos + 3] & 0x3f);
            pos += 4;
            uint32_t v = cp - 0x10000;
            unit = static_cast<uint16_t>(0xd800 + (v >> 10));
            pending = static_cast<uint16_t>(0xdc00 + (v & 0x3ff));
            return true;
        }
        pos++;
        unit = 0xfffd;
        return true;
    }
};

// ── The shout path ──

// SlConst.cs 77: the channel the pin's ShoutError speaks on.
constexpr int32_t kDebugChannel = 2147483647;

// LSLSystemAPI.cs 1563 and 1573-1582: CapChatBytes cuts to MaxChatBytes =
// 1024 UTF-8 bytes; a multibyte character the cut would split is dropped
// whole. The C# runs on a .NET string (a character-count fast path, then
// the encoded length); the bytes here are already the encoding for every
// string the pin can hold, so the length check subsumes the fast path and
// the cut walk reads the same bytes at the same indices.
std::string cap_chat_bytes(const std::string &text) {
    const size_t max = 1024;
    if (text.size() <= max) {
        return text;
    }
    size_t cut = max;
    while (cut > 0 && (static_cast<unsigned char>(text[cut]) & 0xC0) == 0x80) {
        cut--;
    }
    return text.substr(0, cut);
}

// The pin's ShoutError (LSLSystemAPI.cs 658-662) through this environment's
// chat path: "Script error: " plus the detail, capped as above, spoken on
// DEBUG_CHANNEL as Say chat. The default-script run captures it as its
// first say when it comes first; a region session appends it to the drive's
// outbox under the same guards and caps llSay's own run there; a quanta
// session and a context-less host drop it. The script keeps running either
// way — the pin sleeps nothing and kills nothing here.
void host_shout(lua_State *L, const std::string &detail) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return;
    }
    auto *record = static_cast<HostRecord *>(script->getHostContext());
    if (record == nullptr) {
        return;
    }
    std::string text = cap_chat_bytes("Script error: " + detail);
    switch (record->chat_sink) {
    case ChatSink::FirstSay: {
        auto *say = static_cast<SayRecord *>(record);
        // The guards llSay runs above: one say per run, none after a bad
        // one, none off the owning thread.
        if (say->have || say->bad) {
            return;
        }
        if (std::this_thread::get_id() != say->owner) {
            say->off_thread = true;
            say->bad = true;
            return;
        }
        say->channel = kDebugChannel;
        say->message = text;
        say->have = true;
        return;
    }
    case ChatSink::Outbox: {
        auto *start = static_cast<StartRecord *>(record);
        // The guards and caps ll_start_say runs, the shout counting as the
        // one say it is.
        if (start->bad || start->truncated) {
            return;
        }
        if (std::this_thread::get_id() != start->owner) {
            start->off_thread = true;
            start->bad = true;
            return;
        }
        if (start->count >= FERROAN_EXECUTOR_START_SAYS) {
            start->truncated = true;
            start->trunc_says = true;
            start->trunc_observed = static_cast<size_t>(start->count) + 1;
            return;
        }
        if (start->bytes + text.size() > FERROAN_EXECUTOR_START_SAY_BYTES) {
            start->truncated = true;
            start->trunc_bytes = true;
            start->trunc_observed = start->bytes + text.size();
            return;
        }
        size_t at = start->packed.size();
        start->packed.resize(at + 8 + text.size());
        put_i32(start->packed.data() + at, kDebugChannel);
        put_u32(start->packed.data() + at + 4, static_cast<uint32_t>(text.size()));
        memcpy(start->packed.data() + at + 8, text.data(), text.size());
        start->count += 1;
        start->bytes += text.size();
        return;
    }
    case ChatSink::None:
        break;
    }
}

// The pin matches the algorithm with `(algorithm ?? "").ToLowerInvariant()`
// (LSLSystemAPI.cs 15949 and 16000). The only non-ASCII characters
// ToLowerInvariant maps to ASCII are U+0130 (to "i" plus a combining dot,
// so the result is not ASCII either) and U+212A (to "k"), and neither 'i'
// nor 'k' appears in md5, sha1, sha256, sha384, sha512 or md5_sha1, so
// ASCII-only lowercasing matches exactly the same strings as the invariant
// one on every input. The shout carries the algorithm as written, the way
// the pin's concatenation does.
std::string ascii_lower(const char *text, size_t len) {
    std::string out(text, len);
    for (char &c : out) {
        if (c >= 'A' && c <= 'Z') {
            c = static_cast<char>(c - 'A' + 'a');
        }
    }
    return out;
}

// `src + ":" + nonce.ToString()` — the input both nonce forms hash
// (LSLSystemAPI.cs 15925 and 15987). std::to_string writes the decimal
// `int.ToString()` writes for every int32, the '-' included.
std::string with_nonce(const char *src, size_t src_len, int32_t nonce) {
    std::string input(src, src_len);
    input += ':';
    input += std::to_string(nonce);
    return input;
}

// The hex push the string digests share, the way the engine's own string
// builtins push (lll.cpp 819).
void push_hex_digest(lua_State *L, Digest algo, const char *data, size_t len) {
    uint8_t out[64];
    digest(algo, reinterpret_cast<const uint8_t *>(data), len, out);
    char hex[2 * 64 + 1];
    hex_lower(out, digest_bytes(algo), hex);
    lua_pushlstring(L, hex, 2 * digest_bytes(algo));
}

// ── The entries ──
//
// A wrong-typed or missing argument raises through the Lua error path the
// engine's own builtins raise on (lll.cpp 817), which faults the script the
// same way; an LSL compile cannot produce one, the type system rejects the
// call first.

int ll_md5_string(lua_State *L) {
    // LSLSystemAPI.cs 15923-15928: MD5 of the UTF-8 of `src + ":" +
    // nonce.ToString()`, lowercase hex.
    size_t src_len = 0;
    const char *src = luaL_checklstring(L, 1, &src_len);
    int32_t nonce = static_cast<int32_t>(luaL_checkinteger(L, 2));
    std::string input = with_nonce(src, src_len, nonce);
    push_hex_digest(L, Digest::Md5, input.data(), input.size());
    return 1;
}

int ll_sha1_string(lua_State *L) {
    // LSLSystemAPI.cs 15931-15935: SHA-1 of the UTF-8 of `src ?? ""`.
    size_t src_len = 0;
    const char *src = luaL_checklstring(L, 1, &src_len);
    push_hex_digest(L, Digest::Sha1, src, src_len);
    return 1;
}

int ll_sha256_string(lua_State *L) {
    // LSLSystemAPI.cs 21560-21564 (one argument: SHA-256 of the UTF-8 of
    // `src ?? ""`, lowercase hex) and 15985-15988 (two: the same over
    // `src + ":" + nonce`, which is what llComputeHash(..., "sha256")
    // writes). builtins.txt 396 declares only the one-argument form, so the
    // two-argument call reaches this entry only from an SLua-level script;
    // the count dispatch covers both. iwSHA256String (15937-15941) imports
    // this entry through ll.SHA256String and is the one-argument hex.
    size_t src_len = 0;
    const char *src = luaL_checklstring(L, 1, &src_len);
    if (lua_gettop(L) >= 2) {
        int32_t nonce = static_cast<int32_t>(luaL_checkinteger(L, 2));
        std::string input = with_nonce(src, src_len, nonce);
        push_hex_digest(L, Digest::Sha256, input.data(), input.size());
        return 1;
    }
    push_hex_digest(L, Digest::Sha256, src, src_len);
    return 1;
}

int ll_sha256_plain(lua_State *L) {
    // LSLSystemAPI.cs 12436-12439: osSHA256, the ungated one-argument hex —
    // the same value llSHA256String(src) writes. It imports ll.SHA256, its
    // own entry because the imported name differs from SHA256String's.
    size_t src_len = 0;
    const char *src = luaL_checklstring(L, 1, &src_len);
    push_hex_digest(L, Digest::Sha256, src, src_len);
    return 1;
}

int ll_compute_hash(lua_State *L) {
    // LSLSystemAPI.cs 15943-15984: the named algorithm over the UTF-8 of
    // `src ?? ""`, lowercase hex. `md5_sha1` is the SL-specific form (the
    // comment there says so): the SHA-1 of the lowercase-hex MD5 of the
    // data. There is no sha224 case — the plan's question 2 settled on the
    // pin's set. An unknown name shouts the pin's text with the algorithm
    // as written and returns the empty string.
    size_t src_len = 0;
    const char *src = luaL_checklstring(L, 1, &src_len);
    size_t algo_len = 0;
    const char *algo = luaL_checklstring(L, 2, &algo_len);
    std::string name = ascii_lower(algo, algo_len);
    Digest algo_digest = Digest::Md5;
    bool md5_sha1 = false;
    if (name == "md5") {
        algo_digest = Digest::Md5;
    } else if (name == "sha1") {
        algo_digest = Digest::Sha1;
    } else if (name == "sha256") {
        algo_digest = Digest::Sha256;
    } else if (name == "sha384") {
        algo_digest = Digest::Sha384;
    } else if (name == "sha512") {
        algo_digest = Digest::Sha512;
    } else if (name == "md5_sha1") {
        md5_sha1 = true;
    } else {
        host_shout(L, "llComputeHash: unsupported algorithm '" + std::string(algo, algo_len) + "'");
        lua_pushlstring(L, "", 0);
        return 1;
    }
    if (md5_sha1) {
        uint8_t md5[16];
        digest(Digest::Md5, reinterpret_cast<const uint8_t *>(src), src_len, md5);
        char md5_hex[33];
        hex_lower(md5, 16, md5_hex);
        push_hex_digest(L, Digest::Sha1, md5_hex, 32);
        return 1;
    }
    push_hex_digest(L, algo_digest, src, src_len);
    return 1;
}

int ll_hmac(lua_State *L) {
    // LSLSystemAPI.cs 15990-16022: RFC 2104 HMAC over the UTF-8 of the
    // message with the UTF-8 of the private key, base64. builtins.txt 241
    // names the first two parameters (private_key, msg) in the opposite
    // order; names are positional decoration and the compiled script passes
    // by position, so the entry reads the Phlox order the pin's signature
    // gives — msg, privateKey, algorithm — which the brief names as the
    // pass. An unknown name (sha224 is not one) shouts and returns the
    // empty string.
    size_t msg_len = 0;
    const char *msg = luaL_checklstring(L, 1, &msg_len);
    size_t key_len = 0;
    const char *key = luaL_checklstring(L, 2, &key_len);
    size_t algo_len = 0;
    const char *algo = luaL_checklstring(L, 3, &algo_len);
    std::string name = ascii_lower(algo, algo_len);
    Digest algo_digest;
    if (name == "md5") {
        algo_digest = Digest::Md5;
    } else if (name == "sha1") {
        algo_digest = Digest::Sha1;
    } else if (name == "sha256") {
        algo_digest = Digest::Sha256;
    } else if (name == "sha384") {
        algo_digest = Digest::Sha384;
    } else if (name == "sha512") {
        algo_digest = Digest::Sha512;
    } else {
        host_shout(L, "llHMAC: unsupported algorithm '" + std::string(algo, algo_len) + "'");
        lua_pushlstring(L, "", 0);
        return 1;
    }
    uint8_t out[64];
    hmac(algo_digest, reinterpret_cast<const uint8_t *>(key), key_len, reinterpret_cast<const uint8_t *>(msg), msg_len,
         out);
    std::string b64 = base64_encode(out, digest_bytes(algo_digest));
    lua_pushlstring(L, b64.data(), b64.size());
    return 1;
}

int ll_hash(lua_State *L) {
    // LSLSystemAPI.cs 21408-21419: DJB2 from 5381 over the UTF-16 code
    // units of the string, unchecked int32 wrap; null or empty reads as 0.
    // The walk yields the units a .NET string would hold for these bytes.
    size_t len = 0;
    const char *src = luaL_checklstring(L, 1, &len);
    Utf16Walk walk{reinterpret_cast<const uint8_t *>(src), len};
    uint16_t unit = 0;
    uint32_t hash = 5381;
    bool any = false;
    while (walk.next(unit)) {
        any = true;
        hash = hash * 33 + unit;
    }
    luaSL_pushnativeinteger(L, any ? static_cast<int32_t>(hash) : 0);
    return 1;
}

void register_hashes(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_md5_string, "MD5String");
        lua_rawsetfield(L, -2, "MD5String");
        lua_pushcfunction(L, ll_sha1_string, "SHA1String");
        lua_rawsetfield(L, -2, "SHA1String");
        lua_pushcfunction(L, ll_sha256_string, "SHA256String");
        lua_rawsetfield(L, -2, "SHA256String");
        lua_pushcfunction(L, ll_sha256_plain, "SHA256");
        lua_rawsetfield(L, -2, "SHA256");
        lua_pushcfunction(L, ll_compute_hash, "ComputeHash");
        lua_rawsetfield(L, -2, "ComputeHash");
        lua_pushcfunction(L, ll_hmac, "HMAC");
        lua_rawsetfield(L, -2, "HMAC");
        lua_pushcfunction(L, ll_hash, "Hash");
        lua_rawsetfield(L, -2, "Hash");
    }
    lua_pop(L, 1);
}

// The F1.9 family installs into both builtin tables from this one setup
// (Q336's pattern), at the same three sites: the default-script run, the
// region start and the quanta sessions. The imported names are the LSL
// names minus their first two characters (LSLCompiler.cpp 2066-2071):
// MD5String, SHA1String, SHA256String, SHA256 (osSHA256), ComputeHash,
// HMAC and Hash.
void populate_hashes(IEnvironment &, lua_State *L) {
    register_hashes(L, "ll");
    register_hashes(L, "llcompat");
}

extern "C" FerroanRegion *ferroan_executor_region_open(const uint8_t *source, size_t len, int32_t change,
                                                       int run, float sim_fps, float time_dilation,
                                                       uint8_t *says, size_t says_cap, size_t *says_len,
                                                       int *truncated, int *trunc_says, int *trunc_bytes,
                                                       size_t *trunc_observed, int *queued_state_entry,
                                                       int *queued_changed, int *ran_state_entry,
                                                       int *ran_changed, float *sleep, int *finished,
                                                       int *killed, char *err, size_t err_cap) {
    if (says_len == nullptr || truncated == nullptr || trunc_says == nullptr || trunc_bytes == nullptr ||
        trunc_observed == nullptr || queued_state_entry == nullptr || queued_changed == nullptr ||
        ran_state_entry == nullptr || ran_changed == nullptr || sleep == nullptr || finished == nullptr ||
        killed == nullptr) {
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
    *killed = 0;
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
        // A region session routes every say, shouts included, into the
        // drive's outbox in order (LSLSystemAPI.cs 658-662).
        session->record.chat_sink = ChatSink::Outbox;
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
            int code = drive_region_start(*session, out, err, err_cap);
            if (code != 0) {
                // The says the drive made before the fault leave the shim
                // with it, as the pin's llSay has already published them
                // (LSLSystemAPI.cs 1542). The fault text stays in err; on
                // the kill code (3) `killed` says the fault is the pin's
                // TerminateWithError stop, not an ordinary refusal (Q336).
                copy_faulted_record(*session, says, says_cap, says_len, truncated, trunc_says,
                                    trunc_bytes, trunc_observed);
                if (code == 3) {
                    *killed = 1;
                }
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
            // (LSLSystemAPI.cs 1542). The fault text stays in err; the
            // kill code (3) leaves as the drive wrote it (Q336).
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

struct PrintRecord : HostRecord {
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

// A quanta script sees the memory functions, the F1.2 family and the F1.9
// hash family too, the same bindings the default-script run installs, so a
// scheduled script and a default script resolve `ll.Floor` and the other
// three the same way (Q336). The Say replacement is not installed here: the
// quanta host context is the print record, not the say record `ll.Say`
// reads, and the hash family's shout path drops there the same way — a
// quanta script has no chat to shout into.
void populate_print(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    populate_intconv(environment, L);
    populate_hashes(environment, L);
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
