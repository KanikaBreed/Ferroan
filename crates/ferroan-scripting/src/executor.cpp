// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// C++ shim over Linden's Executor. This is the D13 exception in D123.
// It is MIT, like the engine it links. The Rust crate calls only the
// functions in ferroan_executor.h.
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
#include "Luau/ParseResult.h"
#include "Luau/Script.h"

#include <chrono>
#include <cmath>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <deque>
#include <exception>
#include <limits>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <type_traits>
#include <utility>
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

// ---------------------------------------------------------------------------
// The pure script functions of P4.F1.7 (Q341). The bodies are Rust, in
// crates/ferroan-scripting/src/functions/strings.rs, and the C entry the trampolines
// below call is in crates/ferroan-scripting/src/executor.rs, the D123
// boundary that marshals the Lua values. The ids and the status codes match
// the constants in that file.
// ---------------------------------------------------------------------------

/// The argument block, mirroring `FerroanPureArgs` in executor.rs. Up to
/// three string arguments and up to two integer arguments, in call order
/// within each kind; the function id says which slots the call uses.
struct FerroanPureArgs {
    const uint8_t *str[3];
    size_t str_len[3];
    int32_t str_count;
    int32_t ints[2];
    int32_t int_count;
};

/// The function ids, matching `PURE_*` in executor.rs.
enum : int32_t {
    FERROAN_PURE_STRING_LENGTH = 0,
    FERROAN_PURE_TO_UPPER = 1,
    FERROAN_PURE_TO_LOWER = 2,
    FERROAN_PURE_GET_SUB_STRING = 3,
    FERROAN_PURE_DELETE_SUB_STRING = 4,
    FERROAN_PURE_INSERT_STRING = 5,
    FERROAN_PURE_STRING_TRIM = 6,
    FERROAN_PURE_SUB_STRING_INDEX = 7,
    FERROAN_PURE_REPLACE_SUB_STRING = 8,
    FERROAN_PURE_CHAR = 9,
    FERROAN_PURE_ORD = 10,
    FERROAN_PURE_IW_SUB_STRING_INDEX = 11,
    FERROAN_PURE_IW_REVERSE_STRING = 12,
    FERROAN_PURE_IW_CHAR2INT = 13,
    FERROAN_PURE_IW_INT2CHAR = 14,
};

/// The status codes `ferroan_pure_call` returns, matching `PURE_*` in
/// executor.rs. A throw or an internal error carries its text in `err`.
enum : int32_t {
    FERROAN_PURE_OK_INT = 0,
    FERROAN_PURE_OK_STR = 1,
    FERROAN_PURE_THROW = 2,
    FERROAN_PURE_INTERNAL = 3,
};

extern "C" {
/// One pure function call. The Rust side reads the argument block for the
/// duration of the call and writes at most one result. A string result is a
/// heap block the shim frees with `ferroan_pure_free_string` after the push
/// copied its bytes.
int32_t ferroan_pure_call(int32_t func, const FerroanPureArgs *args, int32_t *int_result,
                          uint8_t **out, size_t *out_len, size_t *out_cap, char *err, size_t err_cap);
/// Frees a string block a call wrote. A null pointer does nothing.
void ferroan_pure_free_string(uint8_t *ptr, size_t len, size_t cap);
}

namespace Tailslide {
// The LSL compiler loads the symbol table itself with the embedded builtins
// file (LSLCompiler.cpp 2312-2318), and the first load wins
// (builtins.cc 258-274). Declared here because lslmini.hh is not on the
// shim's include path; the signature is the library's.
bool tailslide_init_builtins_from_data(const char *data);
}

// The four `iw` declarations P4.F1.7 needs (`iwSubStringIndex`,
// `iwReverseString`, `iwChar2Int`, `iwInt2Char`) are among the 85 `iw*`
// signatures D167's patch appends to the patched copy's builtins.txt
// (slua-patch/ossl-builtins.txt), so the embedded text declares them and
// the shim adds no line of its own: a second copy would be a second form of
// the same name for the overload rule. The patched compiler imports them
// from `iw` under their full names, which register_iw binds.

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

struct PureSay {
    int32_t channel;
    std::string message;
};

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
    // P4.F1.7: the every-say entry records each say, in order, up to two
    // caps the Rust side passes. The first-say fields above stay the first
    // say, so the default-script path reads them as before. A say past a cap
    // sets `say_over` and stops the list: 1 is the line cap, 2 the byte cap.
    // `say_over_observed` is the value that crossed it — the line count
    // including the say past the line cap, or the message-byte total
    // including the say past the byte cap. A say the record cannot take sets
    // `bad`.
    bool list_all = false;
    int say_over = 0;
    uint64_t say_over_observed = 0;
    size_t say_count_cap = 0;
    size_t say_bytes_cap = 0;
    size_t say_bytes = 0;
    std::vector<PureSay> says;
};

// The pure string functions hand a lone unpaired UTF-16 unit on to the next
// call as its three-byte UTF-8-style encoding (ED [A0-BF] [80-BF]), the way
// the pin's .NET string holds it. The strict-UTF-8 interfaces — the say and
// print records below — must not carry it: each such encoding becomes U+FFFD,
// the byte .NET's UTF-8 encoder writes for a lone surrogate, so the recorded
// chat and print bytes match the pin's. The conversion is in place and
// length-preserving (three bytes to three), so the caps above are unchanged.
std::string strict_utf8_text(const char *text, size_t len) {
    std::string out(text, len);
    for (size_t i = 0; i + 2 < out.size(); ++i) {
        auto b0 = static_cast<unsigned char>(out[i]);
        if (b0 != 0xED) {
            continue;
        }
        auto b1 = static_cast<unsigned char>(out[i + 1]);
        auto b2 = static_cast<unsigned char>(out[i + 2]);
        if (b1 >= 0xA0 && b1 <= 0xBF && b2 >= 0x80 && b2 <= 0xBF) {
            out[i] = '\xEF';
            out[i + 1] = '\xBF';
            out[i + 2] = '\xBD';
            i += 2;
        }
    }
    return out;
}

// Appends one say in list mode. The caps come from the Rust side; a say past
// a cap sets `say_over` to that cap — 1 the line cap, 2 the byte cap — with
// the value that crossed it, which the entry reports as the say-list limit.
// The bounds are the same ones `ll.Say` below applies to one message.
void say_list_append(SayRecord *record, lua_State *L) {
    if (std::this_thread::get_id() != record->owner) {
        record->off_thread = true;
        record->bad = true;
        return;
    }
    int is_integer = 0;
    int32_t channel = static_cast<int32_t>(lua_tointegerx(L, 1, &is_integer));
    if (is_integer == 0 || lua_type(L, 2) != LUA_TSTRING) {
        record->bad = true;
        return;
    }
    size_t text_len = 0;
    const char *text = lua_tolstring(L, 2, &text_len);
    if (text == nullptr || text_len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        record->bad = true;
        return;
    }
    if (record->says.size() >= record->say_count_cap) {
        record->say_over = 1;
        record->say_over_observed = static_cast<uint64_t>(record->says.size()) + 1;
        return;
    }
    if (static_cast<uint64_t>(record->say_bytes) + text_len >
        static_cast<uint64_t>(record->say_bytes_cap)) {
        record->say_over = 2;
        record->say_over_observed = static_cast<uint64_t>(record->say_bytes) + text_len;
        return;
    }
    record->says.push_back(PureSay{channel, strict_utf8_text(text, text_len)});
    record->say_bytes += text_len;
    if (!record->have) {
        record->channel = channel;
        record->message = strict_utf8_text(text, text_len);
        record->have = true;
    }
}

int ll_say(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0;
    }
    auto *record = static_cast<SayRecord *>(script->getHostContext());
    if (record == nullptr) {
        return 0;
    }
    if (record->list_all) {
        if (!record->bad && record->say_over == 0) {
            say_list_append(record, L);
        }
        return 0;
    }
    if (record->have || record->bad) {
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
    record->message = strict_utf8_text(text, text_len);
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

// ---------------------------------------------------------------------------
// The JSON functions of P4.F2.6 (Q360) and P4.F2.7 (Q361): llJsonGetValue,
// llJsonValueType and llJson2List, and llJsonSetValue and llList2Json, on the
// ll and llcompat tables. The logic is Rust, in
// crates/ferroan-scripting/src/json.rs; the declarations and the
// trampolines below are the D123 boundary that marshals the Lua values. The
// ids, the kind and tag codes and the status codes match the constants in
// that file, and the structs below mirror its `FerroanJson*` structs field
// for field.
//
// The bodies follow Phlox's LSLSystemAPI.cs at the OpenSim-Tranquillity pin
// in REFERENCES.md (7dbaf74dd6d4c520d31875b7e37a31fade29323a): llJsonGetValue
// at 17770-17783, llJsonValueType at 17785-17798, the shared TryJsonFind at
// 17802-17821, llJson2List at 18210-18229, llJsonSetValue at 17885-17905 and
// llList2Json at 18133-18167. The C# sources are not copied.
//
// A list is read the way the engine's own list functions read one (lll.cpp):
// lua_objlen is the public form of the luaH_getn that GetListLength uses, and
// lua_rawgeti moves array elements without touching the rest of the table
// (Q359's precedent). luaSL_lsl_type names the element kind: an integer is
// read with lua_tointegerx (the LSL VM stores one as LUA_TINTEGER, llsl.cpp
// 202-233), a string with lua_tolstring, a float with lua_tonumberx narrowed
// to f32 (the VM stores an LSL float as one widened to a lua_Number), a
// vector with luaL_checkvector and a rotation with luaSL_checkquaternion.
//
// A key goes across as its text: the pin's lists hold keys as strings
// (LSLSystemAPI.cs 16128-16129, "Keys are strings in Phlox's lists: a string
// that parses as a UUID reports TYPE_KEY"), so the pin's `seg is string` and
// `is string key` arms read a key specifier and a key element as that string.
// The engine holds a key as its UUID object, so the shim renders it through
// the engine's own element-to-string cast (lsl_cast_list_elem — the call
// _list_accessor_helper in lll.cpp 176-181 makes) and passes the text. A
// nested list and an error element of llList2Json go through the same cast:
// the pin renders them through its GetLSLStringItem, and the renderings agree
// for the join but not for nesting (docs/found/Q361.md records the
// divergence). A vector and a rotation cross with their three or four
// components, the two kinds this file's llList2Json element marshalling already
// reads, because the pin's setter path keys the member with spec.ToString()
// (18066-18069, 18108, 18120) and OpenMetaverse renders those two as <x, y, z>
// and <x, y, z, w>. Both getters still match nothing on them: TryJsonFind's
// arms test seg is int and seg is string (17808-17817), which neither is.
// Every other kind — a list, an error, a null as a specifier — matches neither
// of the pin's arms and becomes an element that matches nothing (the getter)
// or has no text to render (the setter).
//
// The text arguments keep their bytes as the engine holds them: a string a
// script built from raw UTF-16 arrives as the invalid UTF-8 those code units
// encode to, and the Rust boundary decodes it back the way the runtime's
// transcode does (json.rs's transcode, FIX 4). A getter's throw raises the
// runtime's exact message, which stops the script the way the pin's kill
// stops it; a setter never throws — the pin's bare catch answers the same
// text with JSON_INVALID — and its text arguments are bounded at the same
// byte budget the document parse uses before they are copied.
// ---------------------------------------------------------------------------

/// The specifier kinds, matching `JSON_SPEC_*` in executor.rs. A float
/// arrives as `FERROAN_JSON_SPEC_FLOAT` with its f32 bits in `float_bits`:
/// the getter maps it to `Other` (the pin's `seg is int` and `seg is string`
/// arms both miss it), and the setter reads its text as an index or a member
/// name (18024-18027, 18057, 18067-18069, 18108, 18120). A vector and a
/// rotation arrive as their components in `components`, because the pin keys
/// the member with `spec.ToString()` — OpenMetaverse's `Vector3` and
/// `Quaternion` overrides, `<x, y, z>` and `<x, y, z, w>`, each component
/// written by `float.ToString(Utils.EnUsCulture)` — and the Rust side renders
/// that text from the bits.
enum : int32_t {
    FERROAN_JSON_SPEC_INT = 0,
    FERROAN_JSON_SPEC_STR = 1,
    FERROAN_JSON_SPEC_OTHER = 2,
    FERROAN_JSON_SPEC_FLOAT = 3,
    FERROAN_JSON_SPEC_VECTOR = 4,
    FERROAN_JSON_SPEC_QUATERNION = 5,
};

/// The function ids, matching `JSON_GET_*` in executor.rs.
enum : int32_t {
    FERROAN_JSON_GET_VALUE = 0,
    FERROAN_JSON_GET_VALUE_TYPE = 1,
};

/// The element tags, matching `JSON_ELEMENT_*` in executor.rs.
enum : int32_t {
    FERROAN_JSON_ELEMENT_INT = 0,
    FERROAN_JSON_ELEMENT_FLOAT = 1,
    FERROAN_JSON_ELEMENT_STR = 2,
};

/// The statuses the entries below return, matching `JSON_*` in executor.rs.
enum : int32_t {
    FERROAN_JSON_OK_STR = 0,
    FERROAN_JSON_OK_LIST = 1,
    FERROAN_JSON_THROW = 2,
    FERROAN_JSON_INTERNAL = 3,
};

/// One specifier element, mirroring `FerroanJsonSpecifier` in executor.rs.
/// `int_value` carries an integer, `float_bits` the f32 bits of a float,
/// `components` a vector (its first three) or a rotation (all four), and a
/// `FERROAN_JSON_SPEC_STR` element's `str` and `str_len` name the bytes the
/// shim read off the Lua stack or the engine's cast rendered for a key; the
/// bytes live for the call either way.
struct FerroanJsonSpecifier {
    int32_t kind;
    int32_t int_value;
    uint32_t float_bits;
    float components[4];
    const uint8_t *str;
    size_t str_len;
};

/// One element of the list a `ferroan_json_2_list` call returns, mirroring
/// `FerroanJsonElement` in executor.rs.
struct FerroanJsonElement {
    int32_t tag;
    int32_t int_value;
    uint32_t float_bits;
    const uint8_t *str;
    size_t str_len;
};

/// The list block a `ferroan_json_2_list` call returns, mirroring
/// `FerroanJsonList` in executor.rs.
struct FerroanJsonList {
    const FerroanJsonElement *elements;
    size_t element_count;
    size_t element_cap;
    const uint8_t *strings;
    size_t strings_len;
    size_t strings_cap;
};

/// The value kinds an `llList2Json` element carries, matching
/// `JSON_LIST_*` in executor.rs.
enum : int32_t {
    FERROAN_JSON_LIST_INT = 0,
    FERROAN_JSON_LIST_FLOAT = 1,
    FERROAN_JSON_LIST_STR = 2,
    FERROAN_JSON_LIST_RENDERED = 3,
    FERROAN_JSON_LIST_VECTOR = 4,
    FERROAN_JSON_LIST_QUATERNION = 5,
    FERROAN_JSON_LIST_NULL = 6,
};

/// One `llList2Json` value element, mirroring `FerroanJsonListValue` in
/// executor.rs. `int_value` carries an integer, `float_value` a float,
/// `components` a vector (its first three) or a rotation (all four), and a
/// `FERROAN_JSON_LIST_STR` or `FERROAN_JSON_LIST_RENDERED` element's `str`
/// and `str_len` name the bytes the shim read or the cast rendered.
struct FerroanJsonListValue {
    int32_t tag;
    int32_t int_value;
    float float_value;
    float components[4];
    const uint8_t *str;
    size_t str_len;
};

// The entries charge in Rust (JSON_ENTRY_BYTES, src/json.rs) mirrors the two
// block sizes below plus the per-element `Option<String>` key slot and
// specifier the Rust side copies (24 bytes each); the unit test
// `the_entry_charge_mirrors_the_copies` in src/executor.rs holds the sizes
// and the sum.
static_assert(sizeof(FerroanJsonSpecifier) == 48, "the entries charge mirrors the block size");
static_assert(sizeof(FerroanJsonListValue) == 48, "the entries charge mirrors the block size");

extern "C" {
/// One getter call. The Rust side reads the text and the specifier blocks for
/// the duration of the call and writes at most one result. A string result is
/// a heap block the shim frees with `ferroan_json_free_string` after the push
/// copied its bytes. A throw or an internal error carries its text in `err`.
int32_t ferroan_json_get(int32_t func, const uint8_t *json, size_t json_len,
                         const FerroanJsonSpecifier *specs, int32_t spec_count, uint8_t **out,
                         size_t *out_len, size_t *out_cap, char *err, size_t err_cap);
/// `llJson2List`. The element block is a heap block the shim reads, pushes and
/// frees with `ferroan_json_list_free`. A throw or an internal error carries
/// its text in `err`.
int32_t ferroan_json_2_list(const uint8_t *json, size_t json_len, FerroanJsonList **out, char *err,
                            size_t err_cap);
/// `llJsonSetValue`. `has_value` is 0 for the pin's null value (which writes
/// `null`) and 1 with `value` naming `value_len` bytes otherwise. The result
/// is a string block like the getter's; the setter never throws, so a status
/// other than `FERROAN_JSON_OK_STR` is an internal error carrying its text in
/// `err`.
int32_t ferroan_json_set(const uint8_t *json, size_t json_len,
                         const FerroanJsonSpecifier *specs, int32_t spec_count, int32_t has_value,
                         const uint8_t *value, size_t value_len, uint8_t **out, size_t *out_len,
                         size_t *out_cap, char *err, size_t err_cap);
/// `llList2Json`. `has_list` is 0 for the pin's null list (which is
/// `JSON_INVALID`) and 1 with `values` naming `value_count` blocks otherwise.
/// The result is a string block like the getter's; this entry never throws.
int32_t ferroan_json_list2json(const uint8_t *kind, size_t kind_len,
                               const FerroanJsonListValue *values, int32_t value_count,
                               int32_t has_list, uint8_t **out, size_t *out_len, size_t *out_cap,
                               char *err, size_t err_cap);
/// Frees a string block a getter or setter call wrote. A null pointer does
/// nothing.
void ferroan_json_free_string(uint8_t *ptr, size_t len, size_t cap);
/// Frees an element block a list call wrote. A null pointer does nothing.
void ferroan_json_list_free(FerroanJsonList *list);
/// The entries charge check for a specifier or value list (docs/LIMITS.md,
/// script.json-bytes): returns 1 when `entries` elements carrying `text`
/// bytes of texts between them stay inside the budget, 0 when they do not —
/// the `script.json-bytes` refusal is reported before the 0 comes back, so
/// the marshalling's readout exists at the site that would allocate.
int32_t ferroan_json_entries_ok(uint64_t entries, uint64_t text_bytes);
/// Writes the JSON_INVALID result block the setters answer a refused list
/// with. Returns FERROAN_JSON_OK_STR; the block is a heap block the caller
/// frees with `ferroan_json_free_string` as always. A null slot writes
/// nothing and answers FERROAN_JSON_INTERNAL.
int32_t ferroan_json_invalid(uint8_t **out, size_t *out_len, size_t *out_cap);
}

// Render the stack top through the engine's own element-to-string cast: push
// the cast function (lsl_cast_list_elem, _lsl_cast_internal with in_list,
// neg_zero and nil_as_default as lll.cpp's helper sets them), move the value
// below it, push the target type, and lua_call(2, 1) — the call
// _list_accessor_helper makes (lll.cpp 176-181). The result stays on the
// stack: the text when the cast answered one, nil when it refused (a failed
// cast; the engine's helper defaults nil to "", llsl.cpp's lsl_list_to_string
// raises for a nested list it cannot render). The caller reads the bytes and
// pops the result.
const char *cast_to_string(lua_State *L, size_t *len) {
    luaL_checkstack(L, 3, "json cast");
    lua_pushcfunction(L, lsl_cast_list_elem, "lsl_cast_list_elem");
    lua_insert(L, -2);
    luaSL_pushinteger(L, LSLIType::LST_STRING);
    lua_call(L, 2, 1);
    if (lua_type(L, -1) != LUA_TSTRING) {
        return nullptr;
    }
    return lua_tolstring(L, -1, len);
}

// Read the specifier list into the flat block the Rust call takes. A missing
// or nil list is empty — an LSL script cannot build one, and an SLua call
// that passes one gets the empty-path answer. A non-table is the caller's
// error to raise. A key renders through the engine's cast into `rendered`,
// whose deque keeps the bytes alive: the cast's text is a new string the
// stack no longer references, and a slot may point into it for the whole
// call. A deque reference stays valid when later elements are added.
//
// Returns false when the list's entries charge passes the budget (docs/LIMITS.md,
// script.json-bytes): the refusal is reported by ferroan_json_entries_ok before
// the false comes back, and `out` stays ignored — the caller answers the
// refusal (a raise for a getter, JSON_INVALID for a setter) without handing
// the list to Rust. The engine's 128 KiB script memory budget usually refuses
// a script-built LSL list past the charge first (the probe numbers are in
// docs/found/Q361.md), but the boundary does not rely on that.
bool marshal_specifiers(lua_State *L, int index, std::vector<FerroanJsonSpecifier> &out,
                        std::deque<std::string> &rendered) {
    if (lua_isnoneornil(L, index)) {
        return true;
    }
    luaL_checktype(L, index, LUA_TTABLE);
    int len = lua_objlen(L, index);
    if (len <= 0) {
        return true;
    }
    // The charge bounds the resize before it happens: every element is
    // charged its block against the budget, and each element's text joins
    // the charge as the loop reads it.
    uint64_t text = 0;
    if (!ferroan_json_entries_ok(static_cast<uint64_t>(len), text)) {
        return false;
    }
    out.resize(static_cast<size_t>(len));
    luaL_checkstack(L, 3, "llJsonSetValue specifiers");
    for (int i = 0; i < len; i++) {
        lua_rawgeti(L, index, i + 1);
        uint8_t type = luaSL_lsl_type(L, -1);
        FerroanJsonSpecifier slot = {};
        if (type == static_cast<uint8_t>(LSLIType::LST_INTEGER)) {
            lua_Integer value = lua_tointegerx(L, -1, nullptr);
            slot.kind = FERROAN_JSON_SPEC_INT;
            slot.int_value = static_cast<int32_t>(value);
        } else if (type == static_cast<uint8_t>(LSLIType::LST_STRING)) {
            size_t str_len = 0;
            const char *str = lua_tolstring(L, -1, &str_len);
            slot.kind = FERROAN_JSON_SPEC_STR;
            slot.str = reinterpret_cast<const uint8_t *>(str);
            slot.str_len = str_len;
        } else if (type == static_cast<uint8_t>(LSLIType::LST_FLOATINGPOINT)) {
            // The VM stores an LSL float as one f32 widened to a lua_Number;
            // narrowing back is exact. The getter maps this kind to `Other`,
            // as the pin's arms miss a float; the setter reads its text.
            double value = lua_tonumberx(L, -1, nullptr);
            float narrow = static_cast<float>(value);
            uint32_t bits;
            std::memcpy(&bits, &narrow, sizeof(bits));
            slot.kind = FERROAN_JSON_SPEC_FLOAT;
            slot.float_bits = bits;
        } else if (type == static_cast<uint8_t>(LSLIType::LST_VECTOR)) {
            // The engine holds the vector the way the pin's list does (LSLList
            // stores a `Vector3`), so the setter renders the components the
            // pin's `Vector3.ToString()` would write.
            const float *vector = luaL_checkvector(L, -1);
            slot.kind = FERROAN_JSON_SPEC_VECTOR;
            for (int k = 0; k < 3; k++) {
                slot.components[k] = vector[k];
            }
        } else if (type == static_cast<uint8_t>(LSLIType::LST_QUATERNION)) {
            const float *quaternion = luaSL_checkquaternion(L, -1);
            slot.kind = FERROAN_JSON_SPEC_QUATERNION;
            for (int k = 0; k < 4; k++) {
                slot.components[k] = quaternion[k];
            }
        } else if (type == static_cast<uint8_t>(LSLIType::LST_KEY)) {
            // The pin's lists hold keys as strings (16128-16129), so the
            // specifier reads as that string; the engine holds the UUID
            // object and the cast renders its text. The cast consumes the
            // element and leaves its result on the stack, which the pop below
            // removes in either case.
            size_t str_len = 0;
            const char *str = cast_to_string(L, &str_len);
            if (str != nullptr) {
                rendered.emplace_back(str, str_len);
                const std::string &kept = rendered.back();
                slot.kind = FERROAN_JSON_SPEC_STR;
                slot.str = reinterpret_cast<const uint8_t *>(kept.data());
                slot.str_len = kept.size();
            } else {
                slot.kind = FERROAN_JSON_SPEC_OTHER;
            }
        } else {
            slot.kind = FERROAN_JSON_SPEC_OTHER;
        }
        lua_pop(L, 1);
        if (slot.str_len != 0) {
            text += slot.str_len;
            if (!ferroan_json_entries_ok(static_cast<uint64_t>(len), text)) {
                return false;
            }
        }
        out[static_cast<size_t>(i)] = slot;
    }
    return true;
}

// One getter call: read the arguments, run the Rust getter, push the result.
// A throw raises the runtime's message and stops the script. The result block
// is freed after the push copied its bytes; the Lua string owns its own copy.
int json_get_invoke(lua_State *L, int32_t func) {
    if (lua_type(L, 1) != LUA_TSTRING) {
        luaL_error(L, "%s",
                   func == FERROAN_JSON_GET_VALUE_TYPE ? "llJsonValueType: expected a string"
                                                       : "llJsonGetValue: expected a string");
    }
    size_t json_len = 0;
    const char *json = lua_tolstring(L, 1, &json_len);
    std::vector<FerroanJsonSpecifier> specs;
    std::deque<std::string> rendered;
    if (!marshal_specifiers(L, 2, specs, rendered)) {
        // The entries budget refused the list; the refusal is reported in
        // the marshalling (ferroan_json_entries_ok). A getter stops the
        // script on a refusal, as it stops on a document it cannot transcode.
        luaL_error(L, "%s",
                   func == FERROAN_JSON_GET_VALUE_TYPE
                       ? "llJsonValueType: the specifier list is past the budget"
                       : "llJsonGetValue: the specifier list is past the budget");
    }
    uint8_t *out = nullptr;
    size_t out_len = 0;
    size_t out_cap = 0;
    char err[512];
    err[0] = '\0';
    int32_t status = ferroan_json_get(func,
                                      json != nullptr ? reinterpret_cast<const uint8_t *>(json) : nullptr,
                                      json_len, specs.empty() ? nullptr : specs.data(),
                                      static_cast<int32_t>(specs.size()), &out, &out_len, &out_cap, err,
                                      sizeof(err));
    if (status == FERROAN_JSON_OK_STR) {
        // `lua_pushlstring` returns void in this build; the push cannot fail
        // here because a string this long is already inside the byte cap.
        lua_pushlstring(L, reinterpret_cast<const char *>(out), out_len);
        ferroan_json_free_string(out, out_len, out_cap);
        return 1;
    }
    luaL_error(L, "%s", err[0] != '\0' ? err : "json getter failed");
    return 0;
}

int ll_json_get_value(lua_State *L) {
    return json_get_invoke(L, FERROAN_JSON_GET_VALUE);
}

int ll_json_value_type(lua_State *L) {
    return json_get_invoke(L, FERROAN_JSON_GET_VALUE_TYPE);
}

// llJson2List: the Rust call returns the element block; the shim pushes each
// element and frees the block. An int element is pushed the way the engine's
// own list builders push one (luaSL_pushnativeinteger, llsl.cpp 1374-1385), a
// float narrows through luaSL_pushfloat, and a string keeps its bytes.
int ll_json_2_list(lua_State *L) {
    if (lua_type(L, 1) != LUA_TSTRING) {
        luaL_error(L, "%s", "llJson2List: expected a string");
    }
    size_t json_len = 0;
    const char *src = lua_tolstring(L, 1, &json_len);
    FerroanJsonList *list = nullptr;
    char err[512];
    err[0] = '\0';
    int32_t status = ferroan_json_2_list(
        src != nullptr ? reinterpret_cast<const uint8_t *>(src) : nullptr, json_len, &list, err, sizeof(err));
    if (status == FERROAN_JSON_OK_LIST) {
        // One element per byte of the source at most, and the source is
        // inside the byte cap, so the count fits an int; the guard is here
        // because lua_rawseti takes one.
        int64_t count = static_cast<int64_t>(list->element_count);
        if (count > INT32_MAX) {
            ferroan_json_list_free(list);
            luaL_error(L, "%s", "llJson2List: the list is past the index cap");
        }
        luaL_checkstack(L, 3, "llJson2List");
        lua_createtable(L, static_cast<int>(count), 0);
        for (int64_t i = 0; i < count; i++) {
            const FerroanJsonElement &element = list->elements[static_cast<size_t>(i)];
            switch (element.tag) {
            case FERROAN_JSON_ELEMENT_INT:
                luaSL_pushnativeinteger(L, element.int_value);
                break;
            case FERROAN_JSON_ELEMENT_FLOAT: {
                float value;
                std::memcpy(&value, &element.float_bits, sizeof(value));
                luaSL_pushfloat(L, value);
                break;
            }
            default:
                lua_pushlstring(L, element.str_len == 0 ? ""
                                                        : reinterpret_cast<const char *>(element.str),
                                element.str_len);
                break;
            }
            lua_rawseti(L, -2, static_cast<int32_t>(i + 1));
        }
        ferroan_json_list_free(list);
        return 1;
    }
    luaL_error(L, "%s", err[0] != '\0' ? err : "llJson2List failed");
    return 0;
}

// Read the llList2Json value list into the flat block the Rust call takes. A
// missing or nil list leaves the block empty and `has_list` reports nil, so
// the Rust side answers the pin's null list (JSON_INVALID, 18135); a non-table
// is the caller's error to raise. A key reads as its cast text under the
// STRING tag — the pin's lists hold keys as strings (16128-16129), so its
// `o is string` arm and its strided key check read one as a string. A nested
// list and an error element go through the same cast under the RENDERED tag:
// the pin renders them through GetLSLStringItem (LSLList.cs 437-464) and
// quotes the text; the renderings agree for the join but not for nesting (a
// nested list past what the cast renders raises a Lua error here where
// Phlox's nested LSLList.ToString() would not — docs/found/Q361.md). A failed
// cast answers nil and the engine's helper defaults it to "" (lll.cpp
// 187-190), as this does. The cast texts live in `rendered`, whose deque
// keeps them alive for the call.
//
// Returns false when the list's entries charge passes the budget (docs/LIMITS.md,
// script.json-bytes), exactly as `marshal_specifiers` does: the refusal is
// reported by ferroan_json_entries_ok before the false comes back, and the
// caller answers it without handing the list to Rust. The engine's 128 KiB
// script memory budget usually refuses a script-built LSL list past the charge
// first (the probe numbers are in docs/found/Q361.md), but the boundary does
// not rely on that.
bool marshal_values(lua_State *L, int index, std::vector<FerroanJsonListValue> &out, int *has_list,
                    std::deque<std::string> &rendered) {
    *has_list = 0;
    if (lua_isnoneornil(L, index)) {
        return true;
    }
    *has_list = 1;
    luaL_checktype(L, index, LUA_TTABLE);
    int len = lua_objlen(L, index);
    if (len <= 0) {
        return true;
    }
    // The charge bounds the resize before it happens: every element is
    // charged its block against the budget, and each element's text joins
    // the charge as the loop reads it.
    uint64_t text = 0;
    if (!ferroan_json_entries_ok(static_cast<uint64_t>(len), text)) {
        return false;
    }
    out.resize(static_cast<size_t>(len));
    luaL_checkstack(L, 4, "llList2Json values");
    for (int i = 0; i < len; i++) {
        lua_rawgeti(L, index, i + 1);
        uint8_t type = luaSL_lsl_type(L, -1);
        FerroanJsonListValue slot = {};
        switch (type) {
        case static_cast<uint8_t>(LSLIType::LST_INTEGER): {
            lua_Integer value = lua_tointegerx(L, -1, nullptr);
            slot.tag = FERROAN_JSON_LIST_INT;
            slot.int_value = static_cast<int32_t>(value);
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_FLOATINGPOINT): {
            // The VM stores an LSL float as one f32 widened to a lua_Number;
            // narrowing back is exact.
            double value = lua_tonumberx(L, -1, nullptr);
            slot.tag = FERROAN_JSON_LIST_FLOAT;
            slot.float_value = static_cast<float>(value);
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_STRING): {
            size_t str_len = 0;
            const char *str = lua_tolstring(L, -1, &str_len);
            slot.tag = FERROAN_JSON_LIST_STR;
            slot.str = reinterpret_cast<const uint8_t *>(str);
            slot.str_len = str_len;
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_VECTOR): {
            const float *vector = luaL_checkvector(L, -1);
            slot.tag = FERROAN_JSON_LIST_VECTOR;
            for (int k = 0; k < 3; k++) {
                slot.components[k] = vector[k];
            }
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_QUATERNION): {
            const float *quaternion = luaSL_checkquaternion(L, -1);
            slot.tag = FERROAN_JSON_LIST_QUATERNION;
            for (int k = 0; k < 4; k++) {
                slot.components[k] = quaternion[k];
            }
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_KEY):
        case static_cast<uint8_t>(LSLIType::LST_LIST):
        case static_cast<uint8_t>(LSLIType::LST_ERROR): {
            // The cast consumes the element and leaves its result on the
            // stack, which the pop below removes in either case.
            size_t str_len = 0;
            const char *str = cast_to_string(L, &str_len);
            if (str != nullptr) {
                rendered.emplace_back(str, str_len);
                const std::string &kept = rendered.back();
                slot.tag = type == static_cast<uint8_t>(LSLIType::LST_KEY)
                               ? FERROAN_JSON_LIST_STR
                               : FERROAN_JSON_LIST_RENDERED;
                slot.str = reinterpret_cast<const uint8_t *>(kept.data());
                slot.str_len = kept.size();
            } else {
                slot.tag = FERROAN_JSON_LIST_RENDERED;
            }
            break;
        }
        default:
            // LST_NULL, and any kind the switch cannot name: the pin's null
            // element writes null (18172).
            slot.tag = FERROAN_JSON_LIST_NULL;
            break;
        }
        lua_pop(L, 1);
        if (slot.str_len != 0) {
            text += slot.str_len;
            if (!ferroan_json_entries_ok(static_cast<uint64_t>(len), text)) {
                return false;
            }
        }
        out[static_cast<size_t>(i)] = slot;
    }
    return true;
}

// llJsonSetValue: read the document, the specifier list and the value, run
// the Rust setter, push the result. A nil value is the pin's null value,
// which writes `null` (17994). The setter never throws — the pin's bare catch
// (17904) answers JSON_INVALID for everything — so a status other than OK is
// an internal error. The result block is freed after the push copied its
// bytes; the Lua string owns its own copy.
int ll_json_set_value(lua_State *L) {
    if (lua_type(L, 1) != LUA_TSTRING) {
        luaL_error(L, "%s", "llJsonSetValue: expected a string");
    }
    size_t json_len = 0;
    const char *json = lua_tolstring(L, 1, &json_len);
    std::vector<FerroanJsonSpecifier> specs;
    std::deque<std::string> rendered;
    if (!marshal_specifiers(L, 2, specs, rendered)) {
        // The entries budget refused the list; the refusal is reported in
        // the marshalling. The setter answers the pin's JSON_INVALID for a
        // refusal, as it answers a value past the budget (17904).
        uint8_t *refused = nullptr;
        size_t refused_len = 0;
        size_t refused_cap = 0;
        if (ferroan_json_invalid(&refused, &refused_len, &refused_cap) == FERROAN_JSON_OK_STR) {
            // `lua_pushlstring` returns void in this build; the push cannot
            // fail here because the block is the fixed JSON_INVALID text.
            lua_pushlstring(L, reinterpret_cast<const char *>(refused), refused_len);
            ferroan_json_free_string(refused, refused_len, refused_cap);
            return 1;
        }
        luaL_error(L, "%s", "llJsonSetValue failed");
    }
    int32_t has_value = 0;
    const char *value = nullptr;
    size_t value_len = 0;
    if (!lua_isnoneornil(L, 3)) {
        if (lua_type(L, 3) != LUA_TSTRING) {
            luaL_error(L, "%s", "llJsonSetValue: expected a string");
        }
        has_value = 1;
        value = lua_tolstring(L, 3, &value_len);
    }
    uint8_t *out = nullptr;
    size_t out_len = 0;
    size_t out_cap = 0;
    char err[512];
    err[0] = '\0';
    int32_t status = ferroan_json_set(json != nullptr ? reinterpret_cast<const uint8_t *>(json)
                                                      : nullptr,
                                      json_len, specs.empty() ? nullptr : specs.data(),
                                      static_cast<int32_t>(specs.size()), has_value,
                                      value != nullptr ? reinterpret_cast<const uint8_t *>(value)
                                                       : nullptr,
                                      value_len, &out, &out_len, &out_cap, err, sizeof(err));
    if (status == FERROAN_JSON_OK_STR) {
        // `lua_pushlstring` returns void in this build; the push cannot fail
        // here because a string this long is already inside the byte cap.
        lua_pushlstring(L, reinterpret_cast<const char *>(out), out_len);
        ferroan_json_free_string(out, out_len, out_cap);
        return 1;
    }
    luaL_error(L, "%s", err[0] != '\0' ? err : "llJsonSetValue failed");
    return 0;
}

// llList2Json: read the type and the value list, run the Rust builder, push
// the result. The builder never throws (18166).
int ll_list2_json(lua_State *L) {
    if (lua_type(L, 1) != LUA_TSTRING) {
        luaL_error(L, "%s", "llList2Json: expected a string");
    }
    size_t kind_len = 0;
    const char *kind = lua_tolstring(L, 1, &kind_len);
    std::vector<FerroanJsonListValue> values;
    std::deque<std::string> rendered;
    int has_list = 0;
    if (!marshal_values(L, 2, values, &has_list, rendered)) {
        // The entries budget refused the list; the refusal is reported in
        // the marshalling. The builder answers the pin's JSON_INVALID for a
        // refusal, as it answers an element text past the budget (18166).
        uint8_t *refused = nullptr;
        size_t refused_len = 0;
        size_t refused_cap = 0;
        if (ferroan_json_invalid(&refused, &refused_len, &refused_cap) == FERROAN_JSON_OK_STR) {
            lua_pushlstring(L, reinterpret_cast<const char *>(refused), refused_len);
            ferroan_json_free_string(refused, refused_len, refused_cap);
            return 1;
        }
        luaL_error(L, "%s", "llList2Json failed");
    }
    uint8_t *out = nullptr;
    size_t out_len = 0;
    size_t out_cap = 0;
    char err[512];
    err[0] = '\0';
    int32_t status = ferroan_json_list2json(
        kind != nullptr ? reinterpret_cast<const uint8_t *>(kind) : nullptr, kind_len,
        values.empty() ? nullptr : values.data(), static_cast<int32_t>(values.size()), has_list,
        &out, &out_len, &out_cap, err, sizeof(err));
    if (status == FERROAN_JSON_OK_STR) {
        lua_pushlstring(L, reinterpret_cast<const char *>(out), out_len);
        ferroan_json_free_string(out, out_len, out_cap);
        return 1;
    }
    luaL_error(L, "%s", err[0] != '\0' ? err : "llList2Json failed");
    return 0;
}

void register_json(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_json_get_value, "JsonGetValue");
        lua_rawsetfield(L, -2, "JsonGetValue");
        lua_pushcfunction(L, ll_json_value_type, "JsonValueType");
        lua_rawsetfield(L, -2, "JsonValueType");
        lua_pushcfunction(L, ll_json_2_list, "Json2List");
        lua_rawsetfield(L, -2, "Json2List");
        // The setters of P4.F2.7 (Q361), under the names the LSL compiler
        // imports the builtin calls under (builtins.txt 252, 281: the "ll"
        // prefix chopped, LSLCompiler.cpp).
        lua_pushcfunction(L, ll_json_set_value, "JsonSetValue");
        lua_rawsetfield(L, -2, "JsonSetValue");
        lua_pushcfunction(L, ll_list2_json, "List2Json");
        lua_rawsetfield(L, -2, "List2Json");
    }
    lua_pop(L, 1);
}

// The JSON functions of P4.F2.6 (Q360) and P4.F2.7 (Q361) on both builtin
// tables, the names the LSL compiler imports the builtin calls under
// (LSLCompiler.cpp 1694-1701, 2066-2071). Every environment that runs a user
// script installs them from here, so a function resolves the same way in the
// default-script run, in the scheduled and quanta runs and in the region
// start. The memory-only environment stays without them: no user script runs
// in it, the same rule the Q335 math registration follows for the math
// tables.
void populate_json(lua_State *L) {
    register_json(L, "ll");
    register_json(L, "llcompat");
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

// ── The pure string functions (P4.F1.7) ───────────────────────────────────

// Reads one string argument. The LSL compiler types every argument, so an
// LSL script always passes a string; a SLua script can pass anything, and a
// wrong type or an overlong string is a Lua error, the way the VM refuses
// one. The engine bounds a script string by its memory limit; the byte cap
// is the defense below it, the same cap `ll.Say` applies to one message.
const uint8_t *pure_string(lua_State *L, int idx, size_t *len) {
    if (lua_type(L, idx) != LUA_TSTRING) {
        luaL_error(L, "pure function: argument %d is not a string", idx);
    }
    size_t text_len = 0;
    const char *text = lua_tolstring(L, idx, &text_len);
    if (text == nullptr || text_len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        luaL_error(L, "pure function: argument %d is not a usable string", idx);
    }
    *len = text_len;
    return reinterpret_cast<const uint8_t *>(text);
}

int32_t pure_int(lua_State *L, int idx) {
    int is_integer = 0;
    int32_t value = static_cast<int32_t>(lua_tointegerx(L, idx, &is_integer));
    if (is_integer == 0) {
        luaL_error(L, "pure function: argument %d is not an integer", idx);
    }
    return value;
}

// The block a guarded push hands the VM. It lives on `pure_invoke`'s frame
// for the duration of the protected call below.
struct PurePushBlock {
    uint8_t *ptr;
    size_t len;
    size_t cap;
};

// The guarded push itself. The VM can refuse it: interning a string runs
// the `beforeallocate` check, and `findstring` (lstring.cpp) refuses a
// script that is at its memory limit with LUA_ERRMEM even for a string the
// interning table already holds. The VM raises that error through its own
// longjmp chain - every host build keeps longjmp mode (build.rs) - so a
// C++ catch cannot see it, and only a protected call of the VM's can. The
// block is Rust-owned and must be released on the refusal too; the caller
// frees it once this call returns non-zero.
int pure_push_entry(lua_State *L) {
    auto *block = static_cast<PurePushBlock *>(lua_touserdata(L, 1));
    lua_pushlstring(L, reinterpret_cast<const char *>(block->ptr), block->len);
    return 1;
}

// Calls one Rust entry and pushes the result. A throw or an internal error
// raises a Lua error, which stops the script the way the pin's kill stops
// it. The string block is freed after the push copied its bytes - on the
// push's success and on the VM's refusal of it both - so the Lua string
// owns its own copy and nothing Rust-owned outlives the call; a block is
// never even allocated before the protected call is in place.
int pure_invoke(lua_State *L, int32_t func, const FerroanPureArgs &args) {
    int32_t int_result = 0;
    uint8_t *out = nullptr;
    size_t out_len = 0;
    size_t out_cap = 0;
    char err[512];
    err[0] = '\0';
    // The closure goes on before the Rust call. Its own allocation is the
    // VM's, and the VM refuses it with LUA_ERRMEM when the script is at
    // its memory limit: the closure goes through luaF_newCclosure into
    // the script's memcat (lfunc.cpp 166-168, lmem.cpp 725-729), and the
    // debug name's interning runs the same refusal (lstring.cpp
    // 201-206). That refusal is a longjmp no C++ catch sees, so nothing
    // Rust-owned may exist when it fires: with this order, a refused
    // closure push leaves no block behind, and a block exists only
    // between the Rust call and the protected call's release.
    int top = lua_gettop(L);
    lua_pushcfunction(L, pure_push_entry, "pure_push_entry");
    int32_t status =
        ferroan_pure_call(func, &args, &int_result, &out, &out_len, &out_cap, err, sizeof(err));
    if (status == FERROAN_PURE_OK_INT) {
        // The integer path never pushes through the closure; the stack
        // goes back where it was found.
        lua_settop(L, top);
        return luaSL_pushnativeinteger(L, int_result);
    }
    if (status == FERROAN_PURE_OK_STR) {
        // The push runs inside a protected call: a result larger than the
        // script's whole memory limit is refused before it is copied (the
        // engine's memory callback rejects a single allocation that can
        // never fit), and the refusal is the VM's longjmp, which would
        // otherwise skip the release below.
        PurePushBlock block{out, out_len, out_cap};
        lua_pushlightuserdata(L, &block);
        int pushed = lua_pcall(L, 1, 1, 0);
        if (pushed == 0) {
            // The Lua string owns its own copy; the block is free.
            ferroan_pure_free_string(out, out_len, out_cap);
            return 1;
        }
        // The refusal left the VM's error object on the stack. Read its
        // text, drop it, free the block, and re-raise the VM's own error,
        // so the script dies as the engine's memory error kills it (the
        // fault reads "not enough memory", Script.cpp) and not as a new
        // failure of the shim's.
        char msg[512];
        msg[0] = '\0';
        if (lua_type(L, -1) == LUA_TSTRING) {
            size_t msg_len = 0;
            const char *text = lua_tolstring(L, -1, &msg_len);
            if (text != nullptr) {
                size_t n = msg_len < sizeof(msg) - 1 ? msg_len : sizeof(msg) - 1;
                std::memcpy(msg, text, n);
                msg[n] = '\0';
            }
        }
        lua_settop(L, top);
        ferroan_pure_free_string(out, out_len, out_cap);
        luaL_error(L, "%s", msg[0] != '\0' ? msg : "pure result push failed");
        return 0;
    }
    luaL_error(L, "%s", err[0] != '\0' ? err : "pure function failed");
    return 0;
}

// One entry per LSL function, each marshalling its documented signature.
// The ids match `PURE_*` in executor.rs.

int ll_string_length(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    return pure_invoke(L, FERROAN_PURE_STRING_LENGTH, args);
}

int ll_to_upper(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    return pure_invoke(L, FERROAN_PURE_TO_UPPER, args);
}

int ll_to_lower(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    return pure_invoke(L, FERROAN_PURE_TO_LOWER, args);
}

int ll_get_substring(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.ints[1] = pure_int(L, 3);
    args.int_count = 2;
    return pure_invoke(L, FERROAN_PURE_GET_SUB_STRING, args);
}

int ll_delete_substring(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.ints[1] = pure_int(L, 3);
    args.int_count = 2;
    return pure_invoke(L, FERROAN_PURE_DELETE_SUB_STRING, args);
}

int ll_insert_string(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t src_len = 0;
    args.str[1] = pure_string(L, 3, &src_len);
    args.str_len[1] = src_len;
    args.str_count = 2;
    args.ints[0] = pure_int(L, 2);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_INSERT_STRING, args);
}

int ll_string_trim(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_STRING_TRIM, args);
}

// One entry for two LSL functions. `llSubStringIndex` imports
// `ll.SubStringIndex` (the compiler cuts `ll`, LSLCompiler.cpp 2066-2071) and
// `iwSubStringIndex` imports `iw.iwSubStringIndex` (D167); register_iw binds
// this same entry there. The arity tells them apart: two arguments are
// `llSubStringIndex(source, pattern)`, four are
// `iwSubStringIndex(source, pattern, offset, isCaseSensitive)`.
// The builtins file declares those signatures, and a call with another
// count is not a call to either function.
int ll_substring_index(lua_State *L) {
    int n = lua_gettop(L);
    if (n == 2 || n == 4) {
        FerroanPureArgs args{};
        size_t len = 0;
        args.str[0] = pure_string(L, 1, &len);
        args.str_len[0] = len;
        size_t pattern_len = 0;
        args.str[1] = pure_string(L, 2, &pattern_len);
        args.str_len[1] = pattern_len;
        args.str_count = 2;
        if (n == 4) {
            args.ints[0] = pure_int(L, 3);
            args.ints[1] = pure_int(L, 4);
            args.int_count = 2;
            return pure_invoke(L, FERROAN_PURE_IW_SUB_STRING_INDEX, args);
        }
        return pure_invoke(L, FERROAN_PURE_SUB_STRING_INDEX, args);
    }
    luaL_error(L, "SubStringIndex takes two or four arguments");
    return 0;
}

int ll_replace_substring(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t pattern_len = 0;
    args.str[1] = pure_string(L, 2, &pattern_len);
    args.str_len[1] = pattern_len;
    size_t replacement_len = 0;
    args.str[2] = pure_string(L, 3, &replacement_len);
    args.str_len[2] = replacement_len;
    args.str_count = 3;
    args.ints[0] = pure_int(L, 4);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_REPLACE_SUB_STRING, args);
}

int ll_char(lua_State *L) {
    FerroanPureArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_CHAR, args);
}

int ll_ord(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_ORD, args);
}

int ll_reverse_string(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    return pure_invoke(L, FERROAN_PURE_IW_REVERSE_STRING, args);
}

int ll_char2int(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    args.str_count = 1;
    args.ints[0] = pure_int(L, 2);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_IW_CHAR2INT, args);
}

int ll_int2char(lua_State *L) {
    FerroanPureArgs args{};
    args.ints[0] = pure_int(L, 1);
    args.int_count = 1;
    return pure_invoke(L, FERROAN_PURE_IW_INT2CHAR, args);
}

void pure_set(lua_State *L, const char *name, int (*fn)(lua_State *)) {
    lua_pushcfunction(L, fn, name);
    lua_rawsetfield(L, -2, name);
}

// Registers the stripped names the LSL compiler imports on a table: the
// eleven `ll` functions of P4.F1.7 and the four `iw` functions whose LSL
// names strip to the same shape (`SubStringIndex` is the dispatch entry).
void register_pure(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        pure_set(L, "StringLength", ll_string_length);
        pure_set(L, "ToUpper", ll_to_upper);
        pure_set(L, "ToLower", ll_to_lower);
        pure_set(L, "GetSubString", ll_get_substring);
        pure_set(L, "DeleteSubString", ll_delete_substring);
        pure_set(L, "InsertString", ll_insert_string);
        pure_set(L, "StringTrim", ll_string_trim);
        pure_set(L, "SubStringIndex", ll_substring_index);
        pure_set(L, "ReplaceSubString", ll_replace_substring);
        pure_set(L, "Char", ll_char);
        pure_set(L, "Ord", ll_ord);
        pure_set(L, "ReverseString", ll_reverse_string);
        pure_set(L, "Char2Int", ll_char2int);
        pure_set(L, "Int2Char", ll_int2char);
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
//
// The OSSL gate's denial is the other kill (Q418): Phlox's `OsslGate.Check`
// throws a `VMException` carrying the gate's text (OsslGate.cs 115-128) and
// the same tick catch stops the script with it. `t_ossl_denial` is that text
// while the gate's master switch is off on this thread, and empty while it
// is on; `ferroan_executor_set_ossl_denial` sets it between drives.
thread_local std::string t_ossl_denial;

bool handler_killed(Script *script) {
    if (script == nullptr || script->getFaultKind() != Luau::Executor::FaultKind::Unknown) {
        return false;
    }
    const auto &fault = script->getFaultString();
    return fault == kModPowDivideByZero || (!t_ossl_denial.empty() && fault == t_ossl_denial);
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

// The `iw` table of D124. The engine does not create it; this makes it, with
// the four `iw` functions of P4.F1.7, each under two keys: the cut name SLua
// scripts call (`iw.ReverseString`), and the full name the patched LSL
// compiler imports (`iw.iwReverseString`, D167), so an LSL call reaches the
// body and not register_ossl's placeholder. `SubStringIndex` is the same
// arity-dispatch entry the `ll` table carries.
void register_iw(lua_State *L) {
    lua_getglobal(L, "iw");
    if (!lua_istable(L, -1)) {
        lua_pop(L, 1);
        lua_newtable(L);
    }
    // The table stays on the stack while the entries go in; `lua_setglobal`
    // pops it last, so both paths leave the stack where they found it.
    pure_set(L, "SubStringIndex", ll_substring_index);
    pure_set(L, "ReverseString", ll_reverse_string);
    pure_set(L, "Char2Int", ll_char2int);
    pure_set(L, "Int2Char", ll_int2char);
    pure_set(L, "iwSubStringIndex", ll_substring_index);
    pure_set(L, "iwReverseString", ll_reverse_string);
    pure_set(L, "iwChar2Int", ll_char2int);
    pure_set(L, "iwInt2Char", ll_int2char);
    lua_setglobal(L, "iw");
}

// ── The `ossl` and `iw` tables (Q418, D167) ───────────────────────────────
//
// The patched LSL compiler imports every `os*` call from `ossl` and every
// `iw*` call from `iw`, each under its full name, so `osMatchString` and
// `iwMatchString` stay two entries in two tables. Until a function's own row
// binds it, every declared name answers with the placeholder below. One row
// of kOsslForms per declared signature, generated from
// slua-patch/ossl-builtins.txt by build.rs; the numbers are LSLIType values.
#define FERROAN_OSSL_MAX_PARAMS 12

struct OsslForm {
    const char *table;
    const char *name;
    uint8_t ret;
    uint8_t count;
    uint8_t params[FERROAN_OSSL_MAX_PARAMS];
};

const OsslForm kOsslForms[] = {
#include "ferroan_ossl_forms.inc"
};

constexpr int kOsslFormCount = static_cast<int>(sizeof(kOsslForms) / sizeof(kOsslForms[0]));

// SlConst.DEBUG_CHANNEL, where Phlox's ShoutError speaks.
constexpr int32_t kDebugChannel = 2147483647;

// The type's zero, which the placeholder answers: 0, 0.0, "", NULL_KEY,
// ZERO_VECTOR, ZERO_ROTATION or an empty list. A void form answers nothing.
int push_lsl_default(lua_State *L, uint8_t type) {
    switch (type) {
    case 1:
        luaSL_pushnativeinteger(L, 0);
        return 1;
    case 2:
        luaSL_pushfloat(L, 0.0);
        return 1;
    case 3:
        lua_pushlstring(L, "", 0);
        return 1;
    case 4:
        luaSL_pushuuidstring(L, "00000000-0000-0000-0000-000000000000");
        return 1;
    case 5:
#if LUA_VECTOR_SIZE == 4
        lua_pushvector(L, 0.0f, 0.0f, 0.0f, 0.0f);
#else
        lua_pushvector(L, 0.0f, 0.0f, 0.0f);
#endif
        return 1;
    case 6:
        luaSL_pushquaternion(L, 0.0, 0.0, 0.0, 1.0);
        return 1;
    case 7:
        lua_createtable(L, 0, 0);
        return 1;
    default:
        return 0;
    }
}

// The answer of a declared `os*` or `iw*` name no row has bound yet.
//
// An `os*` call first meets the gate's master switch, the check every gated
// OSSL function in Phlox makes first (OsslGate.cs 115-128): while it is off
// the call kills the script with the gate's text, the path ll_modpow takes
// for its kill. The per-function threat levels and Allow_ lines belong to
// each function's own row. `iw*` functions are not OSSL and pass no gate.
//
// Then the call answers as Phlox answers a function it does not implement
// (`iwRezPrim`, LSLSystemAPI.cs 6551-6555): `NotImplemented(name)` shouts
// `Script error: Command not implemented: <name>` on DEBUG_CHANNEL
// (ShoutError, 658-662, and the wrappers at 275-279), the script goes on, and
// the call returns its type's zero. The shout goes through this
// environment's own `ll.Say`, so it lands where a script's say lands; an
// environment without one (the quanta print record) drops it. The form is
// the one whose parameter types the arguments have exactly, which the
// compiler's casts guarantee for LSL (D167's overload rule chose it); else
// the first form of that arity, else the first form of the name.
int ossl_unported(lua_State *L) {
    int index = static_cast<int>(lua_tointeger(L, lua_upvalueindex(1)));
    if (index < 0 || index >= kOsslFormCount) {
        luaL_error(L, "%s", "unknown OSSL form");
        return 0;
    }
    const OsslForm &named = kOsslForms[index];
    if (!t_ossl_denial.empty() && std::strcmp(named.table, "ossl") == 0) {
        Script *script = Script::fromLuaState(L);
        if (script != nullptr) {
            script->setFault(Luau::Executor::FaultKind::Unknown, t_ossl_denial.c_str());
        }
        luaL_error(L, "%s", t_ossl_denial.c_str());
        return 0;
    }
    int args = lua_gettop(L);
    const OsslForm *form = nullptr;
    const OsslForm *same_arity = nullptr;
    for (const OsslForm &candidate : kOsslForms) {
        if (std::strcmp(candidate.name, named.name) != 0 || candidate.count != args) {
            continue;
        }
        if (same_arity == nullptr) {
            same_arity = &candidate;
        }
        bool exact = true;
        for (int i = 0; i < candidate.count; ++i) {
            if (luaSL_lsl_type(L, i + 1) != candidate.params[i]) {
                exact = false;
                break;
            }
        }
        if (exact) {
            form = &candidate;
            break;
        }
    }
    if (form == nullptr) {
        form = same_arity != nullptr ? same_arity : &named;
    }
    std::string text = std::string("Script error: Command not implemented: ") + named.name;
    lua_getglobal(L, "ll");
    if (lua_istable(L, -1)) {
        lua_rawgetfield(L, -1, "Say");
        if (lua_isfunction(L, -1)) {
            luaSL_pushnativeinteger(L, kDebugChannel);
            lua_pushlstring(L, text.data(), text.size());
            lua_call(L, 2, 0);
        } else {
            lua_pop(L, 1);
        }
    }
    lua_pop(L, 1);
    return push_lsl_default(L, form->ret);
}

// Creates `ossl` and `iw` and gives every declared name the placeholder,
// once per name. A name a row has already bound in the table is kept.
void register_ossl(lua_State *L) {
    for (const char *table : {"ossl", "iw"}) {
        lua_getglobal(L, table);
        bool missing = !lua_istable(L, -1);
        lua_pop(L, 1);
        if (missing) {
            lua_createtable(L, 0, 0);
            lua_setglobal(L, table);
        }
    }
    for (int i = 0; i < kOsslFormCount; ++i) {
        const OsslForm &form = kOsslForms[i];
        lua_getglobal(L, form.table);
        lua_rawgetfield(L, -1, form.name);
        bool bound = !lua_isnil(L, -1);
        lua_pop(L, 1);
        if (!bound) {
            lua_pushinteger(L, i);
            lua_pushcclosure(L, ossl_unported, form.name, 1);
            lua_rawsetfield(L, -2, form.name);
        }
        lua_pop(L, 1);
    }
}

// The F1.2 family installs into both builtin tables from this one setup
// (Q336), at the same three sites the say and memory bindings install: the
// default-script run, the region start and the quanta sessions, so a
// scheduled script and a default script resolve the four the same way.
void populate_intconv(IEnvironment &, lua_State *L) {
    register_intconv(L, "ll");
    register_intconv(L, "llcompat");
}

// The F1.3 vector length family (Q337). Phlox at Pin10 7dbaf74dd6 declares
// the three at LSLSystemAPI.cs 1385-1387 as one-line calls into
// OpenMetaverse's `Vector3` (libopenmetaverse a3596616c1,
// OpenMetaverse.Types/Vector3.cs): `llVecMag` is `v.Length()` (194-204),
// `llVecNorm` is `Vector3.Normalize(in v)` (816-846) and `llVecDist` is
// `Vector3.Distance(a, b)` (717-730). On x64 the first two take their
// SSE4.1 paths, which is what the recording ran: `DPPS` with masks 0x71
// and 0x7f. `DPPS` rounds each product to float, adds lanes 0 and 1, adds
// lanes 2 and 3 (lane 3 is +0 here) and adds the two sums, so the dot
// product is `(x*x + y*y) + z*z` rounded in float at every step.
// `Normalize` divides each lane by the square root (the non-SSE fallback
// multiplies by its reciprocal, which can differ by an ulp) when the dot
// product is above 1e-6f, and otherwise answers the zero vector: a NaN dot
// product fails the test, so a NaN component gives <0, 0, 0>, and an
// infinite one gives inf/inf = NaN in its own lane. `Distance` is the
// double square root of the float `DistanceSquared`, rounded back to
// float. The build compiles this file with floating-point contraction off
// (build.rs), so no product below is fused into an FMA on a host that has
// one; RyuJIT does not contract either. The engine has no builtin of its
// own for any of the three.

// `DPPS` with lanes 0-2 selected: every product rounded to float, then
// `(x*x + y*y) + (z*z + 0)`. The `+ 0` cannot change a square, which is
// never -0, so it is left out.
float dot3_dpps(float x, float y, float z) {
    float xx = x * x;
    float yy = y * y;
    float zz = z * z;
    float low = xx + yy;
    return low + zz;
}

int ll_vecmag(lua_State *L) {
    // Phlox: `v.Length()`, `MathF.Sqrt` of the `DPPS` mask 0x71 dot
    // product (Vector3.cs 194-204).
    const float *v = luaL_checkvector(L, 1);
    float length = std::sqrt(dot3_dpps(v[0], v[1], v[2]));
    luaSL_pushfloat(L, length);
    return 1;
}

int ll_vecnorm(lua_State *L) {
    // Phlox: `Vector3.Normalize(in v)` (Vector3.cs 816-846), the SSE4.1
    // path: the `DPPS` mask 0x7f dot product in every lane, `> 1e-6f`,
    // then `Sse.Sqrt` and `Sse.Divide` lane by lane.
    const float *v = luaL_checkvector(L, 1);
    float x = v[0];
    float y = v[1];
    float z = v[2];
    float dot = dot3_dpps(x, y, z);
    if (dot > 1e-6f) {
        float root = std::sqrt(dot);
        lua_pushvector(L, x / root, y / root, z / root);
    } else {
        lua_pushvector(L, 0.0f, 0.0f, 0.0f);
    }
    return 1;
}

int ll_vecdist(lua_State *L) {
    // Phlox: `Vector3.Distance(a, b)` = `(float)Math.Sqrt(DistanceSquared)`
    // (Vector3.cs 717-730). `DistanceSquared` is plain C# float code, not
    // `DPPS`: the three differences, then `x * x + y * y + z * z` left to
    // right, every step rounded to float.
    const float *a = luaL_checkvector(L, 1);
    float ax = a[0];
    float ay = a[1];
    float az = a[2];
    const float *b = luaL_checkvector(L, 2);
    float x = ax - b[0];
    float y = ay - b[1];
    float z = az - b[2];
    float xx = x * x;
    float yy = y * y;
    float zz = z * z;
    float low = xx + yy;
    float squared = low + zz;
    luaSL_pushfloat(L, (float)std::sqrt((double)squared));
    return 1;
}

void register_vector(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_vecmag, "VecMag");
        lua_rawsetfield(L, -2, "VecMag");
        lua_pushcfunction(L, ll_vecnorm, "VecNorm");
        lua_rawsetfield(L, -2, "VecNorm");
        lua_pushcfunction(L, ll_vecdist, "VecDist");
        lua_rawsetfield(L, -2, "VecDist");
    }
    lua_pop(L, 1);
}

// The F1.5 rotation family, the `ll` half (Q339). Phlox at Pin10
// 7dbaf74dd6 has its own bodies for the three at LSLSystemAPI.cs 1480-1516:
// YEngine's double-precision formulas, not OpenMetaverse's
// `GetAxisAngle`, so the input's scale does not matter and there is no
// small-angle cut-off. Every product widens a float component to double
// before it multiplies (`(double)rot.X * rot.X`), the sums run left to
// right, and only the answer rounds back to float. The engine has no
// builtin of its own for any of the three. Contraction is off for this
// file (build.rs), as RyuJIT does not contract either.

// `sqrt(x*x + y*y + z*z)` in double, the `s` both `llRot2Axis` (1489) and
// `llRot2Angle` (1500) start from.
double rot_xyz_length(const float *q) {
    double xx = (double)q[0] * q[0];
    double yy = (double)q[1] * q[1];
    double zz = (double)q[2] * q[2];
    double sum = xx + yy;
    sum = sum + zz;
    return std::sqrt(sum);
}

int ll_rot2axis(lua_State *L) {
    // Phlox (1489-1494): ZERO_VECTOR under 1e-12; otherwise each of x, y
    // and z times 1/s, negated when W is negative so the axis goes with the
    // turn of PI or less. `rot.W < 0` is false for -0 and for NaN.
    const float *q = luaSL_checkquaternion(L, 1);
    double s = rot_xyz_length(q);
    if (s < 1e-12) {
        lua_pushvector(L, 0.0f, 0.0f, 0.0f);
        return 1;
    }
    double inv = q[3] < 0 ? -1.0 / s : 1.0 / s;
    lua_pushvector(L, (float)(q[0] * inv), (float)(q[1] * inv), (float)(q[2] * inv));
    return 1;
}

int ll_rot2angle(lua_State *L) {
    // Phlox (1498-1502): `(float)(2 * Math.Atan2(s, Math.Abs((double)W)))`.
    const float *q = luaSL_checkquaternion(L, 1);
    double s = rot_xyz_length(q);
    luaSL_pushfloat(L, (float)(2 * std::atan2(s, std::fabs((double)q[3]))));
    return 1;
}

// `x*x + y*y + z*z + w*w` (or the four-term dot product of two
// quaternions) in double, left to right, as `llAngleBetween` (1508-1511)
// writes it.
double rot_dot4(const float *a, const float *b) {
    double sum = (double)a[0] * b[0];
    sum = sum + (double)a[1] * b[1];
    sum = sum + (double)a[2] * b[2];
    return sum + (double)a[3] * b[3];
}

int ll_anglebetween(lua_State *L) {
    // Phlox (1506-1515): 0 when the product of the two squared lengths is 0
    // or the squared-cosine quotient is at least 1, otherwise
    // `acos(2 * quotient - 1)`. The pin tests the product, not each length:
    // a zero quaternion against one with an infinite component makes the
    // product `0 * inf`, NaN, which fails both tests and reaches `acos`
    // (the `angle_inf_zero` and `angle_zero_inf` cases). The components are
    // copied out of the first argument before the second is checked.
    const float *first = luaSL_checkquaternion(L, 1);
    float a[4] = {first[0], first[1], first[2], first[3]};
    const float *second = luaSL_checkquaternion(L, 2);
    float b[4] = {second[0], second[1], second[2], second[3]};
    double aa = rot_dot4(a, a);
    double bb = rot_dot4(b, b);
    double aa_bb = aa * bb;
    if (aa_bb == 0) {
        luaSL_pushfloat(L, 0.0f);
        return 1;
    }
    double ab = rot_dot4(a, b);
    double quotient = (ab * ab) / aa_bb;
    if (quotient >= 1.0) {
        luaSL_pushfloat(L, 0.0f);
        return 1;
    }
    double twice = 2 * quotient;
    luaSL_pushfloat(L, (float)std::acos(twice - 1));
    return 1;
}

void register_rotation(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_rot2axis, "Rot2Axis");
        lua_rawsetfield(L, -2, "Rot2Axis");
        lua_pushcfunction(L, ll_rot2angle, "Rot2Angle");
        lua_rawsetfield(L, -2, "Rot2Angle");
        lua_pushcfunction(L, ll_anglebetween, "AngleBetween");
        lua_rawsetfield(L, -2, "AngleBetween");
    }
    lua_pop(L, 1);
}

// The F1.3 family (Q337) and the F1.5 rotation family (Q339) install where
// the F1.2 family does: both builtin tables, at the default-script run, the
// region start and the quanta sessions.
void populate_vector(IEnvironment &, lua_State *L) {
    register_vector(L, "ll");
    register_vector(L, "llcompat");
    register_rotation(L, "ll");
    register_rotation(L, "llcompat");
}

// A script run here sees the memory functions, the pure string functions of
// P4.F1.7, the F1.2, F1.3 and F1.5 families and the five JSON functions of
// P4.F2.6 and P4.F2.7 (Q360, Q361) too, so LSL `llGetMemoryLimit` and SLua
// `ll.GetMemoryLimit` work beside `Say`, `GetRegionFPS` and
// `GetRegionTimeDilation`, and every JSON function works beside them all.
// The pure string functions join on `ll` for the LSL scripts and on `iw`
// for the SLua ones.
void populate_say(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    register_say(L, "ll");
    register_say(L, "llcompat");
    register_pure(L, "ll");
    register_iw(L);
    populate_intconv(environment, L);
    populate_vector(environment, L);
    populate_json(L);
    register_ossl(L);
}

// Both builtin tables are process-global and their loaders are not
// thread-safe. Tailslide's loader marks itself loaded before it fills the
// symbol table (Tailslide/tailslide/builtins.cc 265-285), so a second script
// thread could compile LSL against a half-filled table. The first LSL compile
// loads it (LSLCompiler.cpp 2312-2318), so one compile runs inside the once.
// The symbol table is loaded here from the embedded text, before that
// compile: the first load wins, so the compiler's own load becomes the
// no-op. The text already carries the `os*` and `iw*` declarations (D167).
void init_builtins() {
    static std::once_flag once;
    std::call_once(once, [] {
        luauSL_init_global_builtins(nullptr);
        std::string builtins = luauSL_default_builtins_text();
        if (!Tailslide::tailslide_init_builtins_from_data(builtins.c_str())) {
            // The loader marks the table loaded before it parses
            // (builtins.cc 265-274), so a failure here leaves the process
            // unable to compile LSL correctly. That is a shim bug, not a
            // runtime condition; stop as the engine's own builtins failure
            // does (LSLBuiltins.cpp 233-237).
            fprintf(stderr, "ferroan executor: the builtins did not parse\n");
            abort();
        }
        static const char warm[] = "default{state_entry(){}}";
        size_t warm_len = 0;
        bool warm_error = false;
        FreeBuf warm_asset;
        warm_asset.bytes = luau_lsl_compile_asset(warm, sizeof(warm) - 1, 0, &warm_len, &warm_error);
    });
}

// One parsed entry of the globals blob. The encoding and its bounds are
// documented in src/snapshot.rs. The parser bounds every length while it
// reads, and a list nests at most SNAPSHOT_DEPTH deep.
constexpr size_t SNAPSHOT_DEPTH = 64;

// Bytes one parse may charge its element and entry counts against. A parsed
// value costs far more in memory than the blob bytes that name it — a null
// list item is one blob byte and one ParsedValue of about 80 bytes — so the
// one-byte-per-element count bound alone would let a blob at the
// FERROAN_EXECUTOR_SNAPSHOT_BYTES cap drive several hundred megabytes of
// allocation. Every count is charged against this budget before it is
// allocated; the charge that would cross it refuses the parse. Keep this
// equal to SNAPSHOT_PARSE_BUDGET in src/executor.rs.
constexpr size_t SNAPSHOT_PARSE_BUDGET = 64 * 1024 * 1024;

struct ParsedValue {
    uint8_t kind = 0; // 0 null, 1 int, 2 float, 3 string, 4 vector, 5 rotation, 6 list
    int32_t number = 0;
    float parts[4] = {};
    std::string text;
    std::vector<ParsedValue> items;
};

struct ParsedGlobal {
    std::string name;
    ParsedValue value;
};

// The parse budget of one blob, threaded through the parse so nested lists
// charge the same budget.
struct SnapshotParse {
    size_t budget = SNAPSHOT_PARSE_BUDGET;
    bool crossed = false;
    size_t crossed_charge = 0;
    bool depth_crossed = false;
    size_t crossed_depth = 0;

    // Charge `count` values of `unit` bytes. The division keeps the product
    // from overflowing on any target; the saturated charge is what the
    // readout reports when the budget would have crossed.
    bool charge(size_t count, size_t unit) {
        if (count > budget / unit) {
            crossed = true;
            crossed_charge = count > SIZE_MAX / unit ? SIZE_MAX : count * unit;
            return false;
        }
        budget -= count * unit;
        return true;
    }
};

// The blob is little-endian. Every read checks the bytes left, so a truncated
// or over-long blob fails here instead of reading past its end.
struct BlobCursor {
    const uint8_t *data;
    size_t len;
    size_t at = 0;

    bool take(size_t count, const uint8_t *&out) {
        if (count > len - at) {
            return false;
        }
        out = data + at;
        at += count;
        return true;
    }

    bool u8(uint8_t &out) {
        const uint8_t *p = nullptr;
        if (!take(1, p)) {
            return false;
        }
        out = *p;
        return true;
    }

    // The blob is little-endian. The bytes decide the value, not the host.
    template <typename T> bool wide(T &out) {
        const uint8_t *p = nullptr;
        if (!take(sizeof(T), p)) {
            return false;
        }
        uint64_t decoded = 0;
        for (size_t i = 0; i < sizeof(T); i++) {
            decoded |= static_cast<uint64_t>(p[i]) << (8 * i);
        }
        if constexpr (std::is_signed_v<T>) {
            // The decode buffer is a uint32_t, so a signed read is at most
            // 32 bits. The blob carries no wider signed field.
            static_assert(sizeof(T) <= sizeof(uint32_t), "signed snapshot field is 32 bits");
            uint32_t bits = static_cast<uint32_t>(decoded);
            std::memcpy(&out, &bits, sizeof(out));
        } else {
            out = static_cast<T>(decoded);
        }
        return true;
    }

    bool text(size_t count, std::string &out) {
        const uint8_t *p = nullptr;
        if (!take(count, p)) {
            return false;
        }
        out.assign(reinterpret_cast<const char *>(p), count);
        return true;
    }
};

bool parse_value(BlobCursor &cursor, ParsedValue &out, size_t depth, SnapshotParse &parse) {
    if (depth > SNAPSHOT_DEPTH) {
        // The depth bound refused the blob. Record the depth it reached so
        // the Rust side reports the bound on script.snapshot-depth; the
        // refusal is a bound hit, not a malformed blob: the bytes that
        // follow are well formed, only the nesting is past the bound.
        parse.depth_crossed = true;
        parse.crossed_depth = depth;
        return false;
    }
    if (!cursor.u8(out.kind)) {
        return false;
    }
    switch (out.kind) {
    case 0:
        return true;
    case 1: {
        int32_t number = 0;
        if (!cursor.wide(number)) {
            return false;
        }
        out.number = number;
        return true;
    }
    case 2: {
        uint32_t bits = 0;
        if (!cursor.wide(bits)) {
            return false;
        }
        float value = 0.0f;
        std::memcpy(&value, &bits, sizeof(value));
        out.parts[0] = value;
        return true;
    }
    case 3: {
        uint32_t len = 0;
        if (!cursor.wide(len)) {
            return false;
        }
        // The length field is already behind the cursor, so the bytes must
        // fit what is left.
        if (static_cast<uint64_t>(len) > cursor.len - cursor.at) {
            return false;
        }
        return cursor.text(len, out.text);
    }
    case 4:
    case 5: {
        size_t parts = out.kind == 4 ? 3 : 4;
        for (size_t i = 0; i < parts; i++) {
            uint32_t bits = 0;
            if (!cursor.wide(bits)) {
                return false;
            }
            float value = 0.0f;
            std::memcpy(&value, &bits, sizeof(value));
            out.parts[i] = value;
        }
        return true;
    }
    case 6: {
        uint32_t count = 0;
        if (!cursor.wide(count)) {
            return false;
        }
        // Every item is at least one byte, so the count cannot pass the end.
        if (static_cast<uint64_t>(count) > cursor.len - cursor.at) {
            return false;
        }
        // The items are charged against the parse budget before they are
        // allocated: the count bound above is one byte per item, but every
        // ParsedValue costs far more than the byte that named it.
        if (!parse.charge(count, sizeof(ParsedValue))) {
            return false;
        }
        out.items.resize(count);
        for (uint32_t i = 0; i < count; i++) {
            if (!parse_value(cursor, out.items[i], depth + 1, parse)) {
                return false;
            }
        }
        return true;
    }
    default:
        return false;
    }
}

bool parse_globals(
    const uint8_t *blob, size_t blob_len, std::vector<ParsedGlobal> &out, SnapshotParse &parse) {
    BlobCursor cursor {blob, blob_len};
    uint32_t count = 0;
    if (!cursor.wide(count)) {
        return false;
    }
    // Every entry is at least three bytes: the name length, one name byte and
    // one kind byte.
    if (static_cast<uint64_t>(count) > (cursor.len - cursor.at) / 3) {
        return false;
    }
    // The entries are charged against the parse budget before they are
    // allocated, like the list items.
    if (!parse.charge(count, sizeof(ParsedGlobal))) {
        return false;
    }
    out.resize(count);
    for (uint32_t i = 0; i < count; i++) {
        ParsedGlobal &global = out[i];
        uint16_t name_len = 0;
        if (!cursor.wide(name_len)) {
            return false;
        }
        if (static_cast<uint64_t>(name_len) + 1 > cursor.len - cursor.at) {
            return false;
        }
        if (!cursor.text(name_len, global.name)) {
            return false;
        }
        // lua_setglobal takes a C string, so a name with an embedded NUL
        // would silently write a different global than the one this entry
        // names, and the script would read a stale or nil global with no
        // error. Luau has no length-explicit setglobal; refuse the blob.
        if (global.name.find('\0') != std::string::npos) {
            return false;
        }
        if (!parse_value(cursor, global.value, 0, parse)) {
            return false;
        }
    }
    return cursor.at == cursor.len;
}

// Push one parsed value and leave it on top. The float, vector and rotation
// parts are already narrowed to f32 by the Rust encoder, the way the compiled
// code narrows a float global when the script assigns one.
void push_parsed(lua_State *L, const ParsedValue &value) {
    switch (value.kind) {
    case 0:
        lua_pushnil(L);
        break;
    case 1:
        luaSL_pushinteger(L, value.number);
        break;
    case 2:
        lua_pushnumber(L, static_cast<double>(value.parts[0]));
        break;
    case 3:
        lua_pushlstring(L, value.text.data(), value.text.size());
        break;
    case 4:
#if LUA_VECTOR_SIZE == 4
        lua_pushvector(L, value.parts[0], value.parts[1], value.parts[2], 0.0f);
#else
        lua_pushvector(L, value.parts[0], value.parts[1], value.parts[2]);
#endif
        break;
    case 5:
        luaSL_pushquaternion(L, value.parts[0], value.parts[1], value.parts[2], value.parts[3]);
        break;
    default: {
        // The table holds the parsed items, so SNAPSHOT_PARSE_BUDGET bounds
        // its size the same way it bounds the parse that built them.
        lua_createtable(L, static_cast<int>(value.items.size()), 0);
        for (size_t i = 0; i < value.items.size(); i++) {
            push_parsed(L, value.items[i]);
            lua_rawseti(L, -2, static_cast<int>(i + 1));
        }
        break;
    }
    }
}

// Write every entry into its own global. This runs between handlers: the
// staged main has finished and state_entry has not started, so no coroutine
// is mid-instruction. The handler thread shares the instance's globals.
//
// A declared `key` global holds a UTAG_UUID userdata after the staged main:
// the compiler initializes every key global by calling the `uuid` builtin on
// its initializer, or on the type's default key when the declaration carries
// none (`visit(LSLGlobalVariable)` LSLCompiler.cpp 509-535, `pushConstant`'s
// LST_KEY arm 2018-2031 and the default key Tailslide/tailslide/builtins.cc
// 49-66 at SLua a02d459a; the builtin is `lsl_key_ctor` llsl.cpp 102-122,
// registered as `uuid` at 1780). The compiled code keeps treating the global
// as a key: `if (k)` compiles to `lsl.is_key_truthy` (LSLCompiler.cpp
// 924-930), which raises a type error on anything that is not UTAG_UUID
// userdata (llsl.cpp 909-925), and `key == key` compares the interned
// userdata (llsl.cpp `push_uuid_common` 1142-1188). The slot map cannot tell
// a `key` from a `string` global — `iarStrings` holds both (Pin10
// `XMRInstAbstract.cs` 52) — so the value the staged main left tells them
// apart here: a string value loaded into such a global goes in as a key
// userdata (`luaSL_pushuuidlstring`, llsl.h 100), keeping the declared type.
//
// A null value keeps the staged main's typed default. The pin's restore path
// can leave null in a slot: `XMRInstCtor.cs` allocates the arrays
// (`strings = new string[tmpVars.Count]` 863), restores without global
// initialization (`doGblInit = false` 1105) and installs the decoded arrays
// (1116), so a stream whose slots are null restores with null and the codec
// decodes a null string element as `Value::Null` (`store_element`: null
// becomes the default). The compiled code cannot read nil — `if (k)` raises
// the type error above, and a concat or cast on a nil string ends the run —
// so writing the nil would reproduce the failure this function's key path
// fixes. The staged main already installed the declared type's LSL default
// for every declared global (`getDefaultValue` LSLCompiler.cpp 530;
// `init_default_values` builtins.cc 51-58: integer 0, float 0.0, string "",
// key "" — the `uuid` builtin makes it the uncompressed empty-text key, not
// NULL_KEY, per the comment at builtins.cc 54-55 — vector <0, 0, 0>,
// quaternion <0, 0, 0, 1>), and the pin's own initialization path uses
// those same defaults, so keeping the staged value is the closest typed
// equivalent of the null the pin holds.
int write_globals(Script &script, const std::vector<ParsedGlobal> &globals, char *err,
                  size_t err_cap) {
    lua_State *L = script.getInstanceState();
    if (L == nullptr) {
        write_cstr(err, err_cap, "instance state is missing");
        return 1;
    }
    for (const ParsedGlobal &global : globals) {
        if (global.value.kind == 0) {
            continue; // the null keeps the staged main's typed default
        }
        if (global.value.kind == 3) {
            lua_getglobal(L, global.name.c_str());
            const bool key_global = lua_touserdatatagged(L, -1, UTAG_UUID) != nullptr;
            lua_pop(L, 1);
            if (key_global) {
                luaSL_pushuuidlstring(L, global.value.text.data(), global.value.text.size());
                lua_setglobal(L, global.name.c_str());
                continue;
            }
        }
        push_parsed(L, global.value);
        lua_setglobal(L, global.name.c_str());
    }
    return 0;
}

// Runs one compiled asset through the steps both run entries take: the
// environment, the image, the script, and the staged main plus `state_entry`
// loop. `record` carries the owner and the sim FPS, and the list fields when
// the caller set them. Returns 0 finished, 1 fault or unfinished (text in
// `fault`), 2 the say-list cap stopped it.
int run_asset(const char *asset, size_t asset_len, bool is_lsl, SayRecord &record,
              const std::vector<ParsedGlobal> *globals, char *fault, size_t fault_cap) {
    Luau::BytecodeHeader header;
    size_t bytecode_start = 0;
    if (!Luau::readBytecodeHeader(asset, asset_len, header, bytecode_start)) {
        write_cstr(fault, fault_cap, "asset header did not parse");
        return 1;
    }
    if (header.isLSL != is_lsl || header.apiVersion != 0) {
        write_cstr(fault, fault_cap, "asset header does not match the environment");
        return 1;
    }

    record.owner = std::this_thread::get_id();
    HostCallbacks callbacks;
    callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
    callbacks.populateEnvironment = populate_say;
    auto provisioner = std::make_shared<Provisioner<Script>>(callbacks);
    auto environment = provisioner->createEnvironment(is_lsl, 0);
    if (!environment || environment->getBaseState() == nullptr) {
        write_cstr(fault, fault_cap, "script environment did not open");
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
        write_cstr(fault, fault_cap, why);
        return 1;
    }

    ScriptConfig script_config;
    script_config.hostContext = &record;
    auto script = provisioner->instantiateScript(image, script_config);
    if (!script || !script->loadDefaultState()) {
        write_cstr(fault, fault_cap, "default state did not load");
        return 1;
    }

    // The staged main is resumed first. LSL's main only registers handlers, so
    // an Ok return still leaves state_entry pending. The harness in
    // CLI/src/Harness.cpp drives that the same way: finish the handler in
    // flight, then call state_entry. The eight-slice cap below and the
    // refusal text are Ferroan's own bound, not the engine's: the harness's
    // resume loop is open-ended (for (;;) at CLI/src/Harness.cpp:98).
    RunResult result;
    bool globals_written = false;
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
        // The staged main has just finished (no event was called and it
        // returned Ok), so its global initializers have run. Write the
        // snapshot globals once here, before state_entry reads them.
        if (globals != nullptr && event == Luau::LSLEvent::None &&
            result.status == HandlerRunStatus::Ok && !globals_written) {
            globals_written = true;
            if (write_globals(*script, *globals, fault, fault_cap) != 0) {
                return 1;
            }
        }
        if (result.status == HandlerRunStatus::Ok && event == Luau::LSLEvent::StateEntry) {
            break;
        }
    }

    if (result.status == HandlerRunStatus::Fault) {
        // A runtime fault keeps the engine's short string at the generic
        // "runtime error" (Script.cpp 515-519); the Lua error message is the
        // first line of the extended one (Script.cpp 521-527). The message is
        // what the pin's kill shout carries (PhloxExecutionScheduler.cs
        // 3475-3476), so it is what this reports. An out-of-memory or timeout
        // fault already keeps its message in the short string.
        const std::string &short_text = script->getFaultString();
        const std::string *text = &short_text;
        std::string message;
        if (script->getFaultKind() == Luau::Executor::FaultKind::Runtime) {
            const std::string &extended = script->getExtendedFaultString();
            const std::string::size_type newline = extended.find('\n');
            message = newline == std::string::npos ? extended : extended.substr(0, newline);
            if (!message.empty()) {
                text = &message;
            }
        }
        const char *cstr = text->c_str();
        if (cstr == nullptr || cstr[0] == '\0') {
            cstr = "script faulted";
        }
        write_cstr(fault, fault_cap, cstr);
        return 1;
    }
    if (result.status != HandlerRunStatus::Ok) {
        write_cstr(fault, fault_cap, "state_entry did not finish");
        return 1;
    }
    if (record.off_thread) {
        write_cstr(fault, fault_cap, "say ran off the calling thread");
        return 1;
    }
    if (record.say_over != 0) {
        return 2;
    }
    return 0;
}

int run_compiled(const char *asset, size_t asset_len, bool is_lsl, float sim_fps, float time_dilation,
                 int32_t *channel, uint8_t *message, size_t message_cap, size_t *message_len,
                 const std::vector<ParsedGlobal> *globals, char *err,
                 size_t err_cap) {
    SayRecord record;
    record.sim_fps = sim_fps;
    record.time_dilation = time_dilation;
    int status = run_asset(asset, asset_len, is_lsl, record, globals, err, err_cap);
    if (status != 0) {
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
    // The outbox carries strict UTF-8 the way the say and print records
    // do: each three-byte lone-surrogate encoding becomes U+FFFD, the
    // byte .NET's UTF-8 encoder writes and the pin's chat conversion
    // carries — the strings recording's `i2c.surro` say pins it — so the
    // scene chat gets the pin's bytes. Without the conversion the
    // consumer's lossy read would expand each encoding into three
    // U+FFFDs, one per byte of it. The conversion is length-preserving
    // (three bytes to three), so the caps above are unchanged.
    std::string message = strict_utf8_text(text, text_len);
    size_t at = record->packed.size();
    record->packed.resize(at + 8 + text_len);
    put_i32(record->packed.data() + at, channel);
    put_u32(record->packed.data() + at + 4, static_cast<uint32_t>(text_len));
    memcpy(record->packed.data() + at + 8, message.data(), text_len);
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
// functions, the region clock pair, the P4.F1.7 string bindings, the F1.2,
// F1.3 and F1.5 families and the five JSON functions of P4.F2.6 and
// P4.F2.7 — the same bindings the default-script run installs beside the
// sleep. The region start is the production path for a loaded prim's
// scripts (ferroan_executor_region_open), and a script there calls the
// same functions the default run does: the review's fault was a region
// start calling llStringLength or iwReverseString faulting with "runtime
// error" where the default run returned the pin's values, because this
// environment omitted the registrations the other two carry.
void populate_start(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    register_start_say(L, "ll");
    register_start_say(L, "llcompat");
    register_pure(L, "ll");
    register_iw(L);
    populate_intconv(environment, L);
    populate_vector(environment, L);
    populate_json(L);
    register_ossl(L);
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
    // True while one of this session's execute calls is in flight. The
    // engine requires !mInExecution for serializeState (Script.cpp 666),
    // and its assert is a no-op in the Release build, so the shim keeps the
    // flag itself: a save that arrives while a drive runs is refused instead
    // of reading a state that is still changing. The script thread only
    // calls save between drives, so this is the second line, not the first.
    bool executing = false;
};

// Holds the session's executing flag for one execute call. The drive is the
// call: every engine entry inside it (callEventHandler, resumeEventHandler,
// nextState) runs between the guard's two ends.
struct ExecutingGuard {
    RegionSession &session;
    explicit ExecutingGuard(RegionSession &s) : session(s) { session.executing = true; }
    ~ExecutingGuard() { session.executing = false; }
    ExecutingGuard(const ExecutingGuard &) = delete;
    ExecutingGuard &operator=(const ExecutingGuard &) = delete;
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
    // The drive is an execute call: the session refuses a save until it
    // returns (P4.27a, the shim's half of "not inside an execute call").
    ExecutingGuard guard(session);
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

extern "C" FerroanRegion *ferroan_executor_region_open(const uint8_t *source, size_t len, int32_t change,
                                                       int run, float sim_fps, float time_dilation,
                                                       uint8_t *says, size_t says_cap, size_t *says_len,
                                                       int *truncated, int *trunc_says, int *trunc_bytes,
                                                       size_t *trunc_observed, int *queued_state_entry,
                                                       int *queued_changed, int *ran_state_entry,
                                                       int *ran_changed, float *sleep, int *finished,
                                                       int *killed, int *compile_refused, char *err, size_t err_cap) {
    if (says_len == nullptr || truncated == nullptr || trunc_says == nullptr || trunc_bytes == nullptr ||
        trunc_observed == nullptr || queued_state_entry == nullptr || queued_changed == nullptr ||
        ran_state_entry == nullptr || ran_changed == nullptr || sleep == nullptr || finished == nullptr ||
        killed == nullptr || compile_refused == nullptr) {
        write_cstr(err, err_cap, "missing start record");
        return nullptr;
    }
    *compile_refused = 0;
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
            // The compiler refused the source: the compile phase, flagged so
            // the host tells it from a fault in the image build or the first
            // drive, which leave the flag 0.
            write_err(err, err_cap, asset.bytes, out_len);
            *compile_refused = 1;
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

extern "C" int ferroan_executor_set_ossl_denial(const char *text, size_t len) {
    if (len > FERROAN_EXECUTOR_OSSL_DENIAL_BYTES || (len > 0 && text == nullptr)) {
        return 1;
    }
    if (len == 0) {
        t_ossl_denial.clear();
    } else {
        t_ossl_denial.assign(text, len);
    }
    return 0;
}

extern "C" void ferroan_executor_region_close(FerroanRegion *handle) {
    if (handle == nullptr) {
        return;
    }
    delete reinterpret_cast<RegionSession *>(handle);
}

extern "C" int ferroan_executor_region_save(FerroanRegion *handle, uint8_t *out, size_t cap,
                                            size_t *out_len, size_t *big_len, char *err,
                                            size_t err_cap) {
    if (out_len == nullptr) {
        write_cstr(err, err_cap, "missing save length");
        return 1;
    }
    *out_len = 0;
    if (big_len != nullptr) {
        *big_len = 0;
    }
    if (handle == nullptr) {
        write_cstr(err, err_cap, "missing region start");
        return 1;
    }
    auto *session = reinterpret_cast<RegionSession *>(handle);
    if (session->executing) {
        write_cstr(err, err_cap, "the script is inside an execute call");
        return 1;
    }
    if (!session->script || !session->script->hasInstance()) {
        write_cstr(err, err_cap, "the script has no instance");
        return 1;
    }
    std::string payload;
    // The engine's serializeState: the executor state only (sleep, memory
    // limit, fault, the state registers and the thread blob via
    // eris_serialize_thread). The shim does not rebuild any of it. It
    // materialises the payload in a std::string, so a failed allocation
    // throws; the catch keeps that from crossing the C boundary.
    try {
        if (!session->script->serializeState(payload)) {
            write_cstr(err, err_cap, "the engine refused the save");
            return 1;
        }
        // The same byte cap the restore entries refuse their inputs with,
        // applied to the payload this entry produces: the engine's own
        // materialisation in `payload` is uncapped, so the C entry point
        // refuses a payload past the cap before it writes the usable length
        // or copies anything, rather than leaving the bound to the Rust
        // caller. The refusal is code 3, not the message, so the caller
        // never has to recognise prose to report the `script.state-bytes`
        // readout, and `*big_len` carries the observed length the refusal
        // does not hand over as `*out_len`.
        if (payload.size() > FERROAN_EXECUTOR_STATE_BYTES) {
            if (big_len != nullptr) {
                *big_len = payload.size();
            }
            write_cstr(err, err_cap, "the saved payload exceeds the byte cap");
            return 3;
        }
        *out_len = payload.size();
        if (out == nullptr || payload.size() > cap) {
            return 2;
        }
        if (!payload.empty()) {
            std::memcpy(out, payload.data(), payload.size());
        }
        return 0;
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "region save failed");
        return 1;
    }
}

extern "C" FerroanRegion *ferroan_executor_region_restore(const uint8_t *source, size_t len,
                                                          const uint8_t *state, size_t state_len,
                                                          float sim_fps, float time_dilation,
                                                          float *sleep, int *finished,
                                                          int64_t *memory_limit, char *err,
                                                          size_t err_cap) {
    if (sleep == nullptr || finished == nullptr || memory_limit == nullptr) {
        write_cstr(err, err_cap, "missing restore record");
        return nullptr;
    }
    if (source == nullptr && len != 0) {
        write_cstr(err, err_cap, "missing source");
        return nullptr;
    }
    if (state == nullptr && state_len != 0) {
        write_cstr(err, err_cap, "missing saved state");
        return nullptr;
    }
    *sleep = 0.0f;
    *finished = 0;
    *memory_limit = 0;
    // Both sizes are refused before the engine reads them; the Rust side
    // reports the caps through ferroan_diag on the same refusals.
    if (len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        write_cstr(err, err_cap, "source exceeds the byte cap");
        return nullptr;
    }
    if (state_len > FERROAN_EXECUTOR_STATE_BYTES) {
        write_cstr(err, err_cap, "saved state exceeds the byte cap");
        return nullptr;
    }
    auto *session = new RegionSession();
    try {
        init_builtins();
        // The item's own LSL source, compiled the way the fresh start
        // compiles it. The image consumes the asset and keeps only what the
        // load produced, so this buffer ends with the call.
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
        // The compiled asset's header says the flavor and the API version,
        // so the environment is built to match it; restoreState refuses a
        // payload whose flavor disagrees with the image before it forks
        // anything.
        Luau::BytecodeHeader header;
        size_t bytecode_start = 0;
        if (!Luau::readBytecodeHeader(asset.bytes, out_len, header, bytecode_start)) {
            write_cstr(err, err_cap, "asset header did not parse");
            delete session;
            return nullptr;
        }
        if (header.apiVersion != 0) {
            write_cstr(err, err_cap, "asset header carries an API version this build does not run");
            delete session;
            return nullptr;
        }
        session->record.owner = std::this_thread::get_id();
        session->record.sim_fps = sim_fps;
        session->record.time_dilation = time_dilation;
        HostCallbacks callbacks;
        callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
        callbacks.populateEnvironment = populate_start;
        session->provisioner = std::make_shared<Provisioner<Script>>(callbacks);
        auto environment = session->provisioner->createEnvironment(header.isLSL, header.apiVersion);
        if (!environment || environment->getBaseState() == nullptr) {
            write_cstr(err, err_cap, "script environment did not open");
            delete session;
            return nullptr;
        }
        ImageConfig image_config;
        image_config.asset = asset.bytes;
        image_config.assetSize = out_len;
        image_config.name = "region-restore";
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
        if (!session->script) {
            write_cstr(err, err_cap, "the script did not instantiate");
            delete session;
            return nullptr;
        }
        // The engine's restoreState: it parses the whole payload first, so a
        // bad one leaves the script without an instance, and it refuses a
        // truncated payload, a version or flavor this build does not read, a
        // handler register that disagrees with its thread, and a state the
        // asset lacks.
        if (!session->script->restoreState(reinterpret_cast<const char *>(state), state_len)) {
            const std::string &fault = session->script->getFaultString();
            write_cstr(err, err_cap, fault.empty() ? "the engine refused the saved state" : fault.c_str());
            delete session;
            return nullptr;
        }
        // The engine's restoreState applied the payload's own memory limit
        // with setMemoryLimitUnsafe (Script.cpp 887), refusing only 0 and
        // above INT32_MAX (845-847). Ferroan's runtime never allows more
        // than kDefaultMemoryLimit: ll_set_memory_limit accepts only that
        // value, and the engine's setMemoryLimit cannot raise a limit at or
        // below the default (1163-1174). A stored or crossing payload is
        // outside input, so a restored session whose limit is above the
        // default is refused here, before the handle leaves the entry. The
        // restored limit is written out either way, so the caller's readout
        // reports the payload's own value on script.restored-memory.
        const long long restored_limit = session->script->getMemoryLimit();
        if (memory_limit != nullptr) {
            *memory_limit = restored_limit;
        }
        if (restored_limit > kDefaultMemoryLimit) {
            write_cstr(err, err_cap, "the saved state carries a memory limit above the engine default");
            delete session;
            return nullptr;
        }
        // A restored session posts nothing: the pending work is what the
        // payload's registers carry, and the changed post of a fresh start
        // is not part of the Luau thread.
        session->has_changed = false;
        session->changed_owed = false;
        session->finished = !session->script->isHandlerActive() &&
                            (session->script->getCurrentEvents() &
                                 (Luau::LSLEventBit::StateExit | Luau::LSLEventBit::StateEntry)) == 0 &&
                            !session->script->isStateChangePending() &&
                            session->script->getSleep() <= 0.0f;
        session->more = !session->finished;
        *sleep = session->script->getSleep();
        *finished = session->finished ? 1 : 0;
        return reinterpret_cast<FerroanRegion *>(session);
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        delete session;
        return nullptr;
    } catch (...) {
        write_cstr(err, err_cap, "region restore failed");
        delete session;
        return nullptr;
    }
}

// Writes every recorded say, in order: a little-endian int32 channel, a
// little-endian uint32 byte length, then the bytes. `*out_len` is the total
// the records need and `*says` their count, whether or not the buffer fits,
// the way the one-say entry reports its length first. Returns 0 written, 2
// the buffer is too small.
int write_say_records(const SayRecord &record, uint8_t *out, size_t out_cap, size_t *out_len,
                      size_t *says, char *err, size_t err_cap) {
    // Each message is at most FERROAN_EXECUTOR_CHUNK_BYTES and the count is
    // at most the cap the Rust side passed, so the total cannot wrap; the
    // saturating add keeps it honest anyway.
    uint64_t total = 0;
    for (const PureSay &say : record.says) {
        const uint64_t add = 8 + static_cast<uint64_t>(say.message.size());
        if (add > UINT64_MAX - total) {
            total = UINT64_MAX;
        } else {
            total += add;
        }
    }
    if (total > SIZE_MAX) {
        write_cstr(err, err_cap, "say record exceeds the buffer");
        return 2;
    }
    *out_len = static_cast<size_t>(total);
    *says = record.says.size();
    if (out == nullptr || total > out_cap) {
        write_cstr(err, err_cap, "say record exceeds the buffer");
        return 2;
    }
    size_t pos = 0;
    for (const PureSay &say : record.says) {
        uint32_t channel = static_cast<uint32_t>(say.channel);
        uint32_t len = static_cast<uint32_t>(say.message.size());
        out[pos++] = static_cast<uint8_t>(channel);
        out[pos++] = static_cast<uint8_t>(channel >> 8);
        out[pos++] = static_cast<uint8_t>(channel >> 16);
        out[pos++] = static_cast<uint8_t>(channel >> 24);
        out[pos++] = static_cast<uint8_t>(len);
        out[pos++] = static_cast<uint8_t>(len >> 8);
        out[pos++] = static_cast<uint8_t>(len >> 16);
        out[pos++] = static_cast<uint8_t>(len >> 24);
        std::memcpy(out + pos, say.message.data(), say.message.size());
        pos += say.message.size();
    }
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
                // The compiler refused the source: code 3, the compile phase.
                // Everything run_compiled reports is the run phase, code 1.
                write_err(err, err_cap, asset.bytes, out_len);
                return 3;
            }
            return run_compiled(asset.bytes, out_len, true, sim_fps, time_dilation, channel, message, message_cap,
                                message_len, nullptr, err, err_cap);
        }
        std::string asset;
        try {
            asset = Luau::compileAssetOrThrow(std::string(text, len), 0);
        } catch (const Luau::ParseErrors &ex) {
            // The parser refused the source: code 3, the compile phase. The
            // pinned compiler throws this type for a parse error; it is named
            // here so the refusal does not rest on it deriving from
            // std::exception (ParseResult.h 34).
            write_cstr(err, err_cap, ex.what());
            return 3;
        } catch (const Luau::CompileError &ex) {
            // The compiler refused the source: code 3, the compile phase,
            // named for the same reason (Compiler.h 79).
            write_cstr(err, err_cap, ex.what());
            return 3;
        } catch (const std::exception &ex) {
            // Anything else thrown around the compile is still the compile
            // phase: code 3. Both Luau types above derive from
            // std::exception at the pin; this is the net for any other
            // standard exception. The run phase is the outer catch below,
            // which reports code 1.
            write_cstr(err, err_cap, ex.what());
            return 3;
        }
        return run_compiled(asset.data(), asset.size(), false, sim_fps, time_dilation, channel, message,
                            message_cap, message_len, nullptr, err, err_cap);
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "script failed");
        return 1;
    }
}

extern "C" int ferroan_executor_run_snapshot_script(const uint8_t *source, size_t len, float sim_fps,
                                                    float time_dilation, const uint8_t *blob,
                                                    size_t blob_len, int32_t *channel,
                                                    uint8_t *message, size_t message_cap,
                                                    size_t *message_len, size_t *parse_observed,
                                                    char *err, size_t err_cap) {
    if (channel == nullptr || message_len == nullptr) {
        write_cstr(err, err_cap, "missing say record");
        return 1;
    }
    if (source == nullptr && len != 0) {
        write_cstr(err, err_cap, "missing source");
        return 1;
    }
    // The symmetric guard for the blob: a mismatched pair is refused here,
    // so the parse condition below only checks the length. The Rust wrapper
    // passes a slice's pointer and length together and cannot produce the
    // mismatch; this is the C boundary's own contract, as `missing source`
    // is for the source.
    if (blob == nullptr && blob_len != 0) {
        write_cstr(err, err_cap, "missing globals blob");
        return 1;
    }
    if (len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        write_cstr(err, err_cap, "source exceeds the byte cap");
        return 1;
    }
    if (blob_len > FERROAN_EXECUTOR_SNAPSHOT_BYTES) {
        write_cstr(err, err_cap, "snapshot globals exceed the byte cap");
        return 1;
    }
    try {
        init_builtins();
        const char *text = source == nullptr ? "" : reinterpret_cast<const char *>(source);
        size_t out_len = 0;
        bool is_error = false;
        FreeBuf asset;
        asset.bytes = luau_lsl_compile_asset(text, len, 0, &out_len, &is_error);
        if (asset.bytes == nullptr || is_error) {
            write_err(err, err_cap, asset.bytes, out_len);
            return 1;
        }
        std::vector<ParsedGlobal> globals;
        if (blob_len != 0) {
            SnapshotParse parse;
            if (!parse_globals(blob, blob_len, globals, parse)) {
                if (parse.crossed) {
                    // The element budget refused the parse. Return code 3
                    // tells the Rust side to report the crossing charge
                    // through ferroan-diag; the message is the fallback.
                    if (parse_observed != nullptr) {
                        *parse_observed = parse.crossed_charge;
                    }
                    write_cstr(err, err_cap, "snapshot globals exceed the element budget");
                    return 3;
                }
                if (parse.depth_crossed) {
                    // The depth bound refused the parse. Return code 4 tells
                    // the Rust side to report the crossing depth through
                    // ferroan-diag; the message is the fallback.
                    if (parse_observed != nullptr) {
                        *parse_observed = parse.crossed_depth;
                    }
                    write_cstr(err, err_cap, "snapshot globals nest deeper than 64 list levels");
                    return 4;
                }
                write_cstr(err, err_cap, "snapshot globals blob is malformed");
                return 1;
            }
        }
        return run_compiled(asset.bytes, out_len, true, sim_fps, time_dilation, channel, message,
                            message_cap, message_len, globals.empty() ? nullptr : &globals, err,
                            err_cap);
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "script failed");
        return 1;
    }
}

// P4.F1.7: like ferroan_executor_run_script, but records every say in order,
// up to the two caps the Rust side passes. The says go into `out`, each as a
// little-endian int32 channel, a little-endian uint32 byte length and the
// bytes; `*says` is the count. The recorded says are written even when the
// script faulted or the list cap stopped it, so the compare sees everything
// the script said before that. Returns 0 finished, 1 the script or a say
// failed (text in `err`), 2 the buffer is too small (`*out_len` is the size
// it needs), 3 a say passed the line cap, 4 a say passed the byte cap. Under
// 3 and 4 `*say_over` is the value that crossed: the line count including the
// say past the line cap, or the message-byte total including the say past the
// byte cap.
extern "C" int ferroan_executor_run_script_says(const uint8_t *source, size_t len, int is_lsl,
                                                float sim_fps, float time_dilation,
                                                size_t say_count_cap, size_t say_bytes_cap,
                                                uint8_t *out, size_t out_cap, size_t *out_len,
                                                size_t *says, uint64_t *say_over, char *err,
                                                size_t err_cap) {
    if (out_len == nullptr || says == nullptr) {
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
        SayRecord record;
        record.sim_fps = sim_fps;
        record.time_dilation = time_dilation;
        record.list_all = true;
        record.say_count_cap = say_count_cap;
        record.say_bytes_cap = say_bytes_cap;
        char fault[512];
        fault[0] = '\0';
        const char *text = source == nullptr ? "" : reinterpret_cast<const char *>(source);
        int status;
        if (is_lsl == 1) {
            size_t asset_len = 0;
            bool is_error = false;
            FreeBuf asset;
            asset.bytes = luau_lsl_compile_asset(text, len, 0, &asset_len, &is_error);
            if (asset.bytes == nullptr || is_error) {
                write_err(err, err_cap, asset.bytes, asset_len);
                return 1;
            }
            status = run_asset(asset.bytes, asset_len, true, record, nullptr, fault, sizeof(fault));
        } else {
            std::string asset = Luau::compileAssetOrThrow(std::string(text, len), 0);
            status = run_asset(asset.data(), asset.size(), false, record, nullptr, fault, sizeof(fault));
        }
        if (write_say_records(record, out, out_cap, out_len, says, err, err_cap) != 0) {
            return 2;
        }
        if (record.bad) {
            write_cstr(err, err_cap, "a say did not fit the record");
            return 1;
        }
        if (status == 1) {
            write_cstr(err, err_cap, fault);
            return 1;
        }
        if (status == 2) {
            if (say_over != nullptr) {
                *say_over = record.say_over_observed;
            }
            return record.say_over == 2 ? 4 : 3;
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
    // The print record is read back as strict UTF-8, so a lone surrogate a
    // pure function handed here becomes U+FFFD, the byte the pin writes.
    record->text.append(strict_utf8_text(text, text_len));
    return 0;
}

// A quanta script sees the memory functions, the F1.2, F1.3 and F1.5
// families, the P4.F1.7 pure string bindings and the five JSON functions of
// P4.F2.6 and P4.F2.7 (Q360, Q361) too: the scheduled scripts run the same
// fifteen functions on `ll` and the four `iw` names the default script's
// environment carries (populate_say), resolve `ll.Floor`, `ll.VecMag`,
// `ll.Rot2Axis` and the rest the same way (Q336, Q337, Q339), and resolve
// every JSON getter and setter the same way. Both quanta entries
// (`ferroan_executor_run_quanta` and `ferroan_executor_quanta_open`, which
// the scheduled `begin_script`/`resume_script` sessions build on) cover the
// scheduled entry from this one install. The say functions stay out: the
// quanta host context is the print record, not the say record `ll.Say` reads.
void populate_print(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    populate_intconv(environment, L);
    populate_vector(environment, L);
    lua_pushcfunction(L, capture_print, "capture_print");
    lua_setglobal(L, "print");
    register_pure(L, "ll");
    register_iw(L);
    populate_json(L);
    register_ossl(L);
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

// One restored script kept outside the region sessions: the golden-fixture
// evidence restores a payload the pinned engine saved, and verifies what the
// restored script can still do (SLGoldenFixtures.test.cpp, the "SLExecutor
// golden fixtures" case at 451). `record` is declared first so it outlives
// `script`, which holds its address through `hostContext`.
namespace {

struct SavedSession {
    PrintRecord record;
    std::shared_ptr<Provisioner<Script>> provisioner;
    std::shared_ptr<IImage> image;
    std::shared_ptr<Script> script;
};

// The window one saved dispatch or resume runs, the region drive's window:
// a short script finishes in one, a long one is preempted and the caller
// resumes it again, as the engine's own fixture test resumes to completion.
constexpr double kSavedQuanta = 0.0025;

int copy_saved_print(const SavedSession *session, uint8_t *printed, size_t printed_cap,
                     size_t *printed_len, char *err, size_t err_cap) {
    if (session->record.bad) {
        write_cstr(err, err_cap, "print record is not a string");
        return 1;
    }
    *printed_len = session->record.text.size();
    if (printed == nullptr || session->record.text.size() > printed_cap) {
        // The run answered; only the record does not fit. The length still
        // goes out, the shape the say record's overflow uses.
        write_cstr(err, err_cap, "print record exceeds the buffer");
        return 2;
    }
    if (!session->record.text.empty()) {
        std::memcpy(printed, session->record.text.data(), session->record.text.size());
    }
    return 0;
}

void saved_flags(const SavedSession *session, int *handler_active, float *sleep) {
    if (handler_active != nullptr) {
        *handler_active = session->script->isHandlerActive() ? 1 : 0;
    }
    if (sleep != nullptr) {
        *sleep = session->script->getSleep();
    }
}

// Builds the image from the asset and restores the payload onto a fresh
// script, the two entries' shared half. The caps are checked before the
// engine reads either buffer. `memory_limit` receives the limit the
// restored session carries, written when the payload parsed; a session
// whose limit is above the engine default is refused, as the region
// restore entry refuses it.
SavedSession *saved_restore(const uint8_t *asset, size_t asset_len, const uint8_t *state,
                            size_t state_len, void (*populate)(IEnvironment &, lua_State *),
                            const char *image_name, int64_t *memory_limit, char *err,
                            size_t err_cap) {
    if (asset == nullptr && asset_len != 0) {
        write_cstr(err, err_cap, "missing asset");
        return nullptr;
    }
    if (state == nullptr && state_len != 0) {
        write_cstr(err, err_cap, "missing saved state");
        return nullptr;
    }
    if (asset_len > FERROAN_EXECUTOR_ASSET_BYTES) {
        write_cstr(err, err_cap, "asset exceeds the byte cap");
        return nullptr;
    }
    if (state_len > FERROAN_EXECUTOR_STATE_BYTES) {
        write_cstr(err, err_cap, "saved state exceeds the byte cap");
        return nullptr;
    }
    auto *session = new SavedSession();
    try {
        init_builtins();
        Luau::BytecodeHeader header;
        size_t bytecode_start = 0;
        if (!Luau::readBytecodeHeader(reinterpret_cast<const char *>(asset), asset_len, header, bytecode_start)) {
            write_cstr(err, err_cap, "asset header did not parse");
            delete session;
            return nullptr;
        }
        if (header.apiVersion != 0) {
            write_cstr(err, err_cap, "asset header carries an API version this build does not run");
            delete session;
            return nullptr;
        }
        HostCallbacks callbacks;
        callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
        callbacks.populateEnvironment = populate;
        session->provisioner = std::make_shared<Provisioner<Script>>(callbacks);
        auto environment = session->provisioner->createEnvironment(header.isLSL, header.apiVersion);
        if (!environment || environment->getBaseState() == nullptr) {
            write_cstr(err, err_cap, "script environment did not open");
            delete session;
            return nullptr;
        }
        ImageConfig image_config;
        image_config.asset = reinterpret_cast<const char *>(asset);
        image_config.assetSize = asset_len;
        image_config.name = image_name;
        session->image = session->provisioner->buildImage(std::move(environment), image_config);
        if (!session->image || !session->image->isValid()) {
            const char *why =
                session->image ? session->image->getError().c_str() : "script image did not build";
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
        if (!session->script) {
            write_cstr(err, err_cap, "the script did not instantiate");
            delete session;
            return nullptr;
        }
        if (!session->script->restoreState(reinterpret_cast<const char *>(state), state_len)) {
            const std::string &fault = session->script->getFaultString();
            write_cstr(err, err_cap, fault.empty() ? "the engine refused the saved state" : fault.c_str());
            delete session;
            return nullptr;
        }
        // As the region restore entry: the engine applied the payload's own
        // limit with setMemoryLimitUnsafe, and Ferroan's runtime never
        // allows more than kDefaultMemoryLimit, so a session above it is
        // refused here. The restored limit is written out either way, for
        // the caller's readout on script.restored-memory.
        const long long restored_limit = session->script->getMemoryLimit();
        if (memory_limit != nullptr) {
            *memory_limit = restored_limit;
        }
        if (restored_limit > kDefaultMemoryLimit) {
            write_cstr(err, err_cap, "the saved state carries a memory limit above the engine default");
            delete session;
            return nullptr;
        }
        return session;
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        delete session;
        return nullptr;
    } catch (...) {
        write_cstr(err, err_cap, "saved script restore failed");
        delete session;
        return nullptr;
    }
}

} // namespace

extern "C" FerroanSaved *ferroan_executor_saved_open(const uint8_t *asset, size_t asset_len,
                                                     const uint8_t *state, size_t state_len,
                                                     int64_t *current_handler, int64_t *sticky_handler,
                                                     int64_t *current_events, int *current_state,
                                                     int *handler_active, float *sleep,
                                                     int64_t *memory_limit, char *err,
                                                     size_t err_cap) {
    if (current_handler == nullptr || sticky_handler == nullptr || current_events == nullptr ||
        current_state == nullptr || handler_active == nullptr || sleep == nullptr ||
        memory_limit == nullptr) {
        write_cstr(err, err_cap, "missing saved record");
        return nullptr;
    }
    *current_handler = 0;
    *sticky_handler = 0;
    *current_events = 0;
    *current_state = 0;
    *handler_active = 0;
    *sleep = 0.0f;
    *memory_limit = 0;
    SavedSession *session = saved_restore(
        asset, asset_len, state, state_len, populate_print, "saved", memory_limit, err, err_cap);
    if (session == nullptr) {
        return nullptr;
    }
    Script &script = *session->script;
    *current_handler = static_cast<int64_t>(script.getCurrentHandler());
    *sticky_handler = static_cast<int64_t>(script.getStickyHandler());
    *current_events = static_cast<int64_t>(script.getCurrentEvents());
    *current_state = script.getCurrentState();
    saved_flags(session, handler_active, sleep);
    return reinterpret_cast<FerroanSaved *>(session);
}

extern "C" int ferroan_executor_saved_dispatch(FerroanSaved *handle, int event, int *status,
                                               int *handler_active, float *sleep,
                                               uint8_t *printed, size_t printed_cap,
                                               size_t *printed_len, char *err, size_t err_cap) {
    if (status == nullptr || printed_len == nullptr) {
        write_cstr(err, err_cap, "missing run record");
        return 1;
    }
    *status = 0;
    *printed_len = 0;
    if (handler_active != nullptr) {
        *handler_active = 0;
    }
    if (sleep != nullptr) {
        *sleep = 0.0f;
    }
    if (handle == nullptr) {
        write_cstr(err, err_cap, "missing saved script");
        return 1;
    }
    auto *session = reinterpret_cast<SavedSession *>(handle);
    if (!session->script || !session->script->hasInstance()) {
        write_cstr(err, err_cap, "the script has no instance");
        return 1;
    }
    // The engine asserts on an index its registry does not know
    // (LUAU_ASSERT_ALWAYS at Script.cpp callEventHandler), so the index is
    // validated here, before the call.
    if (event < 1 || static_cast<unsigned>(event) >= static_cast<unsigned>(Luau::LSLEvent::KnownCount) ||
        Luau::lslEventName(event) == nullptr) {
        write_cstr(err, err_cap, "unknown event");
        return 1;
    }
    try {
        // The host served any sleep: clear it before the window, the shape
        // the region drive and the pin's resume use.
        session->script->setSleep(0.0f);
        RunWindow window(*session->script, kSavedQuanta);
        RunResult result = session->script->callEventHandler(event, nullptr);
        *status = static_cast<int>(result.status);
        saved_flags(session, handler_active, sleep);
        return copy_saved_print(session, printed, printed_cap, printed_len, err, err_cap);
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "saved dispatch failed");
        return 1;
    }
}

extern "C" int ferroan_executor_saved_resume(FerroanSaved *handle, int *status,
                                             int *handler_active, float *sleep,
                                             uint8_t *printed, size_t printed_cap,
                                             size_t *printed_len, char *err, size_t err_cap) {
    if (status == nullptr || printed_len == nullptr) {
        write_cstr(err, err_cap, "missing run record");
        return 1;
    }
    *status = 0;
    *printed_len = 0;
    if (handler_active != nullptr) {
        *handler_active = 0;
    }
    if (sleep != nullptr) {
        *sleep = 0.0f;
    }
    if (handle == nullptr) {
        write_cstr(err, err_cap, "missing saved script");
        return 1;
    }
    auto *session = reinterpret_cast<SavedSession *>(handle);
    if (!session->script || !session->script->hasInstance()) {
        write_cstr(err, err_cap, "the script has no instance");
        return 1;
    }
    try {
        session->script->setSleep(0.0f);
        RunWindow window(*session->script, kSavedQuanta);
        RunResult result = session->script->resumeEventHandler();
        *status = static_cast<int>(result.status);
        saved_flags(session, handler_active, sleep);
        return copy_saved_print(session, printed, printed_cap, printed_len, err, err_cap);
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "saved resume failed");
        return 1;
    }
}

extern "C" int ferroan_executor_saved_save(FerroanSaved *handle, uint8_t *out, size_t cap,
                                           size_t *out_len, size_t *big_len, char *err,
                                           size_t err_cap) {
    if (out_len == nullptr) {
        write_cstr(err, err_cap, "missing save length");
        return 1;
    }
    *out_len = 0;
    if (big_len != nullptr) {
        *big_len = 0;
    }
    if (handle == nullptr) {
        write_cstr(err, err_cap, "missing saved script");
        return 1;
    }
    auto *session = reinterpret_cast<SavedSession *>(handle);
    if (!session->script || !session->script->hasInstance()) {
        write_cstr(err, err_cap, "the script has no instance");
        return 1;
    }
    std::string payload;
    // The same serializeState as the region save: a failed allocation in the
    // payload string throws, and the catch keeps it from crossing the C
    // boundary. The byte cap applies here as it does in the region save:
    // the engine's own materialisation is uncapped, so the C entry point
    // refuses a payload past the cap before it writes the usable length or
    // copies anything, with code 3 and the observed length in `*big_len`.
    try {
        if (!session->script->serializeState(payload)) {
            write_cstr(err, err_cap, "the engine refused the save");
            return 1;
        }
        if (payload.size() > FERROAN_EXECUTOR_STATE_BYTES) {
            if (big_len != nullptr) {
                *big_len = payload.size();
            }
            write_cstr(err, err_cap, "the saved payload exceeds the byte cap");
            return 3;
        }
        *out_len = payload.size();
        if (out == nullptr || payload.size() > cap) {
            return 2;
        }
        if (!payload.empty()) {
            std::memcpy(out, payload.data(), payload.size());
        }
        return 0;
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "saved save failed");
        return 1;
    }
}

extern "C" void ferroan_executor_saved_close(FerroanSaved *handle) {
    if (handle == nullptr) {
        return;
    }
    delete reinterpret_cast<SavedSession *>(handle);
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


// ── The permission-grant session (P4.12) ─────────────────────────────────
//
// The engine's half of the pin's grant flow for one script, from
// Source/Phlox.ScriptEngine/LSLSystemAPI.cs at Pin10 7dbaf74dd6:
// llGetPermissions reads the mask the item carries (3411-3418), llTakeControls
// refuses with the pin's text on DEBUG_CHANNEL while the take-controls bit is
// missing (3420-3429, ShoutError 658-663) and writes the Control record when
// the bit is set (3439-3440), llRequestPermissions asks the host for the bit
// (3324-3403) and revokes take-controls at request time when the granter is
// another agent or the mask lacks the bit (3354-3357), and a zero agent or a
// zero mask asks nothing (3345-3352, whose lifecycle half is the region's).
// The host's answer applies as handleScriptAnswer applies it (3301-3322):
// the grant is the answer masked to what was asked, PermsChange
// notes the granter and the mask (3201-3221), NoteItemGrant notes the grant in
// the script's state (1285-1296), and run_time_permissions runs with the
// granted mask (3318-3320). The scene-side checks the pin makes around them -
// the granter's presence and child-agent state, the controls registration, the
// parcel check, implicit grants for sitters and attachments, the absent and
// muted granter, the teleport-attachment cut, the zero-agent and zero-mask
// lifecycle, and the instance lifecycle - belong to the region wiring that
// carries the dialog packet; this session is the engine's half, and the
// recording it is matched against (fixtures/script-oracle/permissions.txt)
// runs the flow above with the granter present.

namespace {

// The pin's chat cut: MaxChatBytes 1024 (LSLSystemAPI.cs 1563), a character
// the cut would split dropped whole (CapUtf8Bytes 1570-1582). The say log
// keeps what the cut delivers, because the recording's said lines are those.
constexpr size_t kPermsChatBytes = 1024;

// One host-supplied key: present, at most FERROAN_PERMS_KEY_BYTES, and every
// byte printable without a space, so the readout's lines keep one token per
// field. The Rust wrapper checks the same before the command is sent; this is
// the last line.
bool key_ok(const char *key, size_t len) {
    if (key == nullptr || len == 0 || len > FERROAN_PERMS_KEY_BYTES) {
        return false;
    }
    for (size_t i = 0; i < len; i += 1) {
        const unsigned char byte = static_cast<unsigned char>(key[i]);
        if (byte < 0x21 || byte > 0x7e) {
            return false;
        }
    }
    return true;
}

// The log bounds. FERROAN_PERMS_SAYS and FERROAN_PERMS_EVENTS in the header;
// the ids script.perms-says and script.perms-events in docs/LIMITS.md. The
// pin caps no log: its chat throttle is time, and its queue caps are the
// event queue's. These are the resource bounds of the session's observations.
constexpr size_t kPermsSays = FERROAN_PERMS_SAYS;
constexpr size_t kPermsEvents = FERROAN_PERMS_EVENTS;

struct PermSay {
    int32_t channel;
    std::string text;
};

struct PermControl {
    int32_t controls = 0;
    int32_t accept = 0;
    int32_t pass_on = 0;
};

// The per-session host context. SayRecord comes first and PermsRecord derives
// from it: the region-clock bindings cast the host context to SayRecord*, and
// for a derived single-inheritance object that cast stays the valid base
// conversion it is for the say record. The base's owner, sim_fps,
// time_dilation, off_thread and bad fields are the session's thread, the
// region clock the open stored, and the two refusal flags.
struct PermsRecord : SayRecord {
    std::string task_id; // the prim UUID the pin's question carries
    std::string owner_id; // llGetOwner's key
    int32_t mask = 0; // the item's PermsMask
    std::string granter; // the granter noted for the grant
    int32_t requested = 0; // m_requestedPerms
    bool question_pending = false;
    bool question_asked = false;
    bool has_control = false;
    PermControl control;
    std::vector<PermSay> says;
    std::vector<std::pair<std::string, bool>> events; // name, ran
    uint64_t posted = 0;
    uint64_t dispatched = 0;
    uint64_t dropped_says = 0;
    uint64_t dropped_events = 0;
    // The original byte length of each say the log cut at the pin's chat
    // bound (kPermsChatBytes), in cut order. The readout reports them once
    // on script.chat-bytes and drains them, as the drop counters do.
    std::vector<uint64_t> cut_says;
    int32_t take_controls_bit = 0; // PERMISSION_TAKE_CONTROLS
    int32_t debug_channel = 0; // DEBUG_CHANNEL
    // A run_time_permissions dispatch that did not finish inside its slices
    // leaves the handler mid-run; the session refuses further answers, as
    // nothing may be dispatched on top of an unfinished handler.
    bool unfinished = false;
};

// One say the session log keeps. The text is the script's own, cut as the pin
// cuts chat: the first kPermsChatBytes bytes, a character the cut would split
// dropped whole (CapUtf8Bytes checks utf8[cut] and backs to the character's
// start). A log at its bound drops the say and counts it; the readout reports
// the count and drains it, so a drop is reported once. A cut say records its
// original length; the readout reports it on script.chat-bytes and drains it,
// so the cut is reported once.
void log_perm_say(PermsRecord &record, int32_t channel, const char *text, size_t len) {
    if (record.says.size() >= kPermsSays) {
        record.dropped_says += 1;
        return;
    }
    size_t cut = len;
    if (cut > kPermsChatBytes) {
        record.cut_says.push_back(static_cast<uint64_t>(len));
        cut = kPermsChatBytes;
        while (cut > 0 && (static_cast<unsigned char>(text[cut]) & 0xC0) == 0x80) {
            cut -= 1;
        }
    }
    record.says.push_back(PermSay{channel, std::string(text, cut)});
}

void log_perm_event(PermsRecord &record, const char *name, bool ran) {
    if (record.events.size() >= kPermsEvents) {
        record.dropped_events += 1;
        return;
    }
    record.events.emplace_back(name, ran);
}

// The session's record, as ll_say takes the say record's: the script, its
// host context, the opening thread, and not a record already refused. A call
// off the opening thread is refused, not recorded.
PermsRecord *perms_record(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return nullptr;
    }
    auto *record = static_cast<PermsRecord *>(script->getHostContext());
    if (record == nullptr || record->bad) {
        return nullptr;
    }
    if (std::this_thread::get_id() != record->owner) {
        record->off_thread = true;
        record->bad = true;
        return nullptr;
    }
    return record;
}

// llGetOwner (LSLSystemAPI.cs 1793): the prim's owner, the key the host gave
// the session. The engine's key push parses the canonical form into a compact
// key, as any key value arrives at the script.
int ll_get_owner(lua_State *L) {
    PermsRecord *record = perms_record(L);
    if (record == nullptr) {
        return 0;
    }
    luaSL_pushuuidlstring(L, record->owner_id.data(), record->owner_id.size());
    return 1;
}

// llGetPermissions (LSLSystemAPI.cs 3411-3418): the item's PermsMask. The
// AutomaticLinkPermission term is the region's linked-prim state; the engine
// reads the mask the session's grant carries. The push is the LSL integer the
// memory functions push (see push_memory_int).
int ll_get_permissions(lua_State *L) {
    PermsRecord *record = perms_record(L);
    if (record == nullptr) {
        return 0;
    }
    return luaSL_pushnativeinteger(L, record->mask);
}

// The session's llSay (LSLSystemAPI.cs 1540-1545): the pin cuts the text as
// chat is cut and the say reaches the scene's chat; the session log keeps
// what the cut delivers. The default run's one-slot say record stays the
// default run's.
int ll_say_perm(lua_State *L) {
    PermsRecord *record = perms_record(L);
    if (record == nullptr) {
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
    if (text == nullptr) {
        record->bad = true;
        return 0;
    }
    log_perm_say(*record, static_cast<int32_t>(channel), text, text_len);
    return 0;
}

// A UUID is 16 bytes in every form the engine or the pin holds one: the
// compressed key's own bytes and the parsed text's value alike.
constexpr size_t kUuidBytes = 16;

// The pin's UUID value of an agent text (LSLSystemAPI.cs 3326, the
// UUID.TryParse): the agent gate's shapes - 32 hex digits or the canonical
// 36 with dashes at 8, 13, 18 and 23 - reduced to the 16 bytes the parse
// produces. Each digit takes either case: the pin compares UUID values, and
// case is not part of the value. A dash anywhere else, any other character,
// or a digit count other than 32 yields nothing - and the count is refused
// as the digits come, before the index, because a dash-free 36-hex text
// (an uncompressed key the engine's strict parse would not compress) runs
// the count to 36 and the index would run past the array. The host's
// granter text reaches the same parse unwrapped through granter_is_agent.
// The scan stays inside the caller's measured bound, so a long value is
// never read whole. With the count refused early, the acceptance is exactly
// the gate's: a 36-length text passes only with its four dashes at the
// canonical positions and 32 digits between them.
bool uuid_parses(const char *text, size_t len, uint8_t out[kUuidBytes]) {
    if (len != 32 && len != 36) {
        return false;
    }
    uint8_t bytes[kUuidBytes] = {0};
    size_t digit = 0;
    for (size_t i = 0; i < len; i += 1) {
        const char c = text[i];
        if (c == '-') {
            if (len != 36 || (i != 8 && i != 13 && i != 18 && i != 23)) {
                return false;
            }
            continue;
        }
        uint8_t nibble;
        if (c >= '0' && c <= '9') {
            nibble = static_cast<uint8_t>(c - '0');
        } else if (c >= 'a' && c <= 'f') {
            nibble = static_cast<uint8_t>(10 + static_cast<uint8_t>(c - 'a'));
        } else if (c >= 'A' && c <= 'F') {
            nibble = static_cast<uint8_t>(10 + static_cast<uint8_t>(c - 'A'));
        } else {
            return false;
        }
        if (digit >= 32) {
            return false;
        }
        if (digit & 1) {
            bytes[digit >> 1] |= nibble;
        } else {
            bytes[digit >> 1] = static_cast<uint8_t>(nibble << 4);
        }
        digit += 1;
    }
    if (digit != 32) {
        return false;
    }
    memcpy(out, bytes, kUuidBytes);
    return true;
}

// The gate reads the agent through the engine's own accessor: a key hands
// back the bytes it holds, and a string is returned as it is - the engine's
// note says the value "may actually be a valid UUID, we're just not sure"
// and that it is "up to the consumer to check" (llsl.cpp luaSL_checkuuid).
// A compressed key holds the engine's own parsed UUID - the engine only
// builds one from a UUID string it parsed (luaSL_pushuuidlstring) - and
// holds exactly its 16 bytes: the engine's own key tests read those same
// bytes back (llsl.cpp's lsl_is_key_truthy memcmp's them against the null
// UUID, and lsl_tostring_uuid asserts the length). The key lives on the
// stack for the call, so the 16-byte read stays inside what the engine
// itself reads, and those bytes are the pin's UUID value without a re-scan.
// Every other form is checked: the VM converts a string argument to the
// declared key parameter at the call, so a literal or a variable agent that
// is not a UUID arrives as a key holding the script's own bytes, and the
// pin gates those through UUID.TryParse on the string form
// (LSLSystemAPI.cs 3325). The bytes are measured before they are scanned.
// The accessor hands back NUL-terminated text and a key carries no public
// length (lua_LSLUUID is a flag and the text), so the measure is a
// read-only walk over bytes the script has already materialized: the
// engine's memory account rejects any allocation past the script's limit,
// so the walk cannot run away. The UUID scan and every stored copy stay
// inside the key bound, and a value over the bound or of neither shape asks
// nothing. A string value would carry its own length through lua_tolstring,
// but the VM converts a string argument to the declared key parameter, so
// this call site never sees one. `out` receives the pin's 16 UUID bytes,
// and only when the parse takes the agent.
bool agent_parses(lua_State *L, uint8_t out[kUuidBytes]) {
    uint8_t type = luaSL_lsl_type(L, 1);
    if (type != static_cast<uint8_t>(LSLIType::LST_KEY) &&
        type != static_cast<uint8_t>(LSLIType::LST_STRING)) {
        return false;
    }
    bool compressed = false;
    const char *text = luaSL_checkuuid(L, 1, &compressed);
    if (text == nullptr) {
        return false;
    }
    if (type == static_cast<uint8_t>(LSLIType::LST_KEY) && compressed) {
        memcpy(out, text, kUuidBytes);
        return true;
    }
    size_t len = strlen(text);
    if (len == 0 || len > FERROAN_PERMS_KEY_BYTES) {
        return false;
    }
    return uuid_parses(text, len, out);
}

// The pin's zero agent (LSLSystemAPI.cs 3345: agentID == UUID.Zero). A zero
// UUID is zero in every form the gate takes - all 16 bytes zero, all 32
// digits '0' - and the engine's own null-UUID test compares the same 16
// bytes against zero (llsl.cpp's lsl_is_key_truthy).
bool is_zero_uuid(const uint8_t bytes[kUuidBytes]) {
    for (size_t i = 0; i < kUuidBytes; i += 1) {
        if (bytes[i] != 0) {
            return false;
        }
    }
    return true;
}

// The pin's request-time granter comparison (LSLSystemAPI.cs 3356:
// item.PermsGranter != agentID), as UUID values. The session's granter is
// the key text the host noted for the answer, already bounded and
// printable; a session that noted no granter is the pin's UUID.Zero,
// which no agent can be here - the zero branch returned above - so an
// empty or unparseable granter text is a different agent, and the pin's
// comparison calls it different the same way.
bool granter_is_agent(const std::string &granter, const uint8_t agent[kUuidBytes]) {
    uint8_t bytes[kUuidBytes];
    return uuid_parses(granter.c_str(), granter.size(), bytes) &&
           memcmp(bytes, agent, kUuidBytes) == 0;
}

// The pin's revoke at request time (LSLSystemAPI.cs 3354-3357): a request
// whose granter is not the asking agent, or whose mask carries no
// take-controls bit, ends that permission before any question goes out.
// EndPermissions (3472-3501) forgets the Control record (3479-3485),
// strips the revoked bit from the mask (3498) and clears the noted
// granter when nothing is left (3499). The controls' release on the
// avatar and the parcel check are the region's; the session's record is
// the record.
void revoke_take_controls(PermsRecord &record) {
    record.has_control = false;
    record.mask &= ~record.take_controls_bit;
    if (record.mask == 0) {
        record.granter.clear();
    }
}

// llRequestPermissions (LSLSystemAPI.cs 3324-3403): the engine's half is the
// question. The pin validates the agent, hooks the agent's client and sends
// the question with the prim's id and the mask asked; the answer path
// (ferroan_executor_perms_answer) applies what comes back. A zero agent or a
// zero mask asks nothing here: the pin's zero branch (agentID == UUID.Zero
// || perm == 0, 3345-3352) ends every permission and posts
// run_time_permissions 0 without asking, and that lifecycle branch belongs
// to the region wiring row that carries the dialog packet; the recording
// does not exercise it. A request from another agent, or one without the
// take-controls bit, revokes that permission at request time (3354-3357),
// before the question goes out.
int ll_request_permissions(lua_State *L) {
    PermsRecord *record = perms_record(L);
    if (record == nullptr) {
        return 0;
    }
    int is_integer = 0;
    int mask = lua_tointegerx(L, 2, &is_integer);
    if (is_integer == 0) {
        record->bad = true;
        return 0;
    }
    uint8_t agent[kUuidBytes];
    if (!agent_parses(L, agent) || mask == 0 || is_zero_uuid(agent)) {
        return 0;
    }
    if (!granter_is_agent(record->granter, agent) ||
        (mask & record->take_controls_bit) == 0) {
        revoke_take_controls(*record);
    }
    // A second request replaces the first, as the pin re-hooks the client
    // (ClearWaitingForScriptAnswer at 3392-3399) and keeps the new mask.
    record->requested = static_cast<int32_t>(mask);
    record->question_asked = true;
    record->question_pending = true;
    return 0;
}

// The pin's refusal text: ShoutError says "Script error: " plus the text
// (LSLSystemAPI.cs 662), and llTakeControls shouts "llTakeControls:
// PERMISSION_TAKE_CONTROLS not granted." (3427). The recording's said line
// carries the two joined.
const char kTakeControlsDenial[] =
    "Script error: llTakeControls: PERMISSION_TAKE_CONTROLS not granted.";

// llTakeControls (LSLSystemAPI.cs 3420-3443): the mask check first. With the
// take-controls bit missing the pin refuses and shouts its text on
// DEBUG_CHANNEL (ShoutError 658-663, cut as chat is cut), and writes nothing.
// With the bit set the call proceeds and writes the Control record
// {controls, accept, pass_on} the recording reads (3439-3440). The pin's
// granter-presence, child-agent, controls-registration and parcel checks are
// the region's.
int ll_take_controls(lua_State *L) {
    PermsRecord *record = perms_record(L);
    if (record == nullptr) {
        return 0;
    }
    int ok_one = 0;
    int ok_two = 0;
    int ok_three = 0;
    int controls = lua_tointegerx(L, 1, &ok_one);
    int accept = lua_tointegerx(L, 2, &ok_two);
    int pass_on = lua_tointegerx(L, 3, &ok_three);
    if (ok_one == 0 || ok_two == 0 || ok_three == 0) {
        record->bad = true;
        return 0;
    }
    if ((record->mask & record->take_controls_bit) == 0) {
        log_perm_say(*record, record->debug_channel, kTakeControlsDenial,
                     sizeof(kTakeControlsDenial) - 1);
        return 0;
    }
    record->has_control = true;
    record->control = PermControl{static_cast<int32_t>(controls), static_cast<int32_t>(accept),
                                  static_cast<int32_t>(pass_on)};
    return 0;
}

void register_perms(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_say_perm, "Say");
        lua_rawsetfield(L, -2, "Say");
        lua_pushcfunction(L, ll_get_region_fps, "GetRegionFPS");
        lua_rawsetfield(L, -2, "GetRegionFPS");
        lua_pushcfunction(L, ll_get_region_time_dilation, "GetRegionTimeDilation");
        lua_rawsetfield(L, -2, "GetRegionTimeDilation");
        lua_pushcfunction(L, ll_get_owner, "GetOwner");
        lua_rawsetfield(L, -2, "GetOwner");
        lua_pushcfunction(L, ll_get_permissions, "GetPermissions");
        lua_rawsetfield(L, -2, "GetPermissions");
        lua_pushcfunction(L, ll_request_permissions, "RequestPermissions");
        lua_rawsetfield(L, -2, "RequestPermissions");
        lua_pushcfunction(L, ll_take_controls, "TakeControls");
        lua_rawsetfield(L, -2, "TakeControls");
    }
    lua_pop(L, 1);
}

// A permission session sees the memory functions too, the same bindings the
// default run installs, beside the say and the grant functions.
void populate_perms(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    register_perms(L, "ll");
    register_perms(L, "llcompat");
}

// The run_time_permissions argument: the pin posts the granted mask as the
// event's one integer (LSLSystemAPI.cs 3318-3320). The push is the LSL
// integer the memory functions push.
void push_perm_mask(lua_State *L, void *ctx) {
    int32_t mask = *static_cast<const int32_t *>(ctx);
    luaSL_pushnativeinteger(L, mask);
}

// One live permission session. `record` is declared first so it outlives
// `script`, which holds its address as the host context.
struct PermsSession {
    PermsRecord record;
    std::shared_ptr<Provisioner<Script>> provisioner;
    std::shared_ptr<IImage> image;
    std::shared_ptr<Script> script;
};

// The pin's constants come from the engine's own builtins table - the same
// builtins.txt the compiler folded the script against: PERMISSION_TAKE_CONTROLS
// (SlConst.cs 218) and DEBUG_CHANNEL (SlConst.cs 77). A missing constant
// refuses the session rather than guessing a value.
bool read_perm_constants(PermsRecord &record, char *err, size_t err_cap) {
    const Luau::SLConstant *take = Luau::luauSL_find_constant("PERMISSION_TAKE_CONTROLS");
    const Luau::SLConstant *debug = Luau::luauSL_find_constant("DEBUG_CHANNEL");
    if (take == nullptr || take->type != Luau::SLConstantType::Integer || debug == nullptr ||
        debug->type != Luau::SLConstantType::Integer) {
        write_cstr(err, err_cap, "the engine has no permission constant");
        return false;
    }
    record.take_controls_bit = take->valueInteger;
    record.debug_channel = debug->valueInteger;
    return true;
}

// The open phase's drive: the staged main first, then state_entry, the same
// slices the default run takes (run_compiled). The event log records what the
// run did: the pin's tap logs each completed event as ran or dropped, and a
// script with no state_entry handler has its event dropped
// (PhloxExecutionScheduler.cs 1813, FindEventHandler null).
int drive_state_entry(PermsSession &session, uint8_t *slices_hit, char *err, size_t err_cap) {
    Script &script = *session.script;
    PermsRecord &record = session.record;
    RunResult result;
    bool dispatched = false;
    bool logged = false;
    // The loop can break before the first slice runs - the pending-and-handled
    // guard fails when no state_entry handler answers - so the post-loop reads
    // of `result` run only under `ran`. The struct's default value is never
    // relied on.
    bool ran = false;
    int slices = 0;
    for (int slice = 0; slice < FERROAN_PERMS_SLICES; slice += 1) {
        int event = Luau::LSLEvent::None;
        if (!script.isHandlerActive()) {
            const bool entry_pending =
                (script.getCurrentEvents() & Luau::LSLEventBit::StateEntry) != 0;
            const bool entry_handled =
                (script.getEventHandlers() & Luau::LSLEventBit::StateEntry) != 0;
            if (entry_pending && entry_handled) {
                event = Luau::LSLEvent::StateEntry;
                dispatched = true;
            } else {
                break;
            }
        }
        RunWindow window(script, 1.0);
        if (event != Luau::LSLEvent::None) {
            result = script.callEventHandler(event, nullptr);
        } else {
            result = script.resumeEventHandler();
        }
        ran = true;
        slices += 1;
        if (result.status == HandlerRunStatus::Ok && dispatched && !logged) {
            log_perm_event(record, "STATE_ENTRY", true);
            logged = true;
        }
        if (result.status != HandlerRunStatus::Preempted && result.status != HandlerRunStatus::Ok) {
            break;
        }
        if (result.status == HandlerRunStatus::Ok && event == Luau::LSLEvent::StateEntry) {
            break;
        }
    }
    if (!logged && (script.getCurrentEvents() & Luau::LSLEventBit::StateEntry) != 0) {
        // Posted and never dispatched: the pin drops what no handler takes.
        script.setCurrentEvents(script.getCurrentEvents() & ~Luau::LSLEventBit::StateEntry);
        log_perm_event(record, "STATE_ENTRY", false);
    }
    if (ran) {
        if (result.status == HandlerRunStatus::Fault) {
            const char *fault = script.getFaultString().c_str();
            if (fault == nullptr || fault[0] == '\0') {
                fault = "script faulted";
            }
            write_cstr(err, err_cap, fault);
            return 1;
        }
        if (result.status != HandlerRunStatus::Ok) {
            // The budget ran out when every slice's run window expired on a
            // handler still mid-run; any other unfinished finish (a state
            // change this session does not pump) is not the budget. The Rust
            // side reports script.perms-slices on the flag.
            if (slices_hit != nullptr) {
                *slices_hit = (slices == FERROAN_PERMS_SLICES &&
                               result.status == HandlerRunStatus::Preempted)
                                  ? 1
                                  : 0;
            }
            write_cstr(err, err_cap, "state_entry did not finish");
            return 1;
        }
    }
    if (record.off_thread) {
        write_cstr(err, err_cap, "a permission call ran off the calling thread");
        return 1;
    }
    if (record.bad) {
        write_cstr(err, err_cap, "a permission call took a bad argument");
        return 1;
    }
    return 0;
}

// The answer phase's dispatch: the pin posts run_time_permissions with the
// item's mask (LSLSystemAPI.cs 3318-3320) and the scheduler runs it on its
// next pass. An event no handler takes is dropped, as the pin drops it
// (PhloxExecutionScheduler.cs 1813).
int dispatch_run_time_permissions(PermsSession &session, int32_t mask, uint8_t *slices_hit,
                                  char *err, size_t err_cap) {
    Script &script = *session.script;
    PermsRecord &record = session.record;
    const uint64_t bit = Luau::LSLEventBit::RunTimePermissions;
    if ((script.getEventHandlers() & bit) == 0) {
        log_perm_event(record, "RUN_TIME_PERMISSIONS", false);
        return 0;
    }
    script.setCurrentEvents(script.getCurrentEvents() | bit);
    int32_t value = mask;
    RunResult result;
    bool logged = false;
    int slices = 0;
    for (int slice = 0; slice < FERROAN_PERMS_SLICES; slice += 1) {
        RunWindow window(script, 1.0);
        if (slice == 0) {
            result = script.callEventHandler(Luau::LSLEvent::RunTimePermissions, push_perm_mask, &value);
        } else {
            result = script.resumeEventHandler();
        }
        slices += 1;
        if (result.status == HandlerRunStatus::Ok) {
            log_perm_event(record, "RUN_TIME_PERMISSIONS", true);
            logged = true;
            break;
        }
        if (result.status != HandlerRunStatus::Preempted) {
            break;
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
    if (result.status != HandlerRunStatus::Ok && result.status != HandlerRunStatus::NotRun) {
        // The handler is mid-run - preempted past the slices, or a state
        // change this session does not pump. Seal the session: a later answer
        // must not dispatch on top of an unfinished handler. The budget ran
        // out only when every slice's run window expired on the handler; the
        // Rust side reports script.perms-slices on the flag.
        record.unfinished = true;
        if (slices_hit != nullptr) {
            *slices_hit = (slices == FERROAN_PERMS_SLICES &&
                           result.status == HandlerRunStatus::Preempted)
                              ? 1
                              : 0;
        }
        write_cstr(err, err_cap, "run_time_permissions did not finish");
        return 1;
    }
    if (!logged) {
        // The handler set says handled but no function answers: the pin drops
        // what no handler takes.
        log_perm_event(record, "RUN_TIME_PERMISSIONS", false);
    }
    return 0;
}

std::string hex_lower(const std::string &bytes) {
    static const char digits[] = "0123456789abcdef";
    std::string out;
    out.reserve(bytes.size() * 2);
    for (char c : bytes) {
        out.push_back(digits[static_cast<unsigned char>(c) >> 4]);
        out.push_back(digits[static_cast<unsigned char>(c) & 0x0F]);
    }
    return out;
}

} // namespace

extern "C" FerroanPerms *ferroan_executor_perms_open(const uint8_t *source, size_t len,
                                                     const char *task_id, size_t task_len,
                                                     const char *owner_id, size_t owner_len,
                                                     float sim_fps, float time_dilation, char *err,
                                                     size_t err_cap, uint8_t *slices_hit) {
    if (slices_hit != nullptr) {
        *slices_hit = 0;
    }
    if (source == nullptr && len != 0) {
        write_cstr(err, err_cap, "missing source");
        return nullptr;
    }
    if (len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        write_cstr(err, err_cap, "source exceeds the byte cap");
        return nullptr;
    }
    if (!key_ok(task_id, task_len) || !key_ok(owner_id, owner_len)) {
        write_cstr(err, err_cap, "a session key is missing, too long, or not printable");
        return nullptr;
    }
    auto *session = new PermsSession();
    try {
        init_builtins();
        const char *text = reinterpret_cast<const char *>(source);
        size_t out_len = 0;
        bool is_error = false;
        FreeBuf asset;
        asset.bytes = luau_lsl_compile_asset(text, len, 0, &out_len, &is_error);
        if (asset.bytes == nullptr || is_error) {
            write_err(err, err_cap, asset.bytes, out_len);
            delete session;
            return nullptr;
        }
        Luau::BytecodeHeader header;
        size_t bytecode_start = 0;
        if (!Luau::readBytecodeHeader(asset.bytes, out_len, header, bytecode_start) || !header.isLSL ||
            header.apiVersion != 0) {
            write_cstr(err, err_cap, "asset header does not match the environment");
            delete session;
            return nullptr;
        }
        PermsRecord &record = session->record;
        record.owner = std::this_thread::get_id();
        record.sim_fps = sim_fps;
        record.time_dilation = time_dilation;
        record.task_id.assign(task_id, task_len);
        record.owner_id.assign(owner_id, owner_len);
        if (!read_perm_constants(record, err, err_cap)) {
            delete session;
            return nullptr;
        }
        HostCallbacks callbacks;
        callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
        callbacks.populateEnvironment = populate_perms;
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
        image_config.name = "perms";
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
        script_config.hostContext = &record;
        session->script = session->provisioner->instantiateScript(session->image, script_config);
        if (!session->script || !session->script->loadDefaultState()) {
            write_cstr(err, err_cap, "default state did not load");
            delete session;
            return nullptr;
        }
        if (drive_state_entry(*session, slices_hit, err, err_cap) != 0) {
            delete session;
            return nullptr;
        }
        return reinterpret_cast<FerroanPerms *>(session);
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

extern "C" int ferroan_executor_perms_answer(FerroanPerms *handle, const char *granter,
                                             size_t granter_len, int32_t answer, char *err,
                                             size_t err_cap, uint8_t *slices_hit) {
    if (slices_hit != nullptr) {
        *slices_hit = 0;
    }
    if (handle == nullptr) {
        write_cstr(err, err_cap, "missing session");
        return 1;
    }
    if (!key_ok(granter, granter_len)) {
        write_cstr(err, err_cap, "the granter key is missing, too long, or not printable");
        return 1;
    }
    auto *session = reinterpret_cast<PermsSession *>(handle);
    PermsRecord &record = session->record;
    if (std::this_thread::get_id() != record.owner) {
        write_cstr(err, err_cap, "the session is answered off its thread");
        return 1;
    }
    if (record.bad) {
        write_cstr(err, err_cap, "a permission call took a bad argument");
        return 1;
    }
    if (record.unfinished) {
        write_cstr(err, err_cap, "the session's last run_time_permissions did not finish");
        return 1;
    }
    if (!record.question_pending) {
        // The pin's guard: an answer for a question no longer waiting is
        // dropped (handleScriptAnswer, LSLSystemAPI.cs 3301-3322).
        write_cstr(err, err_cap, "no question is pending");
        return 1;
    }
    if (session->script == nullptr) {
        write_cstr(err, err_cap, "the session has no script");
        return 1;
    }
    try {
        // handleScriptAnswer: a viewer can only grant what was asked
        // (LSLSystemAPI.cs 3313). An answer without the take-controls bit
        // ends the permission and forgets the Control record with it
        // (3315-3316, EndPermissions 3455+).
        int32_t granted = answer & record.requested;
        if ((granted & record.take_controls_bit) == 0) {
            record.has_control = false;
        }
        // PermsChange notes the granter and the mask (3201-3221);
        // NoteItemGrant clears the noted grant when the mask is zero
        // (1285-1296).
        record.mask = granted;
        record.granter = granted == 0 ? std::string() : std::string(granter, granter_len);
        record.question_pending = false;
        record.posted += 1;
        int code = dispatch_run_time_permissions(*session, granted, slices_hit, err, err_cap);
        record.dispatched += 1;
        if (code != 0) {
            return code;
        }
        if (record.off_thread) {
            write_cstr(err, err_cap, "a permission call ran off the calling thread");
            return 1;
        }
        if (record.bad) {
            write_cstr(err, err_cap, "a permission call took a bad argument");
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

extern "C" int ferroan_executor_perms_readout(FerroanPerms *handle, uint8_t *out, size_t out_cap,
                                              size_t *out_len, char *err, size_t err_cap) {
    if (out_len != nullptr) {
        *out_len = 0;
    }
    if (handle == nullptr || out_len == nullptr) {
        write_cstr(err, err_cap, "missing readout record");
        return 1;
    }
    auto *session = reinterpret_cast<PermsSession *>(handle);
    PermsRecord &record = session->record;
    // The readout reads the record and drains the cut entries and the drop
    // counters, so it runs on the owning thread like the answer does; an
    // off-thread read races the drain rather than failing, and the shim
    // refuses it.
    if (std::this_thread::get_id() != record.owner) {
        write_cstr(err, err_cap, "the session is read off its thread");
        return 1;
    }
    std::string log;
    for (const auto &event : record.events) {
        log += "event " + event.first + (event.second ? " ran" : " dropped") + "\n";
    }
    for (const auto &say : record.says) {
        log += "said " + std::to_string(say.channel) + " " + hex_lower(say.text) + "\n";
    }
    if (record.question_asked) {
        log += "question " + record.task_id + " " + std::to_string(record.requested) + "\n";
    }
    if (record.has_control) {
        log += "controls " + std::to_string(record.control.controls) + " " +
               std::to_string(record.control.accept) + " " + std::to_string(record.control.pass_on) + "\n";
    }
    if (!record.granter.empty()) {
        log += "granter " + record.granter + "\n";
    }
    log += "mask " + std::to_string(record.mask) + "\n";
    // The session dispatches run_time_permissions inside the answer, so
    // nothing stays posted between the two counters: the queue reads 0, as
    // the pin's queue reads 0 after the run (the recording's queue line).
    // The counters would carry a pending event if a later row made the
    // dispatch deferred; the recording has no mid-run queue line to check
    // one against, so the field stays and the invariant is stated here.
    log += "queue " + std::to_string(record.posted - record.dispatched) + "\n";
    // The cut entries and the drop counters drain with the readout: what
    // happened since the last readout, so a cut is reported once on
    // script.chat-bytes and a drop once on script.perms-says or
    // script.perms-events. A refused readout drains nothing, so the entries
    // and the counts live for the next read that carries them.
    for (const uint64_t observed : record.cut_says) {
        log += "cut " + std::to_string(observed) + "\n";
    }
    log += "dropped-says " + std::to_string(record.dropped_says) + "\n";
    log += "dropped-events " + std::to_string(record.dropped_events) + "\n";
    if (out_len != nullptr) {
        *out_len = log.size();
    }
    if (out == nullptr || log.size() > out_cap) {
        write_cstr(err, err_cap, "observation record exceeds the buffer");
        return 2;
    }
    if (!log.empty()) {
        std::memcpy(out, log.data(), log.size());
    }
    record.cut_says.clear();
    record.dropped_says = 0;
    record.dropped_events = 0;
    return 0;
}

extern "C" void ferroan_executor_perms_close(FerroanPerms *handle) {
    if (handle == nullptr) {
        return;
    }
    delete reinterpret_cast<PermsSession *>(handle);
}
