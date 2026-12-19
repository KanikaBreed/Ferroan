// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT
//
// C++ shim over Linden's Executor. This is the D13 exception in D123.
// It is MIT, like the engine it links. The Rust crate calls only the
// functions in ferroan_executor.h.
//
// The ported bodies are the F1.2 integer family (`llFloor`, `llCeil`,
// `llRound`, `llModPow` and the `FloatToInteger` guard they share) and
// the P4.F2.2 structural list edits (`llList2List`, `llDeleteSubList`,
// `llList2ListStrided`, `llListInsertList`, `llList2ListSlice`,
// `llListReplaceList`, under the `NormaliseLslRange`/`InLslRange` rule).
// The rest of this file is Ferroan's own shim code. The ported sources'
// notices:
//
// Copyright (c) InWorldz Halcyon Developers
// Copyright (c) Contributors, http://opensimulator.org/
//
// Ported from LSL_Api.cs
// Massively adapted by InWorldz, LLC in March 2011
//
// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to C++ for Ferroan from
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs
//   (cite lines 1-37; the same BSD text is licenses/Halcyon.txt)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Those ported portions remain available under BSD-3-Clause and form part
// of Ferroan's MIT-licensed work. The C# sources are not copied.
//
// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// The `FloatToInteger` guard also ports
//   Source/InWorldz.Phlox/Util/LslConvert.cs
//   (lines 22-27)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// and remains available under MPL-2.0.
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

#include <algorithm>
#include <atomic>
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
#include <random>
#include <string>
#include <stdexcept>
#include <thread>
#include <type_traits>
#include <utility>
#include <vector>

// The key bytes of ll_generate_key come from the operating system's CSPRNG,
// not from the script stream below, so each supported platform's own system
// call is included here, once. build.rs links bcrypt for the two Windows
// layouts; the other two platforms take it from libc.
#if defined(_WIN32)
// The SDK's bcrypt.h is not self-contained: its only include is
// <winapifamily.h>, and it takes LONG, ULONG, PUCHAR, BOOLEAN and the CNG
// handle types from winnt.h and windef.h. Its own NTSTATUS fallback needs
// LONG too, so nothing earlier in this file can supply it and <windows.h>
// must come first. WIN32_LEAN_AND_MEAN keeps the rest of the SDK out and
// NOMINMAX stops windows.h's min and max macros from eating the
// std::numeric_limits<int32_t>::max() and ::min() uses further down. The
// pinned engine's own sources do the same two things before including it
// (Executor/src/Scheduler.cpp and Analysis/src/TypedAllocator.cpp at the
// engine pin), and mingw-w64's bcrypt.h has the same shape, so one order
// covers both Windows layouts build.rs knows.
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <bcrypt.h>
#elif defined(__APPLE__)
#include <stdlib.h> // arc4random_buf
#elif defined(__linux__)
#include <sys/random.h>
#include <cerrno>
#else
#error "ferroan-scripting has no operating-system random source for this platform"
#endif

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
// The pure script functions of P4.F1.7 (Q341) and P4.F1.8 (Q342). The
// bodies are Rust, in
// crates/ferroan-scripting/src/functions/strings.rs, and the C entry the
// trampolines call is in crates/ferroan-scripting/src/executor.rs, the D123
// boundary that marshals the Lua values. Since Q432b the trampolines, the
// function ids and the registration are generated: every binding is its own
// file under src/bindings/, build.rs scans that directory and writes
// ferroan_bindings.inc under OUT_DIR, and the include where register_pure
// used to sit carries the enum, the fragments and the generated
// register_pure. The status codes stay hand-written: they are the call
// contract, and no binding adds one.
// ---------------------------------------------------------------------------

/// One element of a scene list, mirroring `FerroanSceneElement` in
/// executor.rs. `kind` is the engine's own `LSLIType` number; a list
/// element's children are the `child_span` slots that follow it in preorder,
/// `child_count` of them. The text pointers are the VM's for the duration of
/// the call, as the pure path's string slots are.
///
/// The definition lives up here rather than with the scene section that
/// mostly uses it (Q432d): the pure block's list slots point at the same
/// elements — the pure path's list arguments ride the scene walk — and the
/// pure block sits outside the anonymous namespace the scene section is in,
/// so a type both blocks share cannot be declared inside it.
struct FerroanSceneElement {
    int32_t kind;
    int32_t int_value;
    float float_value;
    float components[4];
    const uint8_t *text;
    size_t text_len;
    size_t child_count;
    size_t child_span;
};

/// The argument block, mirroring `FerroanPureArgs` in executor.rs. Up to
/// four string arguments, four integer arguments, two floats, one vector
/// and two lists, in call order within each kind; the function id says
/// which slots the call uses. Q344 raised the string count from three to
/// four for `llVerifyRSA`, which takes `(data, signature, publicKeyPem,
/// algorithm)`. A list argument is the flat preorder the scene walk
/// builds, charged against the scene budgets, and its elements point
/// into the trampoline's own arena for the duration of the call
/// (Q432d's widened grammar: Q522's draw calls and Q523's pen, font and
/// transform calls take the three kinds).
struct FerroanPureArgs {
    const uint8_t *str[4];
    size_t str_len[4];
    int32_t str_count;
    int32_t ints[4];
    int32_t int_count;
    float floats[2];
    int32_t float_count;
    float vectors[1][3];
    int32_t vector_count;
    const FerroanSceneElement *lists[2];
    /// The flat slots each list argument's array holds.
    size_t list_slots[2];
    /// The top-level child count each list argument carries.
    size_t list_tops[2];
    int32_t list_count;
};

/// The status codes `ferroan_pure_call` returns, matching `PURE_*` in
/// executor.rs. A throw or an internal error carries its text in `err`. A
/// shout carries the `Script error: ` text `ShoutError` speaks and the call
/// answers the empty string, the script going on; a kill carries the .NET
/// message the pin's `TerminateWithError` stops the script with.
enum : int32_t {
    FERROAN_PURE_OK_INT = 0,
    FERROAN_PURE_OK_STR = 1,
    FERROAN_PURE_THROW = 2,
    FERROAN_PURE_INTERNAL = 3,
    FERROAN_PURE_SHOUT = 4,
    FERROAN_PURE_KILL = 5,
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
/// A Ferroan bound the shim refused from inside a running script (Q345). The Rust side maps
/// the id onto its own ferroan-diag constant, so the catalog stays the one source of the ids,
/// and drops an id it does not know rather than report the crossing under another row's name.
/// Both strings are NUL terminated and live for the duration of the call.
void ferroan_limit_refuse(const char *id, unsigned long long configured,
                          unsigned long long observed, const char *route);
/// Q349's codec sleep channel. `ferroan_codec_sleep_take` answers the
/// milliseconds the last `iwStringCodec` call wrote, or -1 for none, and clears
/// the channel; `ferroan_codec_sleep_clear` only clears it, so a call the
/// generated arm refuses on its argument count cannot leave the previous call's
/// number behind. Both run on the script thread inside a run and neither keeps
/// anything. See `bindings/string_codec.cpp`.
int32_t ferroan_codec_sleep_take(void);
void ferroan_codec_sleep_clear(void);
}

// ---------------------------------------------------------------------------
// The four regex calls of P4.F1.13 (Q347): `osMatchString`,
// `osRegexIsMatch`, `osReplaceString` and `iwMatchString`. The bodies are
// Rust, in crates/ferroan-scripting/src/functions/regex.rs, and the C entry
// the trampolines below call is in crates/ferroan-scripting/src/executor.rs.
// The ids, the status codes and the shout kinds match the constants in that
// file. The gate line each `os*` body opens with is checked on the Rust side,
// against the gate and the session's facts the script thread holds; a denial
// comes back as FERROAN_REGEX_KILL with the pin's text in `err`.
// ---------------------------------------------------------------------------

/// One `osMatchString` list element, mirroring `FerroanRegexElement` in
/// executor.rs. A string element's bytes live in the block's strings arena.
struct FerroanRegexElement {
    int32_t tag;
    int32_t int_value;
    const uint8_t *str;
    size_t str_len;
};

/// The list block a `ferroan_regex_call` returns, mirroring `FerroanRegexList`
/// in executor.rs: the elements pointing into one strings arena, with both
/// vectors' counts and capacities so the block can be freed once the table is
/// pushed.
struct FerroanRegexList {
    const FerroanRegexElement *elements;
    size_t element_count;
    size_t element_cap;
    const uint8_t *strings;
    size_t strings_len;
    size_t strings_cap;
};

/// The element tags, matching `REGEX_LIST_*` in executor.rs.
enum : int32_t {
    FERROAN_REGEX_LIST_STR = 0,
    FERROAN_REGEX_LIST_INT = 1,
};

/// The function ids, matching `REGEX_*` in executor.rs.
enum : int32_t {
    FERROAN_REGEX_OS_MATCH_STRING = 0,
    FERROAN_REGEX_OS_REGEX_IS_MATCH = 1,
    FERROAN_REGEX_OS_REPLACE_STRING = 2,
    FERROAN_REGEX_IW_MATCH_STRING = 3,
};

/// The status codes `ferroan_regex_call` returns, matching `REGEX_*` in
/// executor.rs. A kill or an internal error carries its text in `err`.
enum : int32_t {
    FERROAN_REGEX_OK_INT = 0,
    FERROAN_REGEX_OK_STR = 1,
    FERROAN_REGEX_OK_LIST = 2,
    FERROAN_REGEX_KILL = 3,
    FERROAN_REGEX_INTERNAL = 4,
};

/// The shout kinds, matching `REGEX_SHOUT_*` in executor.rs: the pin raises
/// the shout inside the call, before the value exists, so the shim speaks it
/// first and pushes the result after.
enum : int32_t {
    FERROAN_REGEX_SHOUT_NONE = 0,
    FERROAN_REGEX_SHOUT_TIMEOUT = 1,
    FERROAN_REGEX_SHOUT_INVALID = 2,
};

extern "C" {
/// One regex call. The Rust side reads the argument block for the duration of
/// the call and writes at most one result, the shout kind, and — for a kill —
/// the text. A string result is a heap block the shim frees with
/// `ferroan_pure_free_string`, the same `Vec<u8>` layout the pure call's
/// block is; a list result is a block the shim reads, pushes and frees with
/// `ferroan_regex_list_free`.
int32_t ferroan_regex_call(int32_t func, const FerroanPureArgs *args, int32_t *int_result,
                           uint8_t **out, size_t *out_len, size_t *out_cap,
                           FerroanRegexList **list, int32_t *shout, char *err, size_t err_cap);
/// Frees a list block a call wrote. A null pointer does nothing.
void ferroan_regex_list_free(FerroanRegexList *list);
}

namespace Tailslide {
// The LSL compiler loads the symbol table itself with the embedded builtins
// file (LSLCompiler.cpp 2312-2318), and the first load wins
// (builtins.cc 258-274). Declared here because lslmini.hh is not on the
// shim's include path; the signature is the library's. It sits at file scope
// and not inside the anonymous namespace below: the definition the engine
// links against is `Tailslide::…`, and a declaration nested in an anonymous
// namespace mangles to a symbol the archive does not export.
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

// Defined with the region start's permission grant (P4.13d, Q250): the three
// calls the start environment answers from the session's grant, installed
// with the rest of the start bindings.
void register_start_perms(lua_State *L, const char *table);

// Defined with the F1.9 hash family. The same three run sites the say and
// integer-conversion bindings install at (Q336): the default-script run, the
// region start and the quanta sessions.
void populate_hashes(IEnvironment &, lua_State *);

} // namespace

// The process-wide limit reporter (ferroan_executor.h). Rust installs it
// before the first call that runs a script; the shim calls it on the thread
// that runs the script when a native bound inside the shim refuses. The
// atomic makes the store and the load defined even if the two ever overlap.
static std::atomic<FerroanLimitReport> g_limit_report{nullptr};

extern "C" void ferroan_executor_set_limit_report(FerroanLimitReport report) {
    g_limit_report.store(report);
}

namespace {

// Report one native bound refusal. A hit before the reporter is installed is
// not reported; every Rust wrapper installs it before its first shim call.
void report_native_limit(uint64_t configured, uint64_t observed) {
    FerroanLimitReport report = g_limit_report.load();
    if (report != nullptr) {
        report(configured, observed);
    }
}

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

// The context kind the deprecated XOR binding's sleep write checks
// (P4.F1.8, Q342). The base64 and URL family installs into every
// environment — the generated `register_pure` reaches `populate_say`,
// `populate_start` and `populate_print` — and the write goes through
// the run's record, so it checks this tag instead of trusting the
// installer: only a `Say` context takes it, and the region-start
// context (a `Start`) keeps the write out. The tag rides in the
// `HostRecord` base every host context inherits, and the write reaches
// it through one typed cast of the opaque context, the cast the hash
// family's shout path makes too.
enum class HostRecordKind : uint8_t { Say, Start };

// Where the pin's ShoutError (LSLSystemAPI.cs 658-662) goes in this
// environment: the default-script run captures the first chat as the run's
// say whatever its channel, a region session appends to the drive's outbox,
// and the quanta runner has no chat and drops the shout.
enum class ChatSink { None = 0, FirstSay = 1, Outbox = 2 };

// The part of every host record the hash family's shout path reads. Each
// record below inherits it as its first base, so the shout path reaches the
// sink through a `HostRecord *` cast of the opaque host context. The base
// also carries the two members of P4.F1.8 (Q342): the `kind` tag the
// deprecated XOR binding's sleep write checks, and `sleep_ms`, the
// milliseconds of the last `ScriptSleep` a pure function wrote during
// the run — `llXorBase64Strings` writes 300 before its body
// (LSLSystemAPI.cs 15864), and the pin's `ScriptSleep` replaces an
// earlier wake instead of adding to it (241-249), so the last write
// is the one. Wiring that sleep to the run queue is P4.23's table.
struct HostRecord {
    ChatSink chat_sink = ChatSink::None;
    HostRecordKind kind = HostRecordKind::Say;
    int32_t sleep_ms = 0;
    // Q630a: set by every host glue that writes an engine sleep — llSleep's
    // binding, the scene answer's pause, the format call's sleep write, and
    // the module trampolines' ScriptSleep writes. The region drive reads it
    // beside getSleep() to tell the script's own park from the engine's
    // slowness punishment: a sleep the host did not write is the engine's,
    // and the drive never reports or serves it as the script's.
    // Session-cumulative — the region session clears it where the sleep is
    // served or dropped, and begin_drive does not reset it.
    bool host_sleep = false;
};

// Q630a: the record mark of a sleep the host glue wrote for the script.
// Every glue that writes an engine sleep marks through this, beside its
// setSleep, so the drive's getSleep() reads tell the script's own park from
// the engine's slowness punishment — an unmarked sleep is the engine's, and
// the drive drops it, never reporting or serving it as the script's. The
// binding fragments under src/bindings/ are included into this translation
// unit, so they call this too.
void mark_host_sleep(Script *script) {
    if (script == nullptr) {
        return;
    }
    if (auto *record = static_cast<HostRecord *>(script->getHostContext())) {
        record->host_sleep = true;
    }
}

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

// The pure string functions hand an unpaired UTF-16 unit on to the next call
// as its three-byte UTF-8-style encoding (ED [A0-BF] [80-BF]), the way the
// pin's .NET string holds it. The strict-UTF-8 interfaces — the say and print
// records below, the hash family's digest inputs and the shout text
// (Q590) — must not carry it: each such encoding becomes U+FFFD, the
// byte .NET's UTF-8 encoder writes for a lone surrogate, so the recorded chat,
// print, digest and shout bytes match the pin's. A high surrogate immediately followed by a
// low one is the second departure and the seventh self-review round of 11
// December found it here too: the pin's VM holds an LSL string as a .NET
// string and concatenates with .NET's + (`Op_Concat`,
// Interpreter.Actions.cs 1747-1756), so the pair is one valid pair and the
// encoder writes its four bytes, while the engine hands the two units'
// three-byte encodings over. The pair is joined into those four bytes, the
// way `pin_data_bytes` in `functions/rsa.rs` joins it before hashing. The
// conversion never grows — three bytes to three for a lone unit, six to four
// for a joined pair — so the caps above are unchanged, and no recording of the
// sixty-one sets says a pair, so no recorded byte moves.
std::string strict_utf8_text(const char *text, size_t len) {
    std::string out;
    out.reserve(len);
    for (size_t i = 0; i < len; ++i) {
        auto b0 = static_cast<unsigned char>(text[i]);
        if (b0 == 0xED && i + 2 < len) {
            auto b1 = static_cast<unsigned char>(text[i + 1]);
            auto b2 = static_cast<unsigned char>(text[i + 2]);
            if (b1 >= 0xA0 && b1 <= 0xBF && b2 >= 0x80 && b2 <= 0xBF) {
                unsigned int unit = 0xD000u | ((b1 & 0x3Fu) << 6) | (b2 & 0x3Fu);
                if (unit < 0xDC00u && i + 5 < len) {
                    auto c1 = static_cast<unsigned char>(text[i + 3]);
                    auto c2 = static_cast<unsigned char>(text[i + 4]);
                    auto c3 = static_cast<unsigned char>(text[i + 5]);
                    if (c1 == 0xED && c2 >= 0xA0 && c2 <= 0xBF && c3 >= 0x80 && c3 <= 0xBF) {
                        unsigned int next = 0xD000u | ((c2 & 0x3Fu) << 6) | (c3 & 0x3Fu);
                        if (next >= 0xDC00u) {
                            unsigned int value =
                                0x10000u + (unit - 0xD800u) * 0x400u + (next - 0xDC00u);
                            out.push_back(static_cast<char>(0xF0 | ((value >> 18) & 0x07u)));
                            out.push_back(static_cast<char>(0x80 | ((value >> 12) & 0x3Fu)));
                            out.push_back(static_cast<char>(0x80 | ((value >> 6) & 0x3Fu)));
                            out.push_back(static_cast<char>(0x80 | (value & 0x3Fu)));
                            i += 5;
                            continue;
                        }
                    }
                }
                out.push_back('\xEF');
                out.push_back('\xBF');
                out.push_back('\xBD');
                i += 2;
                continue;
            }
        }
        out.push_back(text[i]);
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

// ── The list sort (P4.F2.4, Q357) ───────────────────────────────────────────
//
// llListSort, llSortListStrided and llListSortStrided on the ll and llcompat
// tables. The logic is Rust, in crates/ferroan-scripting/src/functions/list_sort.rs
// with .NET's introspective sort in functions/dotnet_sort.rs; the declarations
// and the trampolines below are the D123 boundary that marshals the Lua values,
// the same split the JSON functions of P4.F2.6 and P4.F2.7 use. The engine has
// no builtin of its own for any of the three: lll.cpp's own table names Fabs,
// Sin, GetListLength, DumpList2String, Log, Log10, Atan2, Acos, Asin, Tan, Cos,
// Pow, Floor, Ceil, Sqrt, Abs, ToLower, ToUpper and GetTime, and its
// compat-eligible table the list accessors, and no sort.
//
// The bodies follow Phlox's LSLSystemAPI.cs at the OpenSim-Tranquillity pin in
// REFERENCES.md (7dbaf74dd6d4c520d31875b7e37a31fade29323a): llListSort at
// 16159-16188, llSortListStrided at 16323-16362 and the llListSortStrided
// forward at 21554-21555. The C# sources are not copied.
//
// A list is read the way the engine's own list functions read one (lll.cpp):
// lua_objlen is the public form of the luaH_getn that GetListLength uses, and
// lua_rawgeti moves array elements without touching the rest of the table.
// luaSL_lsl_type names the element kind: an integer is read with lua_tointegerx
// (the LSL VM stores one as LUA_TINTEGER, llsl.cpp 202-233), a string with
// lua_tolstring, a float with lua_tonumberx narrowed to f32, a vector with
// luaL_checkvector and a rotation with luaSL_checkquaternion. A key reads as its
// cast text under the STRING tag, as the llList2Json boundary does: the pin's
// lists hold a key as a string (LSLSystemAPI.cs 16128-16129), so its comparator
// sees the text and not the engine's UUID object.
//
// A kind the pin's lists cannot hold — a null, a nested list, an error element —
// is FERROAN_LIST_OTHER, and the call is refused rather than handed a value the
// port cannot compare. Phlox would compare the element's own ToString(): both
// comparators read `a[0]?.ToString() ?? string.Empty` (LSLSystemAPI.cs
// 16175-16176) and `va?.ToString() ?? ""` (16355), so a null answers the empty
// string and anything else answers its own type's override. That is not
// GetLSLStringItem (LSLList.cs 437-464), the cast reader the llList2* family
// uses; the two part company on a float, which the cast writes at six fractional
// digits and ToString writes shortest-round-trip. No LSL script can build such
// an element, so the recording carries none and docs/found/Q357.md records the
// divergence rather than reproducing it.
//
// A raise unwinds with longjmp, which does not run a C++ destructor, so a
// vector or a deque still holding its buffers when one is raised leaks them.
// `sort_call` scopes its two and runs every raise this row's own code makes
// after the scope closes — the trailing `luaL_error`, and `push_list_block`,
// which raises on the index cap, on `luaL_checkstack` and on an allocation
// inside `lua_createtable` — so neither leaves a buffer behind. What that
// cannot cover is the marshalling itself: `marshal_sort_list` calls
// `luaL_checktype`, `luaL_checkstack` and the element readers, all of which can
// raise while the two are alive, and a raise there leaks whatever it had
// copied. Those need a stack exhaustion or an allocation failure. The complete
// fix is a protected call around the marshalling, so a Lua error returns instead
// of unwinding through C++ frames, and that is a change to every boundary in
// this file rather than to this one; docs/found/Q357.md records it.

/// The integer argument reader the pure-function entries below share, defined
/// with the other readers further down. Declared here because the sort
/// trampolines read their arguments before they marshal the list.
int32_t pure_int(lua_State *L, int idx);

/// The element kinds a list carries across the boundary, matching `LIST_*` in
/// executor.rs.
enum : int32_t {
    FERROAN_LIST_INT = 0,
    FERROAN_LIST_FLOAT = 1,
    FERROAN_LIST_STR = 2,
    FERROAN_LIST_VECTOR = 3,
    FERROAN_LIST_ROTATION = 4,
    FERROAN_LIST_OTHER = 5,
};

/// The statuses the sort entries return, matching `LIST_SORT_*` in executor.rs.
enum : int32_t {
    FERROAN_LIST_SORT_OK = 0,
    FERROAN_LIST_SORT_THROW = 1,
    FERROAN_LIST_SORT_INTERNAL = 2,
};

/// One element of an LSL list, mirroring `FerroanListElement` in executor.rs.
struct FerroanListElement {
    int32_t tag;
    int32_t int_value;
    float float_value;
    float components[4];
    const uint8_t *str;
    size_t str_len;
};

/// The list block a sort entry returns, mirroring `FerroanListBlock` in
/// executor.rs. The shim reads the elements, pushes them and frees the whole
/// block with `ferroan_list_block_free`.
struct FerroanListBlock {
    const FerroanListElement *elements;
    size_t element_count;
    size_t element_cap;
    const uint8_t *strings;
    size_t strings_len;
    size_t strings_cap;
};

extern "C" {
/// Whether a list's entry count is inside the port's bound
/// (`script.sort-items`), reporting the refusal in Rust when it is not. The
/// shim charges the length before it resizes its block.
///
/// The Rust side answers `c_int`, 0 or 1, and not `bool`: this declaration is
/// `int32_t` and the call below tests it with `!`, and a Rust `bool` across
/// `extern "C"` carries no guarantee about the upper bits of EAX — measured, the
/// `bool` form emits `setae %al` with nothing zeroing EAX first, so read as
/// `int32_t` it is non-zero either way and the gate would never refuse. The same
/// pairing `ferroan_json_entries_ok` uses.
int32_t ferroan_list_items_ok(uint64_t entries);
/// `llListSort`. The result block is a heap block the shim reads, pushes and
/// frees with `ferroan_list_block_free`. A refusal carries its text in `err`.
int32_t ferroan_list_sort(const FerroanListElement *src, size_t src_len, int32_t stride,
                          int32_t ascending, FerroanListBlock **out, char *err, size_t err_cap);
/// `llSortListStrided`, which `llListSortStrided` forwards to (21554-21555).
int32_t ferroan_list_sort_strided(const FerroanListElement *src, size_t src_len, int32_t stride,
                                  int32_t stride_index, int32_t ascending,
                                  FerroanListBlock **out, char *err, size_t err_cap);
/// Frees the block a sort entry wrote. A null pointer does nothing.
void ferroan_list_block_free(FerroanListBlock *block);
}

// Read one LSL list into the flat block the Rust call takes. Returns false when
// the entries bound refused it, in which case the refusal is already reported
// in Rust and `out` stays ignored.
bool marshal_sort_list(lua_State *L, int index, std::vector<FerroanListElement> &out,
                       std::deque<std::string> &texts) {
    out.clear();
    texts.clear();
    luaL_checktype(L, index, LUA_TTABLE);
    int len = lua_objlen(L, index);
    if (len <= 0) {
        return true;
    }
    // The charge bounds the resize before it happens: the block is one element
    // per entry and the port's bound is the count, so a length past it must not
    // reach the resize at all.
    if (!ferroan_list_items_ok(static_cast<uint64_t>(len))) {
        return false;
    }
    out.resize(static_cast<size_t>(len));
    luaL_checkstack(L, 4, "list sort");
    for (int i = 0; i < len; i++) {
        lua_rawgeti(L, index, i + 1);
        uint8_t type = luaSL_lsl_type(L, -1);
        FerroanListElement slot = {};
        switch (type) {
        case static_cast<uint8_t>(LSLIType::LST_INTEGER): {
            lua_Integer value = lua_tointegerx(L, -1, nullptr);
            slot.tag = FERROAN_LIST_INT;
            slot.int_value = static_cast<int32_t>(value);
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_FLOATINGPOINT): {
            // The VM stores an LSL float as one f32 widened to a lua_Number;
            // narrowing back is exact.
            double value = lua_tonumberx(L, -1, nullptr);
            slot.tag = FERROAN_LIST_FLOAT;
            slot.float_value = static_cast<float>(value);
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_STRING): {
            size_t str_len = 0;
            const char *str = lua_tolstring(L, -1, &str_len);
            slot.tag = FERROAN_LIST_STR;
            // The bytes belong to the Lua string the source table still holds,
            // so they are valid for the call; the pop below only drops this
            // stack reference to it.
            slot.str = reinterpret_cast<const uint8_t *>(str);
            slot.str_len = str_len;
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_KEY): {
            // The pin holds a key as its dashed text, so the comparator sees
            // that text; the engine holds the UUID object and its own cast
            // renders it (lsl_cast_list_elem, the call _list_accessor_helper in
            // lll.cpp 176-181 makes). The deque keeps the copy alive for the
            // call, as the llList2Json boundary's does.
            size_t str_len = 0;
            const char *str = cast_to_string(L, &str_len);
            if (str != nullptr) {
                texts.emplace_back(str, str_len);
                const std::string &kept = texts.back();
                slot.tag = FERROAN_LIST_STR;
                slot.str = reinterpret_cast<const uint8_t *>(kept.data());
                slot.str_len = kept.size();
            } else {
                // A failed cast answers nil and the engine's helper defaults it
                // to "" (lll.cpp 187-190), as this does.
                slot.tag = FERROAN_LIST_STR;
            }
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_VECTOR): {
            const float *vector = luaL_checkvector(L, -1);
            slot.tag = FERROAN_LIST_VECTOR;
            for (int k = 0; k < 3; k++) {
                slot.components[k] = vector[k];
            }
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_QUATERNION): {
            const float *quaternion = luaSL_checkquaternion(L, -1);
            slot.tag = FERROAN_LIST_ROTATION;
            for (int k = 0; k < 4; k++) {
                slot.components[k] = quaternion[k];
            }
            break;
        }
        default:
            // LST_NULL, LST_LIST, LST_ERROR, and any kind the switch cannot
            // name: the pin's lists hold an int, a float, a string, a Vector3
            // or a Quaternion, and no LSL script builds another, so the caller
            // refuses the call rather than compare a value it cannot render.
            slot.tag = FERROAN_LIST_OTHER;
            break;
        }
        lua_pop(L, 1);
        out[static_cast<size_t>(i)] = slot;
    }
    return true;
}

// Push the block the Rust call answered as an LSL list, the way llJson2List
// pushes one: an int the way the engine's own list builders push one
// (luaSL_pushnativeinteger, llsl.cpp 1374-1385), a float narrowed through
// luaSL_pushfloat, a string keeping its bytes, a vector through lua_pushvector
// and a rotation through luaSL_pushquaternion. The caller frees the block.
void push_list_block(lua_State *L, const FerroanListBlock *block) {
    int64_t count = static_cast<int64_t>(block->element_count);
    // One element per byte of the source at most, and the source is inside the
    // entries bound, so the count fits an int; the guard is here because
    // lua_rawseti takes one.
    if (count > INT32_MAX) {
        luaL_error(L, "%s", "list sort: the result is past the index cap");
    }
    luaL_checkstack(L, 3, "list sort result");
    lua_createtable(L, static_cast<int>(count), 0);
    for (int64_t i = 0; i < count; i++) {
        const FerroanListElement &element = block->elements[static_cast<size_t>(i)];
        switch (element.tag) {
        case FERROAN_LIST_INT:
            luaSL_pushnativeinteger(L, element.int_value);
            break;
        case FERROAN_LIST_FLOAT:
            luaSL_pushfloat(L, element.float_value);
            break;
        case FERROAN_LIST_VECTOR:
#if LUA_VECTOR_SIZE == 4
            lua_pushvector(L, element.components[0], element.components[1], element.components[2],
                           0.0f);
#else
            lua_pushvector(L, element.components[0], element.components[1], element.components[2]);
#endif
            break;
        case FERROAN_LIST_ROTATION:
            luaSL_pushquaternion(L, element.components[0], element.components[1],
                                 element.components[2], element.components[3]);
            break;
        default:
            lua_pushlstring(L,
                            element.str_len == 0 ? ""
                                                 : reinterpret_cast<const char *>(element.str),
                            element.str_len);
            break;
        }
        lua_rawseti(L, -2, static_cast<int32_t>(i + 1));
    }
}

// One sort call: read the list, run the Rust body, push the answer. `stride`,
// `stride_index` and `ascending` are read before the marshalling moves the
// stack, and `which` names the call in the errors. `strided` selects the
// four-argument entry.
int sort_call(lua_State *L, const char *which, int stride_index, bool strided) {
    int32_t stride = pure_int(L, 2);
    int32_t ascending = pure_int(L, strided ? 4 : 3);
    int32_t index = strided ? pure_int(L, 3) : 0;
    char err[512];
    err[0] = '\0';
    int32_t status = FERROAN_LIST_SORT_INTERNAL;
    // The block is declared out here so the push can run after the scope closes.
    // `push_list_block` raises three ways — the index cap, `luaL_checkstack`, an
    // allocation inside `lua_createtable` — and a raise longjmps past every C++
    // destructor, so it must not run while `values` and `texts` are alive. The
    // block itself is heap storage the Rust side owns and frees, not a
    // destructor, so declaring it out loses nothing.
    FerroanListBlock *block = nullptr;
    {
        std::vector<FerroanListElement> values;
        std::deque<std::string> texts;
        if (!marshal_sort_list(L, 1, values, texts)) {
            // The entries bound refused the list and reported it in Rust.
            std::snprintf(err, sizeof(err), "%s: the list is past the entry bound", which);
        } else {
            status = strided
                           ? ferroan_list_sort_strided(
                                 values.empty() ? nullptr : values.data(), values.size(), stride,
                                 index, ascending, &block, err, sizeof(err))
                           : ferroan_list_sort(values.empty() ? nullptr : values.data(),
                                               values.size(), stride, ascending, &block, err,
                                               sizeof(err));
            if (err[0] == '\0' && !(status == FERROAN_LIST_SORT_OK && block != nullptr)) {
                std::snprintf(err, sizeof(err), "%s failed", which);
            }
        }
        // The scope closes here, so the two containers are destroyed before
        // anything below raises past them.
    }
    if (status == FERROAN_LIST_SORT_OK && block != nullptr) {
        push_list_block(L, block);
        // A raise inside `push_list_block` skips this free, which is the one
        // buffer the scoping above cannot reach; the block is bounded by the
        // entry count the same bound charged, and the script has stopped.
        ferroan_list_block_free(block);
        return 1;
    }
    // Null does nothing, so the refused-at-the-bound path needs no guard.
    ferroan_list_block_free(block);
    luaL_error(L, "%s", err);
    return 0;
}

int ll_list_sort(lua_State *L) { return sort_call(L, "llListSort", 0, false); }

int ll_sort_list_strided(lua_State *L) { return sort_call(L, "llSortListStrided", 0, true); }

void register_list_sort(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        // The names the LSL compiler imports the builtin calls under: the "ll"
        // prefix chopped (LSLCompiler.cpp, the same rule builtins.txt 252 and
        // 281 record for llList2Json).
        lua_pushcfunction(L, ll_list_sort, "ListSort");
        lua_rawsetfield(L, -2, "ListSort");
        lua_pushcfunction(L, ll_sort_list_strided, "SortListStrided");
        lua_rawsetfield(L, -2, "SortListStrided");
        // llListSortStrided is llSortListStrided under the SL name
        // (LSLSystemAPI.cs 21554-21555), one body at the pin, so both keys
        // reach the same trampoline.
        lua_pushcfunction(L, ll_sort_list_strided, "ListSortStrided");
        lua_rawsetfield(L, -2, "ListSortStrided");
    }
    lua_pop(L, 1);
}

// The list sort of P4.F2.4 (Q357) on both builtin tables. Every environment
// that runs a user script installs them from `populate_say`, so a function
// resolves the same way in the default-script run, in the scheduled and quanta
// runs and in the region start.
void populate_list_sort(lua_State *L) {
    register_list_sort(L, "ll");
    register_list_sort(L, "llcompat");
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

// SlConst.DEBUG_CHANNEL, where Phlox's ShoutError speaks (LSLSystemAPI.cs
// 658-662) and the pin's kill shout lands.
constexpr int32_t kDebugChannel = 2147483647;

// SlConst.PERMISSION_TAKE_CONTROLS, the bit the pin's llTakeControls mask
// check names (SlConst.cs 218; the check is LSLSystemAPI.cs 3420-3429).
constexpr int32_t kTakeControlsBit = 4;

// The zero key's canonical text, `UUID.Zero.ToString()` (UUID.cs 1191): what
// the pin's item holds as `PermsGranter` before any grant (XMRInstCtor.cs
// 814-815) and what a document whose gates reject the grant keeps. The
// engine's key push renders it back to the same 36 characters, which is the
// text the restored scripts say (P4.13d's recording).
constexpr const char kZeroKeyText[] = "00000000-0000-0000-0000-000000000000";

// Speaks `text` on DEBUG_CHANNEL through this environment's own `ll.Say`,
// the way Phlox's `ShoutError` does and the way `ossl_unported`'s "Command
// not implemented" shout does: the say lands where a script's say lands, and
// an environment without an `ll.Say` (the quanta print record) drops it.
// `text` is NUL-terminated. The stack is left as it was found.
void say_on_debug_channel(lua_State *L, const char *text) {
    lua_getglobal(L, "ll");
    if (lua_istable(L, -1)) {
        lua_rawgetfield(L, -1, "Say");
        if (lua_isfunction(L, -1)) {
            luaSL_pushnativeinteger(L, kDebugChannel);
            lua_pushlstring(L, text, std::strlen(text));
            lua_call(L, 2, 0);
        } else {
            lua_pop(L, 1);
        }
    }
    lua_pop(L, 1);
}

// The `osAES` kill marker (Q353): the pin's `TerminateWithError` stops the
// script with the .NET exception message its uncapped decryptor or its strict
// plaintext encoder left (`PhloxExecutionScheduler.cs` 3452-3476, the bare
// `e.Message`), the same kill the gate denial and `ll_modpow` take.
// `t_host_kill` is that message while a kill is the fault on this thread and
// empty otherwise: the pure-invoke kill path below sets it, `drive_region_start`
// clears it at the start of every drive, and `handler_killed` reads it back
// off the fault so the region pair reports the kill code (3). It is declared
// here because `pure_invoke` sets it, ahead of `handler_killed`'s definition.
thread_local std::string t_host_kill;

// The arena registry's drain, defined with the scene section below (D181's
// guard, settled by Q505): a pure call that carries a list argument (Q432d)
// holds its walk's arena registered while this runs, and every raise below
// longjmps across it, so each raise the shim controls drains the registry
// first. On the pure path that is now every entry check — the list reader's
// two, this row's earlier fix, and the float and vector readers' two, which
// the branch's first-pass review found bare. On the scene path the list
// reader's two drain and the other four readers' entry checks (float,
// vector, rotation, key) still raise bare; that gap is main's, recorded in
// docs/found/Q432d.md for a main-side row rather than widened here. An
// engine reader's own raise — `luaL_checkvector`, `luaSL_checkquaternion`,
// the walk's element checks — cannot be drained before it at all, because
// the drain would run on a call that usually succeeds and free the arenas an
// earlier argument built while this block's list slot still points into
// them; `scene_list_refuse`'s note names that exception.
void scene_arena_drain();

// Calls one Rust entry and pushes the result. A throw, an internal error, a
// shout or a kill each leave their own way: a throw or an internal error
// raises a Lua error, which stops the script the way the pin's kill stops
// it; a shout speaks its text and answers the empty string with the script
// going on; a kill marks the fault as the pin's TerminateWithError stop. The
// string block is freed after the push copied its bytes - on the push's
// success and on the VM's refusal of it both - so the Lua string owns its
// own copy and nothing Rust-owned outlives the call; a block is never even
// allocated before the protected call is in place. Every raise below also
// drains the arena registry when the call carries a list argument: the
// trampoline's arena is registered until this returns, and the raise's
// longjmp crosses it (the registry's notes in the scene section).
int pure_invoke(lua_State *L, int32_t func, const FerroanPureArgs &args) {
    // A call that carries a list argument holds its trampoline's arenas in
    // the registry; every raise below drains them before the longjmp.
    const auto drain_arenas = [&args]() {
        if (args.list_count > 0) {
            scene_arena_drain();
        }
    };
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
        drain_arenas();
        luaL_error(L, "%s", msg[0] != '\0' ? msg : "pure result push failed");
        return 0;
    }
    if (status == FERROAN_PURE_SHOUT) {
        // The pin's `ShoutError` speaks the text on DEBUG_CHANNEL and the API
        // answers the empty string, the script going on (LSLSystemAPI.cs
        // 658-662, 11888-11889). `err` already carries the `Script error: `
        // text. There is no Rust-owned block here, so the say and the empty
        // push run unguarded, as `ossl_unported`'s shout does; at the
        // script's absolute memory ceiling the say's own `ll.Say` call can
        // refuse and stop the script instead of the empty answer, which is
        // what that shout does there too.
        lua_settop(L, top);
        say_on_debug_channel(L, err);
        lua_pushlstring(L, "", 0);
        return 1;
    }
    if (status == FERROAN_PURE_KILL) {
        // The pin's `TerminateWithError` stops the script with the .NET
        // message in `err` (`PhloxExecutionScheduler.cs` 3452-3476). Mark the
        // fault first so the engine keeps it, as `ll_modpow` and the gate
        // denial do, record it as this thread's kill so `handler_killed`
        // reports the kill code (3), then unwind with the same text.
        Script *script = Script::fromLuaState(L);
        if (script != nullptr) {
            script->setFault(Luau::Executor::FaultKind::Unknown, err);
        }
        t_host_kill.assign(err);
        drain_arenas();
        luaL_error(L, "%s", err);
        return 0;
    }
    drain_arenas();
    luaL_error(L, "%s", err[0] != '\0' ? err : "pure function failed");
    return 0;
}

void pure_set(lua_State *L, const char *name, int (*fn)(lua_State *)) {
    lua_pushcfunction(L, fn, name);
    lua_rawsetfield(L, -2, name);
}

// ---------------------------------------------------------------------------
// The scene-call bindings of Q432c. The frame thread answers them (D39: it
// owns the scene state): the trampoline marshals the arguments into the
// block below, `scene_invoke` calls the Rust entry, and the Rust side hands
// the call to the bridge the region frame installed on this thread and
// blocks for the answer. The structs mirror the `FerroanScene*` structs in
// executor.rs field for field, the statuses match the `SCENE_*` constants
// there, and the charging, the codec and the bounds are `crate::scene`'s.
// The status codes and the element kinds stay hand-written: they are the
// call contract, and no binding adds one.
// ---------------------------------------------------------------------------

// `FerroanSceneElement` itself is defined above the pure section: the pure
// block's list slots point at the same elements (Q432d), and the pure block
// sits outside this anonymous namespace.

/// The list block a scene answer carries, mirroring `FerroanSceneList` in
/// executor.rs. The shim reads the elements, pushes them and frees the whole
/// block with `ferroan_scene_free_result`.
struct FerroanSceneList {
    const FerroanSceneElement *elements;
    size_t element_count;
    size_t element_cap;
    const uint8_t *strings;
    size_t strings_len;
    size_t strings_cap;
    size_t top_count;
};

/// The argument block, mirroring `FerroanSceneArgs` in executor.rs. The
/// caps are the marker grammar's, and the readers below refuse a slot past
/// them: the block is the trampoline's own, and a marker that named more
/// arguments than the block holds could not be marshalled into it.
struct FerroanSceneArgs {
    const uint8_t *text[4];
    size_t text_len[4];
    int32_t text_count;
    int32_t ints[5];
    int32_t int_count;
    float floats[3];
    int32_t float_count;
    float vectors[2][3];
    int32_t vector_count;
    float rotations[2][4];
    int32_t rotation_count;
    const FerroanSceneElement *lists[2];
    /// The flat slots each list argument's array holds.
    size_t list_slots[2];
    /// The top-level child count each list argument carries.
    size_t list_tops[2];
    int32_t list_count;
};

/// The result slot `ferroan_scene_call` writes, mirroring
/// `FerroanSceneResult` in executor.rs. Zero-filled here; the status the
/// call returns says which fields carry the answer.
struct FerroanSceneResult {
    int32_t integer;
    float number;
    float vector[3];
    float quaternion[4];
    uint8_t *text;
    size_t text_len;
    size_t text_cap;
    FerroanSceneList *list;
    /// The milliseconds a value answer leaves the script asleep (Q375); 0
    /// leaves it alone.
    int32_t sleep_ms;
    /// The shout a value answer runs inside the call (Q375), cut and prefixed
    /// as the pin's `ShoutError` cuts and prefixes it; null when the answer
    /// carries none. `ferroan_scene_free_result` frees it after the shim
    /// spoke it, the way the text block rides.
    uint8_t *shout;
    size_t shout_len;
    size_t shout_cap;
};

/// The status codes `ferroan_scene_call` returns, matching `SCENE_*` in
/// executor.rs. A throw, an internal error or a kill carries its text in
/// `err`; a kill is the pin's throw the OSSL gate raises, and the shim stops
/// the script with its text the way the format kill does.
enum : int32_t {
    FERROAN_SCENE_VOID = 0,
    FERROAN_SCENE_INT = 1,
    FERROAN_SCENE_FLOAT = 2,
    FERROAN_SCENE_VECTOR = 3,
    FERROAN_SCENE_ROTATION = 4,
    FERROAN_SCENE_TEXT = 5,
    FERROAN_SCENE_KEY = 6,
    FERROAN_SCENE_LIST = 7,
    FERROAN_SCENE_THROW = 8,
    FERROAN_SCENE_INTERNAL = 9,
    FERROAN_SCENE_KILL = 10,
};

/// The list element kinds: the engine's own `LSLIType` numbers (llsl.h
/// 8-18), matching `SCENE_KIND_*` in executor.rs.
enum : int32_t {
    FERROAN_SCENE_KIND_NULL = 0,
    FERROAN_SCENE_KIND_INTEGER = 1,
    FERROAN_SCENE_KIND_FLOATINGPOINT = 2,
    FERROAN_SCENE_KIND_STRING = 3,
    FERROAN_SCENE_KIND_KEY = 4,
    FERROAN_SCENE_KIND_VECTOR = 5,
    FERROAN_SCENE_KIND_QUATERNION = 6,
    FERROAN_SCENE_KIND_LIST = 7,
};

/// The bytes one key argument may carry, matching
/// `crate::scene::SCENE_KEY_BYTES` (docs/LIMITS.md,
/// `script.scene-key-bytes`). The pin's keys are UUID text; the cap is the
/// same shape the host keys ride under (`script.perms-key`).
constexpr size_t FERROAN_SCENE_KEY_BYTES = 64;

extern "C" {
/// One scene-call function call. The Rust side reads the argument block for
/// the duration of the call and writes the answer to the result slot; every
/// heap block it writes is the shim's to free with `ferroan_scene_free_result`
/// after the push copied its bytes. `used_memory` is the calling script's
/// `Script::getUsedMemory` sampled by `scene_invoke` at the call (Q772), the
/// figure the pin's `ScriptTotal` reads live from `MemInfo.MemoryUsed` behind
/// the four object-detail accounting codes; the Rust side publishes it for the
/// session before it answers, and a state with no script samples zero.
int32_t ferroan_scene_call(int32_t func, const FerroanSceneArgs *args,
                           int32_t used_memory, FerroanSceneResult *result, char *err, size_t err_cap);
/// The list arenas this thread's registry holds: the calls' in-flight arenas
/// plus any the engine's own raises left for a later entry's clear. A test
/// reads it back to its baseline to prove a refused or raised call freed what
/// its walk built (docs/LIMITS.md, `script.scene-list-bytes`).
size_t ferroan_scene_arenas_in_flight();
/// Frees the blocks a call wrote: a text block, the boxed list, or neither.
/// A null slot does nothing.
void ferroan_scene_free_result(FerroanSceneResult *result);
/// The scene list charging (docs/LIMITS.md, `script.scene-list-bytes`,
/// `script.scene-list-depth`): 1 when the charges are inside the budget, 0
/// for a refusal the function reported on the id that tripped. `entries`
/// and `text` are the walk's running charges and `depth` the nesting it is
/// entering.
int32_t ferroan_scene_charge(uint64_t entries, uint64_t text, uint64_t depth);
/// Reports a key past `FERROAN_SCENE_KEY_BYTES` (docs/LIMITS.md,
/// `script.scene-key-bytes`) before the reader raises.
void ferroan_scene_key_refuse(uint64_t observed);
}

// ── The scene argument readers (Q432c) ────────────────────────────────────

// Renders 16 compressed key bytes as the engine's canonical UUID text:
// lowercase 8-4-4-4-12 hex digits, 36 characters plus the NUL — the same
// snprintf the engine's own `uuid_bytes_to_str` (llsl.cpp) writes, which is
// static there and not exported. The caller's buffer is 37 bytes and the
// format always writes 36 characters, so the NUL always fits.
void render_uuid_text(const char *uuid, char *out) {
    std::snprintf(
        out, 37,
        "%02x%02x%02x%02x-%02x%02x-%02x%02x-%02x%02x-%02x%02x%02x%02x%02x%02x",
        static_cast<uint8_t>(uuid[0]), static_cast<uint8_t>(uuid[1]),
        static_cast<uint8_t>(uuid[2]), static_cast<uint8_t>(uuid[3]),
        static_cast<uint8_t>(uuid[4]), static_cast<uint8_t>(uuid[5]),
        static_cast<uint8_t>(uuid[6]), static_cast<uint8_t>(uuid[7]),
        static_cast<uint8_t>(uuid[8]), static_cast<uint8_t>(uuid[9]),
        static_cast<uint8_t>(uuid[10]), static_cast<uint8_t>(uuid[11]),
        static_cast<uint8_t>(uuid[12]), static_cast<uint8_t>(uuid[13]),
        static_cast<uint8_t>(uuid[14]), static_cast<uint8_t>(uuid[15]));
}

// Q452's canonicalisation mirror, for the one text the trampoline has to
// spell from the frame's answer: `llRemoteLoadScriptPin`'s not-found shout
// carries the pin's `destId.ToString()` — the dashed lowercase form — of
// the target the pin parsed, and a target the script wrote in the compact
// 32-hex spelling parses there too (UUID.TryParse accepts it, as
// docs/found/Q33c.md and Q33e.md measured). The acceptance is the one
// `omv_uuid` (crates/ferroan-scene/src/objects.rs) models: ASCII spaces
// trimmed from both ends, then a 32-digit hex simple form or the 8-4-4-4-12
// dashed form, hex digits either case — and the rendering is
// `render_uuid_text`'s, byte for byte. The frame answers the not-found code
// only after its own parse of the same text succeeded, so this mirror and
// the frame agree on every input that reaches it; a disagreement is a bug
// in the mirror, and the trampoline answers the raw text rather than kill
// the script over one. The caller's buffer is 37 bytes; the rendering
// always writes 36 characters plus the NUL, so it always fits.
bool canonical_uuid_text(const char *text, size_t len, char *out) {
    while (len > 0 && text[0] == ' ') {
        text += 1;
        len -= 1;
    }
    while (len > 0 && text[len - 1] == ' ') {
        len -= 1;
    }
    // The 32 hex digits' positions in the trimmed text: the simple form's
    // own indices, or the dashed form's with the four hyphens skipped.
    size_t positions[32];
    if (len == 32) {
        for (size_t i = 0; i < 32; i++) {
            positions[i] = i;
        }
    } else if (len == 36) {
        static const int kDashAt[4] = {8, 13, 18, 23};
        for (int d = 0; d < 4; d++) {
            if (text[kDashAt[d]] != '-') {
                return false;
            }
        }
        size_t hex = 0;
        for (size_t i = 0; i < 36; i++) {
            if (i == 8 || i == 13 || i == 18 || i == 23) {
                continue;
            }
            positions[hex] = i;
            hex += 1;
        }
    } else {
        return false;
    }
    uint8_t nibbles[32];
    for (size_t i = 0; i < 32; i++) {
        const unsigned char c = static_cast<unsigned char>(text[positions[i]]);
        int digit;
        if (c >= '0' && c <= '9') {
            digit = c - '0';
        } else if (c >= 'a' && c <= 'f') {
            digit = c - 'a' + 10;
        } else if (c >= 'A' && c <= 'F') {
            digit = c - 'A' + 10;
        } else {
            return false;
        }
        nibbles[i] = static_cast<uint8_t>(digit);
    }
    char bytes[16];
    for (size_t i = 0; i < 16; i++) {
        bytes[i] = static_cast<char>((nibbles[2 * i] << 4) | nibbles[2 * i + 1]);
    }
    render_uuid_text(bytes, out);
    return true;
}

// The text and integer readers are the pure path's own (`pure_string`,
// `pure_int`): the same chunk cap and the same refusal shape. The key
// reader answers the key argument's text, in the form the pin's boundary
// carries: a string or an LSL-mode key holds the script's own text and
// `luaSL_checkuuid` answers it as it is — the length is the
// NUL-terminated text's own — but a key built from parsed UUID text holds
// the engine's 16 compact bytes, which is what the engine's own key tests
// read back (llsl.cpp's lsl_is_key_truthy memcmp's them against the null
// UUID). The compact form's text is the hyphenated 36 characters the
// engine's key-to-string cast writes from those bytes (`uuid_bytes_to_str`
// under llsl.cpp 480-499: lowercase hex, hyphens at 8, 13, 18 and 23),
// and no engine storage holds it, so the reader formats it into the
// caller's buffer — the trampoline's own, alive while the call runs — and
// answers that. A text past the cap is refused on its limit id before it
// raises; the compact form is always the 36 characters, inside the cap's
// own size.
//
// A text argument is written by the trampoline itself (`args.text[slot]`),
// as `llSetLinkRenderMaterial` does, and two rows carry a key argument.
// Q443's remote-data trampolines take the reader above: each passes its own
// buffer, writes the block's text slot from the text and the length it
// answers, and keeps that buffer alive through the call. Q496's
// object-details row takes the second reader below, after
// `render_uuid_text`: the same text and the same cap, but it fills the
// block's text slot itself from the call's arena, because those bindings
// carry a key and a list together and count their slots per kind. Its
// compact arm renders through `render_uuid_text`, the list walk's own
// renderer, so a key means the same text inside a list and beside it; the
// two spellings of the format are the engine's own, byte for byte.
const uint8_t *scene_key(lua_State *L, int idx, size_t *len, char *buf, size_t cap) {
    bool compressed = false;
    const char *text = luaSL_checkuuid(L, idx, &compressed);
    if (compressed) {
        if (cap < 37) {
            luaL_error(L, "scene function: the key text buffer is under the cap");
        }
        // The engine's own format (llsl.cpp's uuid_bytes_to_str), byte for
        // byte, so the text the boundary carries is the text `(string)key`
        // gives the script.
        std::snprintf(buf, cap,
                      "%02x%02x%02x%02x-%02x%02x-%02x%02x-%02x%02x-%02x%02x%02x%02x%02x%02x",
                      static_cast<unsigned char>(text[0]), static_cast<unsigned char>(text[1]),
                      static_cast<unsigned char>(text[2]), static_cast<unsigned char>(text[3]),
                      static_cast<unsigned char>(text[4]), static_cast<unsigned char>(text[5]),
                      static_cast<unsigned char>(text[6]), static_cast<unsigned char>(text[7]),
                      static_cast<unsigned char>(text[8]), static_cast<unsigned char>(text[9]),
                      static_cast<unsigned char>(text[10]), static_cast<unsigned char>(text[11]),
                      static_cast<unsigned char>(text[12]), static_cast<unsigned char>(text[13]),
                      static_cast<unsigned char>(text[14]), static_cast<unsigned char>(text[15]));
        *len = 36;
        return reinterpret_cast<const uint8_t *>(buf);
    }
    size_t text_len = std::strlen(text);
    if (text_len > FERROAN_SCENE_KEY_BYTES) {
        ferroan_scene_key_refuse(text_len);
        luaL_error(L, "scene function: argument %d is not a usable key", idx);
    }
    *len = text_len;
    return reinterpret_cast<const uint8_t *>(text);
}

// The engine's double narrowed to the float the argument block holds. The
// pin narrows the same value through `Convert.ToSingle`, the fall-through arm
// of both of its `ConvToFloat`s — `InWorldz.Phlox/Glue/SyscallShim.cs` 66-73
// and `InWorldz.Phlox/VM/Interpreter.Actions.cs` 51-58, the two a builtin's
// declared `float` parameter reaches — and that conversion answers an
// infinity for a value outside the float range instead of refusing it:
// measured on .NET 10.0.15, `Convert.ToSingle(1e300)` is `Infinity` while
// `Convert.ToInt32(1e300)` throws `OverflowException`, which is the
// asymmetry that makes `check_int`'s finite refusal below pin-faithful and a
// refusal here not. The C++ cast of the same double is undefined
// (`[conv.float]`), and undefined lets an optimiser assume the value is
// inside the range — an `std::isinf` on the result could fold away — so the
// two edges are taken here by hand and the cast only ever sees a value the
// destination holds. Every other double narrows through the cast unchanged,
// subnormals and rounding included, so the answer is the one the cast gives
// on every target the CI builds (x86-64 `cvtsd2ss`, ARM64 `fcvt`, MSVC x64)
// and the one the pin crosses. Both of the bridge's number readers use it:
// `scene_float` and its pure twin `pure_float`.
float narrow_to_float(double value) {
    constexpr double kFloatMax = static_cast<double>(std::numeric_limits<float>::max());
    if (value > kFloatMax) {
        return std::numeric_limits<float>::infinity();
    }
    if (value < -kFloatMax) {
        return -std::numeric_limits<float>::infinity();
    }
    return static_cast<float>(value);
}

float scene_float(lua_State *L, int idx) {
    int is_number = 0;
    double value = lua_tonumberx(L, idx, &is_number);
    if (is_number == 0) {
        luaL_error(L, "scene function: argument %d is not a number", idx);
    }
    return narrow_to_float(value);
}

// The vector and rotation readers take the engine's own type checks
// (`luaL_checkvector`, `luaSL_checkquaternion` — the same two the JSON
// marshalling reads list elements with) and fill the block's slot. The slot
// is the trampoline's own: the markers cap the kinds at the block's arrays,
// and the guard below is the shape's defense.
void scene_vector(lua_State *L, int idx, FerroanSceneArgs &args, int slot) {
    if (slot < 0 || slot >= 2) {
        luaL_error(L, "scene function: vector slot %d is past the block", slot);
    }
    const float *vector = luaL_checkvector(L, idx);
    args.vectors[slot][0] = vector[0];
    args.vectors[slot][1] = vector[1];
    args.vectors[slot][2] = vector[2];
    args.vector_count = slot + 1;
}

void scene_rotation(lua_State *L, int idx, FerroanSceneArgs &args, int slot) {
    if (slot < 0 || slot >= 2) {
        luaL_error(L, "scene function: rotation slot %d is past the block", slot);
    }
    const float *quaternion = luaSL_checkquaternion(L, idx);
    for (int k = 0; k < 4; k++) {
        args.rotations[slot][k] = quaternion[k];
    }
    args.rotation_count = slot + 1;
}

// The text and integer fillers (Q535): the two argument kinds five of the
// inventory-name getters of P4.G19.1 carry; the sixth's key argument crosses
// through the `scene_key` reader Q496's arena shape below provides. Q432c
// shipped the block, the Rust decode and the vector, rotation and list
// fillers, and named the text and integer readers as the pure path's own in
// the section header above; the two bindings that row shipped (`llGetScale`,
// which takes nothing, and `llSetScale`, a vector) carried none of the two,
// and `scene_rotation` and `scene_list` still have no caller, so the fill
// waited for the first row that needs one. A text and a key share the block's
// text slots — a key crosses as its text, bounded by
// `script.scene-key-bytes` in the key readers — so both write the same two
// arrays and the same count, and the marker's `args` is what says which of
// the two a call passes.
//
// The slot guards are the block's own shape as `scene_vector` and
// `scene_rotation` carry it: the markers cap the kinds at the arrays, and the
// guard is the shape's defense. The readers' refusals raise in their own
// words — the pure path's for a text and an integer — and stop the script,
// as every reader here does.
void scene_text(lua_State *L, int idx, FerroanSceneArgs &args, int slot) {
    if (slot < 0 || slot >= 4) {
        luaL_error(L, "scene function: text slot %d is past the block", slot);
    }
    size_t len = 0;
    args.text[slot] = pure_string(L, idx, &len);
    args.text_len[slot] = len;
    args.text_count = slot + 1;
}

void scene_int(lua_State *L, int idx, FerroanSceneArgs &args, int slot) {
    if (slot < 0 || slot >= 4) {
        luaL_error(L, "scene function: integer slot %d is past the block", slot);
    }
    args.ints[slot] = pure_int(L, idx);
    args.int_count = slot + 1;
}

// The list reader walks the Lua list into the flat preorder the codec
// carries: every element is charged its block against the budget before it
// is read and each text element its bytes, so a refusal fires at the site
// that would cross (docs/LIMITS.md, `script.scene-list-bytes`), and the
// nesting is charged at the entry, so an empty nested list is charged at
// its own depth too (`script.scene-list-depth`). A nested list's element is
// a placeholder until its children's span is known; the children are the
// slots that follow it, and the array is index-addressed, so the growth the
// recursion causes cannot move an element under it. An uncompressed element
// text stays the VM's for the call, as the JSON marshalling's does; a
// compressed key's rendered UUID text is the arena's own (the LST_KEY arm
// below).
//
// The arena belongs to the trampoline and to its argument only: a second
// argument's walk would move the first's array if they shared one, and the
// block points into it.

// ── The per-call arena registry (D181's Notes, settled by Q505) ──────────
//
// The list argument's walk arena is the trampoline's own, and a longjmp
// crosses it without running its destructor. D181 named the two surfaces
// that cross a live arena — a later argument's refusal, and the raises
// inside `scene_invoke` after a successful walk — and the guard that closes
// them: a per-call arena registry drained before every raise and cleared at
// the call's entry. Q505 is the first row whose bindings carry a list, so
// this is where the discipline lands.
//
// Every arena is heap-owned and registered here, which is what makes the
// guard safe on both sides:
//
// - the raises this file controls — `scene_list_refuse`, the two list
//   readers' own entry checks (`scene_list`'s and `pure_list`'s slot and
//   type refusals, whose drains the second review round added: a reader
//   raise after an earlier argument's walk stranded that arena for the next
//   list call's entry, and the readers' checks are raises the shim
//   controls), `scene_invoke`'s push-refusal re-raise and its throw/internal
//   raise, and `pure_invoke`'s three raises for a call that carries a list
//   argument (Q432d widened the pure grammar to the list kind, and the
//   guard covers the pure path's half) — drain the registry before raising,
//   freeing every registered arena's buffer. A later argument's refusal
//   therefore frees an earlier argument's built arena too (D181's first
//   surface).
// - the raises the shim cannot intercept — an engine reader's raise
//   mid-walk, the VM's refusal of the closure push — leave the arena
//   registered and alive. A heap arena outlives its dead frame, so the next
//   list call's entry drain frees it safely, and the clear is what keeps a
//   dead entry from being freed twice (D181's note on the clear). The entry
//   drain is the trampoline's first act, before its first `scene_arena_new`:
//   a trampoline carrying two list arguments registers two arenas and
//   neither frees the other, because the drain runs once, at the entry, and
//   `scene_arena_new` only registers.
//
// The registry is thread-local: the script thread is the only thread that
// drives scripts (D6), and one call is in flight per script thread (D181),
// so the registry holds one call's arenas at a time.
//
// The arena carries the walk's elements and the rendered texts the walk and
// the key reader store for them: a compressed key's canonical UUID text,
// whose pointer an element or the block's text slot carries and the Rust side
// reads during `scene_invoke`, so it must outlive the walk. Each rendered
// text is its own `std::string` — the shape the pure path's `rendered` list
// already uses — and the deque keeps every stored text's element address
// stable across later stores; a vector of strings would move them on
// reallocation. The Rust side reads each text as one run of `text_len` bytes
// from its pointer, and a run stays within one allocated object only when the
// text owns its buffer: `std::deque` does not promise its bytes are
// contiguous across its chunks — MSVC's chunk for `uint8_t` is 16 bytes, so
// a flat byte deque there splits every 36-character render across three
// allocations, and libstdc++'s 512-byte nodes split whichever render crosses
// a boundary (measured: one of seventeen renders on a Linux host) — while a
// string's own buffer holds its `size()` characters on every standard
// library.
struct SceneArena {
    std::vector<FerroanSceneElement> elements;
    std::deque<std::string> texts;
};

thread_local std::vector<SceneArena *> scene_arenas;

// Frees every registered arena and clears the registry. Run at every list
// call's entry, before the first arena is registered, and before every
// raise the shim controls.
void scene_arena_drain() {
    for (SceneArena *arena : scene_arenas) {
        delete arena;
    }
    scene_arenas.clear();
}

// Registers one fresh arena for a list argument. The trampoline drains the
// registry at its entry and calls this once per list argument, so a binding
// carrying two lists registers two arenas and the entry drain — run once,
// before both — frees neither.
SceneArena *scene_arena_new() {
    SceneArena *arena = new SceneArena();
    scene_arenas.push_back(arena);
    return arena;
}

// Frees the call's arena on the normal path, after `scene_invoke` returned.
// An arena a raise already drained is not in the registry: the search fails
// and the dangling pointer is never touched, so a path that reaches here
// after a raise cannot free the same buffer twice.
void scene_arena_free(SceneArena *arena) {
    for (auto it = scene_arenas.begin(); it != scene_arenas.end(); ++it) {
        if (*it == arena) {
            scene_arenas.erase(it);
            delete arena;
            return;
        }
    }
}

extern "C" size_t ferroan_scene_arenas_in_flight() {
    return scene_arenas.size();
}

// Refuses a scene list and stops the script with the refusal's text. The
// registry is drained before the raise: `luaL_error` longjmps, and a longjmp
// across a live arena skips its destructor, so the drain frees the refusing
// argument's arena — and any earlier argument's built arena — before the
// raise fires. The engine's own readers' raises — a wrong-typed element, a
// key that will not render — are the exception neither this drain nor the
// JSON marshalling covers; the arena they cross stays registered and alive
// for the next list call's entry drain to free (the registry's note above).
void scene_list_refuse(lua_State *L, const char *msg) {
    scene_arena_drain();
    luaL_error(L, "%s", msg);
}

// The walk's refusal, with the path's own name in it: the walk is shared by
// the scene and the pure list readers (Q432d), and a refusal names the path
// the call came from — "scene" or "pure". `detail` is one of the walk's own
// fixed strings, every one of them far under the buffer.
void scene_list_refuse_what(lua_State *L, const char *what, const char *detail) {
    char msg[192];
    std::snprintf(msg, sizeof(msg), "%s function: %s", what, detail);
    scene_list_refuse(L, msg);
}

// The key reader (Q496, the arena shape; Q443's remote-data trampolines take
// the reader above with a buffer of their own). It fills the block's text slot
// the way `scene_vector` fills a vector slot,
// and the slot count is the trampoline's: the markers cap the kinds at the
// block's arrays, and the guard below is the shape's defense.
//
// `luaSL_checkuuid` answers the engine's key object as text and says whether
// those bytes are its compressed 16-byte form. An uncompressed key crosses as
// its own string, the VM's for the call — `(key)""` is that empty string, the
// clear — and a compressed key holds 16 binary bytes that `strlen` stops at
// the first zero, so a nil or leading-zero UUID would cross as the empty text
// and the frame's empty-key test would take it for the clear the pin answers
// an empty list to (`LSLSystemAPI.cs` 11422 and 11547). It crosses as its
// canonical UUID text instead, stored as its own string in the arena — the
// shape whose buffer the Rust side reads as one run — exactly as the list
// walk's LST_KEY arm below stores one; the two share `render_uuid_text`, so
// a key means the same text inside a list and beside it.
//
// The cap is `script.scene-key-bytes` (docs/LIMITS.md) and is reported on its
// limit id before the raise, as the reader it replaces did; the registry is
// drained first, so a refusal frees the arenas this call's earlier arguments
// built.
void scene_key(lua_State *L, int idx, FerroanSceneArgs &args, int slot,
               SceneArena &arena) {
    if (slot < 0 || slot >= 4) {
        luaL_error(L, "scene function: text slot %d is past the block", slot);
    }
    bool compressed = false;
    const char *text = luaSL_checkuuid(L, idx, &compressed);
    // 36 characters plus the NUL; `render_uuid_text`'s format always writes
    // the 36, so the NUL always fits and the array is never read past it.
    char rendered[37];
    const uint8_t *crossed;
    size_t crossed_len;
    if (compressed) {
        render_uuid_text(text, rendered);
        crossed_len = 36;
        crossed = nullptr; // set once the cap has passed
    } else {
        crossed = reinterpret_cast<const uint8_t *>(text);
        crossed_len = std::strlen(text);
    }
    if (crossed_len > FERROAN_SCENE_KEY_BYTES) {
        ferroan_scene_key_refuse(crossed_len);
        scene_arena_drain();
        luaL_error(L, "scene function: argument %d is not a usable key", idx);
    }
    if (compressed) {
        arena.texts.emplace_back(rendered, crossed_len);
        crossed = reinterpret_cast<const uint8_t *>(arena.texts.back().data());
    }
    args.text[slot] = crossed;
    args.text_len[slot] = crossed_len;
    args.text_count = slot + 1;
}

size_t walk_scene_list(lua_State *L, int idx, const char *what, SceneArena &arena,
                       uint64_t *entries, uint64_t *text, int depth) {
    std::vector<FerroanSceneElement> &out = arena.elements;
    int len = lua_objlen(L, idx);
    if (len < 0) {
        scene_list_refuse_what(L, what, "the list argument is past the index cap");
    }
    if (lua_checkstack(L, 4) == 0) {
        scene_list_refuse_what(L, what, "the list argument is past the stack");
    }
    size_t span = 0;
    for (int i = 0; i < len; i++) {
        lua_rawgeti(L, idx, i + 1);
        uint8_t type = luaSL_lsl_type(L, -1);
        *entries += 1;
        if (!ferroan_scene_charge(*entries, *text, depth)) {
            lua_pop(L, 1);
            scene_list_refuse_what(L, what, "the list argument is past its budget");
        }
        size_t at = out.size();
        out.push_back(FerroanSceneElement{});
        int child_span = 0;
        switch (type) {
        case static_cast<uint8_t>(LSLIType::LST_INTEGER):
            out[at].kind = FERROAN_SCENE_KIND_INTEGER;
            out[at].int_value = static_cast<int32_t>(lua_tointegerx(L, -1, nullptr));
            break;
        case static_cast<uint8_t>(LSLIType::LST_FLOATINGPOINT): {
            // The VM stores an LSL float as one f32 widened to a
            // lua_Number; narrowing back is exact.
            double value = lua_tonumberx(L, -1, nullptr);
            out[at].kind = FERROAN_SCENE_KIND_FLOATINGPOINT;
            out[at].float_value = static_cast<float>(value);
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_STRING): {
            size_t str_len = 0;
            const char *str = lua_tolstring(L, -1, &str_len);
            *text += str_len;
            if (!ferroan_scene_charge(*entries, *text, depth)) {
                lua_pop(L, 1);
                scene_list_refuse_what(L, what, "the list argument is past its budget");
            }
            out[at].kind = FERROAN_SCENE_KIND_STRING;
            out[at].text = reinterpret_cast<const uint8_t *>(str);
            out[at].text_len = str_len;
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_KEY): {
            bool compressed = false;
            const char *str = luaSL_checkuuid(L, -1, &compressed);
            // A compressed key holds its 16 binary bytes, and `strlen` on
            // them stops at the first zero byte: a nil or leading-zero UUID
            // would cross as the empty text `(key)""` is, and a reader's
            // empty-key test would take it for the clear the pin answers 0
            // to (a non-empty key is a non-empty string and fails the type
            // test, LSLSystemAPI.cs 16126-16129 and GltfVector). The bytes
            // are not NUL-terminated text either, so no `strlen` runs over
            // them at all — the branch measures the uncompressed path only.
            // A compressed key crosses as its canonical UUID text, stored as
            // its own string in the arena — the shape whose buffer the Rust
            // side reads as one run; an uncompressed key crosses as its own
            // string, the VM's for the call — `(key)""` is that empty string,
            // the clear.
            char rendered[37];
            const uint8_t *crossed;
            size_t crossed_len;
            if (compressed) {
                render_uuid_text(str, rendered);
                crossed_len = 36;
                crossed = nullptr; // set once the charge has passed
            } else {
                crossed = reinterpret_cast<const uint8_t *>(str);
                crossed_len = std::strlen(str);
            }
            *text += crossed_len;
            if (!ferroan_scene_charge(*entries, *text, depth)) {
                lua_pop(L, 1);
                scene_list_refuse_what(L, what, "the list argument is past its budget");
            }
            if (compressed) {
                arena.texts.emplace_back(rendered, crossed_len);
                crossed = reinterpret_cast<const uint8_t *>(arena.texts.back().data());
            }
            out[at].kind = FERROAN_SCENE_KIND_KEY;
            out[at].text = crossed;
            out[at].text_len = crossed_len;
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_VECTOR): {
            const float *vector = luaL_checkvector(L, -1);
            out[at].kind = FERROAN_SCENE_KIND_VECTOR;
            for (int k = 0; k < 3; k++) {
                out[at].components[k] = vector[k];
            }
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_QUATERNION): {
            const float *quaternion = luaSL_checkquaternion(L, -1);
            out[at].kind = FERROAN_SCENE_KIND_QUATERNION;
            for (int k = 0; k < 4; k++) {
                out[at].components[k] = quaternion[k];
            }
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_LIST): {
            // The entry charge runs before the walk, so the nesting is
            // bounded even for an empty nested list.
            if (!ferroan_scene_charge(*entries, *text, depth + 1)) {
                lua_pop(L, 1);
                scene_list_refuse_what(L, what, "the list argument is past its budget");
            }
            int child_count = lua_objlen(L, -1);
            if (child_count < 0) {
                lua_pop(L, 1);
                scene_list_refuse_what(L, what, "the list argument is past the index cap");
            }
            int top = lua_gettop(L);
            child_span =
                static_cast<int>(walk_scene_list(L, top, what, arena, entries, text, depth + 1));
            out[at].kind = FERROAN_SCENE_KIND_LIST;
            out[at].child_count = static_cast<size_t>(child_count);
            out[at].child_span = static_cast<size_t>(child_span);
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_NULL):
            out[at].kind = FERROAN_SCENE_KIND_NULL;
            break;
        default:
            lua_pop(L, 1);
            scene_list_refuse_what(L, what, "the list argument carries a value with no LSL type");
        }
        lua_pop(L, 1);
        span += 1 + (type == static_cast<uint8_t>(LSLIType::LST_LIST) ? child_span : 0);
    }
    return span;
}

void scene_list(lua_State *L, int idx, FerroanSceneArgs &args, int slot, SceneArena &arena) {
    if (slot < 0 || slot >= 2) {
        // A raise the shim controls drains first: an earlier argument's
        // walk may have registered its arena, and the longjmp would strand
        // it for the next list call's entry drain — the discipline the
        // registry's note names, on the reader's own checks.
        scene_arena_drain();
        luaL_error(L, "scene function: list slot %d is past the block", slot);
    }
    if (lua_type(L, idx) != LUA_TTABLE) {
        scene_arena_drain();
        luaL_error(L, "scene function: argument %d is not a list", idx);
    }
    uint64_t entries = 0;
    uint64_t text = 0;
    size_t tops = static_cast<size_t>(lua_objlen(L, idx));
    size_t slots = walk_scene_list(L, idx, "scene", arena, &entries, &text, 0);
    if (slots != arena.elements.size()) {
        // The walk consumed every slot it appended: a mismatch is the
        // shape its charging cannot produce.
        scene_list_refuse(L, "scene function: the list argument is malformed");
    }
    args.lists[slot] = arena.elements.data();
    args.list_slots[slot] = slots;
    args.list_tops[slot] = tops;
    args.list_count = slot + 1;
}

// ── The pure argument readers of Q432d's widened grammar ──────────────────
//
// The pure block grew the three kinds the scene block already carries —
// float, vector and list — for the calls with no scene owner: Q522's draw
// calls (the five-argument `osDrawLine` and the list-taking polygon calls)
// and Q523's pen, font and transform calls (the pen colour's vector and
// alpha, the transforms' two floats). The readers below are the scene
// readers' twins with the pure path's own refusal texts; the list reader
// shares the scene walk whole — its charging, its arena, its limits
// (`script.scene-list-bytes`, `script.scene-list-depth`) — so a list
// argument costs the same budget on either path, and the walk names the
// path in its refusals. The charging is per list argument on both paths,
// the scene path's own two-list shape (`llSetKeyframedMotion`'s frames and
// options) included: a marker carrying two lists — the polygon rows' x and
// y — charges each against its own budget, and the block's two list slots
// bound one call's aggregate at twice the budget, as the
// `script.scene-list-bytes` row in docs/LIMITS.md states.
//
// The list reader's arena discipline is the scene reader's, down to the
// registry: the trampoline drains at its entry, owns the arena and frees it
// after the invoke, and `pure_invoke` drains before its raises (the guard
// above `pure_invoke`). The float and vector readers take the engine's own
// type checks (`lua_tonumberx`'s flag, `luaL_checkvector`), as the scene
// readers' do; the slots are the trampolines' own, the markers cap the
// kinds at the block's arrays, and the guards below are the shape's
// defense. The float reader narrows through `narrow_to_float`, so the
// double an SLua script supplies past the float range answers the infinity
// the pin's `Convert.ToSingle` answers instead of casting a value the
// destination cannot hold; the two raises the shim controls — the number
// test's and the vector slot guard's — drain the arena registry first, as
// the list reader's do, and the engine's own vector check cannot be drained
// before it (the registry's note names why).

float pure_float(lua_State *L, int idx) {
    int is_number = 0;
    double value = lua_tonumberx(L, idx, &is_number);
    if (is_number == 0) {
        // A raise the shim controls drains first, as the list reader's two
        // do: an earlier argument's walk may have registered its arena, and
        // the longjmp would strand it for the next list call's entry drain.
        scene_arena_drain();
        luaL_error(L, "pure function: argument %d is not a number", idx);
    }
    return narrow_to_float(value);
}

void pure_vector(lua_State *L, int idx, FerroanPureArgs &args, int slot) {
    if (slot < 0 || slot >= 1) {
        // The list reader's twin, drains and all: the slot guard is a raise
        // the shim controls, and an earlier argument's walk may have
        // registered its arena (the registry's note). The engine's own
        // `luaL_checkvector` below cannot be drained before it — a drain on
        // a call that usually succeeds would free the arenas an earlier
        // argument built and leave this block's list slot pointing into
        // freed memory for the invoke that follows — so its raise stays the
        // exception the note names, and no shipped marker puts a list
        // argument before a vector for one to cross.
        scene_arena_drain();
        luaL_error(L, "pure function: vector slot %d is past the block", slot);
    }
    const float *vector = luaL_checkvector(L, idx);
    args.vectors[slot][0] = vector[0];
    args.vectors[slot][1] = vector[1];
    args.vectors[slot][2] = vector[2];
    args.vector_count = slot + 1;
}

void pure_list(lua_State *L, int idx, FerroanPureArgs &args, int slot, SceneArena &arena) {
    if (slot < 0 || slot >= 2) {
        // The scene reader's twin, drains and all: the entry checks are
        // raises the shim controls, and an earlier argument's walk may have
        // registered its arena (the registry's note).
        scene_arena_drain();
        luaL_error(L, "pure function: list slot %d is past the block", slot);
    }
    if (lua_type(L, idx) != LUA_TTABLE) {
        scene_arena_drain();
        luaL_error(L, "pure function: argument %d is not a list", idx);
    }
    uint64_t entries = 0;
    uint64_t text = 0;
    size_t tops = static_cast<size_t>(lua_objlen(L, idx));
    size_t slots = walk_scene_list(L, idx, "pure", arena, &entries, &text, 0);
    if (slots != arena.elements.size()) {
        // The walk consumed every slot it appended: a mismatch is the
        // shape its charging cannot produce.
        scene_list_refuse(L, "pure function: the list argument is malformed");
    }
    args.lists[slot] = arena.elements.data();
    args.list_slots[slot] = slots;
    args.list_tops[slot] = tops;
    args.list_count = slot + 1;
}

void scene_set(lua_State *L, const char *name, int (*fn)(lua_State *)) {
    lua_pushcfunction(L, fn, name);
    lua_rawsetfield(L, -2, name);
}

// ── The scene answer push (Q432c) ─────────────────────────────────────────

// The block a guarded scene push hands the VM: one text block for a text or
// key answer, the boxed list for a list answer. It lives on `scene_invoke`'s
// frame for the duration of the protected call below, as `PurePushBlock`'s
// does.
struct ScenePushBlock {
    int32_t kind;
    uint8_t *text;
    size_t text_len;
    FerroanSceneList *list;
};

// Pushes one element's value. The block is the Rust encoder's, charged and
// depth-bounded before it was handed over, and the index bounds are checked
// at every step, so a block whose counts contradict its length raises
// rather than reads past it.
size_t push_scene_element(lua_State *L, const FerroanSceneList *list, size_t index) {
    const FerroanSceneElement &element = list->elements[index];
    switch (element.kind) {
    case FERROAN_SCENE_KIND_NULL:
        lua_pushnil(L);
        break;
    case FERROAN_SCENE_KIND_INTEGER:
        luaSL_pushnativeinteger(L, element.int_value);
        break;
    case FERROAN_SCENE_KIND_FLOATINGPOINT:
        luaSL_pushfloat(L, element.float_value);
        break;
    case FERROAN_SCENE_KIND_STRING:
        lua_pushlstring(L, reinterpret_cast<const char *>(element.text), element.text_len);
        break;
    case FERROAN_SCENE_KIND_KEY:
        // The key's text crosses as the engine holds a key: its UUID
        // object, pushed with its own length as `push_lsl_default` pushes
        // one.
        luaSL_pushuuidlstring(
            L, reinterpret_cast<const char *>(element.text), element.text_len);
        break;
    case FERROAN_SCENE_KIND_VECTOR:
        lua_pushvector(L, element.components[0], element.components[1], element.components[2]);
        break;
    case FERROAN_SCENE_KIND_QUATERNION:
        luaSL_pushquaternion(L, element.components[0], element.components[1],
                             element.components[2], element.components[3]);
        break;
    case FERROAN_SCENE_KIND_LIST: {
        if (element.child_count > static_cast<size_t>(INT32_MAX)) {
            luaL_error(L, "scene list is past the index cap");
        }
        luaL_checkstack(L, 3, "scene list");
        lua_createtable(L, static_cast<int>(element.child_count), 0);
        size_t pos = index + 1;
        for (size_t child = 0; child < element.child_count; child++) {
            if (pos >= list->element_count) {
                luaL_error(L, "scene list is truncated");
            }
            push_scene_element(L, list, pos);
            lua_rawseti(L, -2, static_cast<int32_t>(child + 1));
            const FerroanSceneElement &next = list->elements[pos];
            pos += 1 + (next.kind == FERROAN_SCENE_KIND_LIST ? next.child_span : 0);
        }
        break;
    }
    default:
        luaL_error(L, "scene list element carries a kind the engine does not have");
    }
    return 1 + (element.kind == FERROAN_SCENE_KIND_LIST ? element.child_span : 0);
}

// Pushes the answer's list: the table the top-level children build, each
// child the preorder subtree the block marks.
void push_scene_list(lua_State *L, const FerroanSceneList *list) {
    if (list->top_count > 0 &&
        (list->elements == nullptr || list->element_count == 0)) {
        luaL_error(L, "scene list block is malformed");
    }
    if (list->top_count > static_cast<size_t>(INT32_MAX)) {
        luaL_error(L, "scene list is past the index cap");
    }
    luaL_checkstack(L, 3, "scene list");
    lua_createtable(L, static_cast<int>(list->top_count), 0);
    size_t pos = 0;
    for (size_t child = 0; child < list->top_count; child++) {
        if (pos >= list->element_count) {
            luaL_error(L, "scene list is truncated");
        }
        push_scene_element(L, list, pos);
        lua_rawseti(L, -2, static_cast<int32_t>(child + 1));
        const FerroanSceneElement &next = list->elements[pos];
        pos += 1 + (next.kind == FERROAN_SCENE_KIND_LIST ? next.child_span : 0);
    }
}

// The guarded push itself, the pure path's rule for a reason: the VM can
// refuse a push — interning a string runs the `beforeallocate` check, and a
// script at its memory limit is refused with LUA_ERRMEM — and that refusal
// is the VM's own longjmp, which no C++ catch sees and only a protected
// call's can. The block is Rust-owned and must be released on the refusal
// too; `scene_invoke` frees it once the call returns.
int scene_push_entry(lua_State *L) {
    auto *block = static_cast<ScenePushBlock *>(lua_touserdata(L, 1));
    switch (block->kind) {
    case FERROAN_SCENE_TEXT:
        lua_pushlstring(L, reinterpret_cast<const char *>(block->text), block->text_len);
        return 1;
    case FERROAN_SCENE_KEY:
        luaSL_pushuuidlstring(
            L, reinterpret_cast<const char *>(block->text), block->text_len);
        return 1;
    case FERROAN_SCENE_LIST:
        push_scene_list(L, block->list);
        return 1;
    default:
        // Unreachable: the Rust entry writes a kind the switch names.
        return 0;
    }
}

// The OSSL scene gate's kill marker (Q530): the master-switch denial text a
// generated scene arm raised on this thread — the same kill the unported
// placeholder raises through `t_ossl_denial`, on the bound `ossl` scene rows
// whose gate test the generator runs in front of every arm. The text is the
// signal and the payload the way `t_format_kill` is for the format rows:
// `scene_invoke` sets it beside `setFault`, before the raise, and
// `handler_killed` reads it back off the fault. It lives here, above
// `scene_invoke`, which is its only writer.
thread_local std::string t_scene_kill;

// The pause a value answer carries (Q375, P4.F3.11's notecard reads): the
// shout the pin's body runs inside the call — `ShoutError` on DEBUG_CHANNEL
// (LSLSystemAPI.cs 657-662 at Pin10) — spoken first, protected the way the
// result push is, and then the sleep `ScriptSleep` (241-252) leaves, set the
// way `format_invoke`'s answer sets it: the pin's `ScriptSleep` replaces
// `NextWakeup`, so this writes the sleep without the add. The pin's order is
// the shout's, then the sleep's, then the return; the stack is left as this
// function found it, and an environment without an `ll.Say` (the quanta print
// record) drops the shout the way `say_on_debug_channel` drops it. A refused
// shout — the call frame is the VM's allocation, and a memory refusal at the
// script's limit is a longjmp — frees the answer's blocks, restores the
// stack, drains the list arena and re-raises the VM's own error, as the
// result push's refusal does, so the script dies as the engine's memory error
// kills it and not as a new failure of the shim's.
void scene_answer_pause(lua_State *L, int top, FerroanSceneResult *result) {
    if (result->shout != nullptr) {
        lua_getglobal(L, "ll");
        if (lua_istable(L, -1)) {
            lua_rawgetfield(L, -1, "Say");
            if (lua_isfunction(L, -1)) {
                luaSL_pushnativeinteger(L, kDebugChannel);
                lua_pushlstring(L, reinterpret_cast<const char *>(result->shout),
                                result->shout_len);
                int shouted = lua_pcall(L, 2, 0, 0);
                if (shouted != 0) {
                    // The refusal left the VM's error object on the stack.
                    // Read its text, drop it and the closure with the stack
                    // restore, free the blocks the longjmp would skip, drain
                    // the arena and re-raise — the push refusal below's shape.
                    char msg[512];
                    msg[0] = '\0';
                    size_t msg_len = 0;
                    if (lua_type(L, -1) == LUA_TSTRING) {
                        const char *text = lua_tolstring(L, -1, &msg_len);
                        if (text != nullptr) {
                            size_t n = msg_len < sizeof(msg) - 1 ? msg_len : sizeof(msg) - 1;
                            std::memcpy(msg, text, n);
                            msg[n] = '\0';
                        }
                    }
                    lua_settop(L, top);
                    ferroan_scene_free_result(result);
                    scene_arena_drain();
                    luaL_error(L, "%s", msg[0] != '\0' ? msg : "scene shout failed");
                }
            } else {
                lua_pop(L, 1);
            }
        }
        lua_pop(L, 1);
    }
    if (result->sleep_ms > 0) {
        Script *script = Script::fromLuaState(L);
        if (script != nullptr) {
            script->setSleep(static_cast<float>(result->sleep_ms) / 1000.0f);
            // The pause is a sleep the host glue wrote for the script (Q630a).
            mark_host_sleep(script);
        }
    }
}

// Calls one Rust scene entry and pushes the answer. A throw or an internal
// error raises a Lua error, which stops the script the way the pin's kill
// stops it. The heap blocks are freed after the push copied their bytes —
// on the push's success and on the VM's refusal of it both — so the Lua
// values own their own copies and nothing Rust-owned outlives the call; a
// block is never even allocated before the protected call is in place.
int scene_invoke(lua_State *L, int32_t func, const FerroanSceneArgs &args) {
    FerroanSceneResult result{};
    char err[512];
    err[0] = '\0';
    // The closure goes on before the Rust call, as `pure_invoke`'s does. A
    // refused closure push is a longjmp that crosses a list argument's
    // arena, and the arena cannot be drained here: the Rust call below reads
    // its buffer. The registry is what makes this safe — the arena is
    // heap-owned, so it outlives the dead frame, and the next list call's
    // `scene_arena_new` frees it. Nothing else Rust-owned exists when the
    // push fires: the block is not allocated until the answer arrives.
    int top = lua_gettop(L);
    lua_pushcfunction(L, scene_push_entry, "scene_push_entry");
    // The live VM memory sample the accounting codes read (Q772), taken at
    // the call the way the pin's `ScriptTotal` reads `MemInfo.MemoryUsed`
    // at the call it answers: the frame's four answers cross the boundary
    // only after this entry publishes the sample, so a script mid its own
    // first drive reads the memory its running frame and its built values
    // have charged, as the pin's does. A state with no script — the shim's
    // own calls outside a script — samples zero, the answer
    // `ll_get_used_memory` gives there.
    auto *sample_script = Script::fromLuaState(L);
    int32_t used_memory = sample_script == nullptr ? 0 : sample_script->getUsedMemory();
    int32_t status = ferroan_scene_call(func, &args, used_memory, &result, err, sizeof(err));
    // A value status may carry the answer's pause (Q375): the shout and the
    // sleep run inside the call, the way the pin's bodies run them, before
    // the result pushes.
    if (status >= FERROAN_SCENE_VOID && status <= FERROAN_SCENE_LIST) {
        scene_answer_pause(L, top, &result);
    }
    switch (status) {
    case FERROAN_SCENE_VOID:
        // A void answer pushes nothing; the stack goes back where it was
        // found.
        lua_settop(L, top);
        return 0;
    case FERROAN_SCENE_INT:
        lua_settop(L, top);
        return luaSL_pushnativeinteger(L, result.integer);
    case FERROAN_SCENE_FLOAT:
        lua_settop(L, top);
        luaSL_pushfloat(L, result.number);
        return 1;
    case FERROAN_SCENE_VECTOR:
        lua_settop(L, top);
        lua_pushvector(L, result.vector[0], result.vector[1], result.vector[2]);
        return 1;
    case FERROAN_SCENE_ROTATION:
        lua_settop(L, top);
        luaSL_pushquaternion(L, result.quaternion[0], result.quaternion[1],
                             result.quaternion[2], result.quaternion[3]);
        return 1;
    case FERROAN_SCENE_TEXT:
    case FERROAN_SCENE_KEY:
    case FERROAN_SCENE_LIST: {
        ScenePushBlock block{status, result.text, result.text_len, result.list};
        lua_pushlightuserdata(L, &block);
        int pushed = lua_pcall(L, 1, 1, 0);
        // The push copied its bytes, or refused them: the block is free
        // either way.
        ferroan_scene_free_result(&result);
        if (pushed == 0) {
            return 1;
        }
        // The refusal left the VM's error object on the stack. Read its
        // text, drop it, and re-raise the VM's own error, so the script
        // dies as the engine's memory error kills it and not as a new
        // failure of the shim's, as the pure path does.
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
        // The re-raise crosses a list argument's arena: drain before the
        // longjmp, as the walk's refusals do.
        scene_arena_drain();
        luaL_error(L, "%s", msg[0] != '\0' ? msg : "scene result push failed");
        return 0;
    }
    case FERROAN_SCENE_THROW:
        // The pin's kill (D181): the scene answer failed and the script dies
        // with the text, the way `TerminateWithError` stops it
        // (`PhloxExecutionScheduler.cs` 3452-3476). Mark the fault first so
        // the engine keeps it — `Script.cpp setLuaFaultFromStatus` does not
        // clobber an existing fault — as `ll_modpow`, the gate denial and
        // `pure_invoke`'s kill do, record it as this thread's kill so
        // `handler_killed` reports the kill code (3) and the region start
        // answers this text and not the engine's generic "runtime error",
        // then unwind with the same text. The engine's `luaL_error` is a void
        // longjmp (lualib.h 7). The slot carries no block on this status and
        // the free is a no-op there; the drain below is not, and Q505 added it
        // to the arm this branch had not yet split.
        //
        // Q546 is the first scene binding the OSSL gate refuses and so the
        // first this branch runs: every scene answer in the tree before it was
        // a value, and an unmarked raise left the region pair reporting
        // "runtime error" where the pin's recording carries the gate's text
        // (`fixtures/script-oracle/ossl.txt`'s stop is the shape).
        //
        // This merge brought Q530's six inertia calls in from main: their
        // gate refusal is the generated arm's master-switch test, which dies
        // as the `FERROAN_SCENE_KILL` case below, and this arm keeps the
        // frame's full-check refusals — the stamps' `OsslCheck(TlLow, ...)` —
        // and every other `SceneAnswer::Failed`. `handler_killed` reads both
        // kill markers, so the two cases answer the region pair alike.
        ferroan_scene_free_result(&result);
        // The drain covers a list argument's arena the raise would
        // otherwise cross. This arm is Q546's: the gate refuses the three
        // stamps, so this is the first raise the scene bridge reaches, and
        // Q505's eight bindings are the first whose arguments carry a list.
        scene_arena_drain();
        {
            Script *script = Script::fromLuaState(L);
            if (script != nullptr) {
                script->setFault(Luau::Executor::FaultKind::Unknown, err);
            }
            t_host_kill.assign(err);
        }
        luaL_error(L, "%s", err[0] != '\0' ? err : "scene function failed");
        return 0;
    case FERROAN_SCENE_KILL: {
        // The pin's throw: the OSSL gate's master-switch denial, which a
        // generated arm returns before the block is decoded or the frame is
        // asked. Mark the fault first so the engine keeps it (Script.cpp
        // setLuaFaultFromStatus does not clobber an existing fault), set
        // this thread's kill marker, then raise the same text — the shape
        // the format kill and the unported placeholder take, so the drive
        // stops the script with the pin's text and not a runtime error. The
        // slot carries no block on this status; the free is the shape's
        // defense, and the drain covers a list argument's arena the raise
        // would otherwise cross.
        ferroan_scene_free_result(&result);
        scene_arena_drain();
        t_scene_kill.assign(err);
        Script *script = Script::fromLuaState(L);
        if (script != nullptr) {
            script->setFault(Luau::Executor::FaultKind::Unknown, err);
        }
        luaL_error(L, "%s", err[0] != '\0' ? err : "scene function failed");
        return 0;
    }
    default:
        // INTERNAL: the shim's own failure and not a pin behaviour, so no kill
        // marker is set and the engine keeps its generic short string; the
        // text still travels, as `err` carries it. The slot carries no block
        // on this status either.
        // The drain covers a list argument's arena the raise would
        // otherwise cross, and Q505 is the first row whose bindings
        // carry one.
        ferroan_scene_free_result(&result);
        scene_arena_drain();
        // THROW — the frame's `Failed` answer — raises the text bare, the
        // way it has since Q432c and INTERNAL below does: the engine marks
        // the death a runtime fault, the region-start drive reports its
        // short "runtime error", and the exact text rides the rez path's
        // extended-message extraction (Script.cpp 515-527) — which is what
        // Q443's `a_remote_data_send_refused_by_a_module_bound_stops_the_script`
        // pins: the script dies at the door's bound, and the handler's text
        // does not ride the drive's outcome. The pin's kill-with-text shape
        // is `FERROAN_SCENE_KILL` above, which marks the fault Unknown so
        // the drive stops the script with the pin's text — and every OSSL
        // gate refusal, this row's recording's kill sections among them,
        // comes back on that status, so nothing this row records rides the
        // THROW branch. The merge round of 2026-12-13 removed the marking
        // an earlier round put here: marking every `Failed` answer Unknown
        // turned Q443's door-bound refusal into a kill whose text the drive
        // reported instead of the engine's short string. `t_host_kill`
        // stays the pure path's.
        // INTERNAL is the host's own refusal — no bridge context, a count
        // the marker refuses, a slot that contradicts it, an answer the
        // binding does not name — not the pin's kill shape: the bare raise
        // stands, and the drive reports the engine's generic fault text
        // the way it has since Q432c (the scene refusals' test pins it).
        luaL_error(L, "%s", err[0] != '\0' ? err : "scene function failed");
        return 0;
    }
}

// The generated host bindings of Q432b and Q432c: the function ids, the
// trampolines from src/bindings/ and register_pure and register_scene, from
// the one marker scan build.rs runs. A binding row adds a file under
// src/bindings/ and edits nothing here; the file is regenerated under
// OUT_DIR whenever the scan's inputs change.
#include "ferroan_bindings.inc"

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

// The kill messages: the pin's throws a builtin reproduces, each the
// signal and the payload — `handler_killed` reads one back off the fault
// the builtin set, and the region pair reports the fault text, which is
// this string, as the engine's message.
// - "Attempted to divide by zero." — `DivideByZeroException.Message`
//   (.NET 10), the modulus-zero `llModPow` (LSLSystemAPI.cs 1518-1527),
//   recorded in `int-kill.txt`; `TerminateWithError` carries it in the
//   shout (PhloxExecutionScheduler.cs 3475).
// - "Index was outside the bounds of the array." —
//   `IndexOutOfRangeException.Message` (the .NET 10.0.114 capture at
//   docs/found/Q415.md), the out-of-range `src.Data[i + j]` read on both
//   index-wrap edges of `llListFindStrided` (LSLSystemAPI.cs
//   16275-16299), where the tick catch stops the script
//   (PhloxExecutionScheduler.cs 1441-1452); the search family's
//   `the_strided_index_wrap_stops_matches_the_pin` requires the stop on
//   both entries (Q356).
const char kModPowDivideByZero[] = "Attempted to divide by zero.";
const char kIndexOutOfRange[] = "Index was outside the bounds of the array.";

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

// A gated body can pass a level and a key of its own, and then the verdict is
// the gate's named check and not the master switch (Q345). `osMax` is the one
// this row's names: `OsslCheck(ThreatLevel.None, "osGetRezzingObject")`
// (LSLSystemAPI.cs 12406-12410), the key upstream copy-pastes there (TB288).
// The gate is Rust's (`src/ossl_gate.rs`, from OsslGate.cs 121-247), so the
// Rust side computes each named verdict and hands the shim this table through
// `ferroan_executor_set_ossl_named_verdicts`; an empty denial is "allowed".
//
// The caller facts the gate's owner, parcel, estate and god arms read
// (`CallContext` and `OsslWorld`) are not plumbed to the script thread, so a
// verdict is computed with none of them: a key set to `false`, to `true` or
// left out is exact, because those three answers read no caller, and a key
// listing role tokens or UUIDs is refused with the pin's text where the pin
// would allow it. `NoWorld` is the stub Q418 shipped for every other `os*`
// name. docs/found/Q345.md records the gap and the row that closes it.
struct OsslNamedVerdict {
    std::string name;
    std::string denial;
};
thread_local std::vector<OsslNamedVerdict> t_ossl_named;

// The master switch's text while it is off, else null: the check every gated
// body makes first (`OsslGate.Check` 115-119, and the bare `OsslCheck()`).
const char *ossl_master_stop() {
    return t_ossl_denial.empty() ? nullptr : t_ossl_denial.c_str();
}

// The named verdict's denial for one function, else null: the second half of
// `OsslCheck(level, key)` (121-128), which only a body that passes a key of
// its own reaches.
const char *ossl_named_stop(const char *name) {
    for (const OsslNamedVerdict &verdict : t_ossl_named) {
        if (verdict.name == name && !verdict.denial.empty()) {
            return verdict.denial.c_str();
        }
    }
    return nullptr;
}

// The pin's stop (Q336, Q418): mark the fault so the engine keeps it —
// `setLuaFaultFromStatus` does not clobber an existing fault — then unwind
// the handler with the same text. `luaL_error` is a void longjmp
// (lualib.h 7), as the engine's own builtins raise (lll.cpp 32).
void ossl_gate_stop_script(lua_State *L, const char *text) {
    Script *script = Script::fromLuaState(L);
    if (script != nullptr) {
        script->setFault(Luau::Executor::FaultKind::Unknown, text);
    }
    luaL_error(L, "%s", text);
}

// The format row's kill marker (Q348): the text of the last pin throw a
// bound format body raised on this thread — the gate's denial
// (`OsslGate.cs` 121-128) or the composite format's `FormatException`
// message. The text is the signal and the payload the way `t_ossl_denial`
// is for the placeholder's kill: every producer of these texts is a kill,
// so a later Unknown fault whose text equals the last one is that kill's
// own producer again. The binding sets it beside `setFault`, before the
// raise.
thread_local std::string t_format_kill;

// The regex row's stop text (Q347): whatever `ferroan_regex_call` returned
// as FERROAN_REGEX_KILL — the engine's message an uncaught regex exception
// carries, the gate's denial text, or a bound's refusal. `regex_invoke` sets
// this before it raises, and `handler_killed` reads it back off the fault the
// way it reads the denial's. The `osAES` row (Q353) writes the same marker
// from `pure_invoke`, and `drive_region_start` clears it at the start of
// every drive, so a value left from an earlier drive cannot claim a later
// fault; the region drive reads the marker while the fault it raised is the
// fault on the script.
// `t_host_kill` is declared above `pure_invoke`, which sets it on the `osAES`
// kill (Q353); `handler_killed` below reads it back off the fault beside the
// divide-by-zero constant and the gate denial. (`scene_invoke`'s THROW branch
// set it on the frame's `Failed` answer until the merge round of 2026-12-13
// returned that status to the bare raise — a `Failed` answer is a runtime
// death, and the pin's kill shape is `FERROAN_SCENE_KILL`.)

bool handler_killed(Script *script) {
    if (script == nullptr || script->getFaultKind() != Luau::Executor::FaultKind::Unknown) {
        return false;
    }
    const auto &fault = script->getFaultString();
    if (fault == kModPowDivideByZero) {
        return true;
    }
    if (fault == kIndexOutOfRange) {
        return true;
    }
    if (!t_ossl_denial.empty() && fault == t_ossl_denial) {
        return true;
    }
    // A named verdict's denial is a gate stop too (Q345), and the master
    // switch is on when one fires, so the test above does not reach it.
    for (const OsslNamedVerdict &verdict : t_ossl_named) {
        if (!verdict.denial.empty() && fault == verdict.denial) {
            return true;
        }
    }
    if (!t_format_kill.empty() && fault == t_format_kill) {
        return true;
    }
    if (!t_scene_kill.empty() && fault == t_scene_kill) {
        return true;
    }
    if (!t_host_kill.empty() && fault == t_host_kill) {
        return true;
    }
    return false;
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
// the four `iw` functions of P4.F1.7, the three local-time functions of
// P4.G27.11, the one of P4.F1.11, the two of P4.F1.12 (Q346) and the one of
// P4.F1.14 (Q349) whose markers carry the `IW_` prefix, each under two keys:
// the cut name SLua scripts call (`iw.ReverseString`,
// `iw.FormatTime`), and the full name the patched LSL compiler imports
// (`iw.iwReverseString`, `iw.iwFormatTime`, D167), so an LSL call reaches the
// body and not register_ossl's placeholder. `SubStringIndex` is the same
// arity-dispatch entry the `ll` table carries. Q345's other two `iw*` names,
// `iwClampInt` and `iwClampFloat`, are arithmetic bodies with no marker, so
// `register_numeric` carries their two keys. Q432d's need 4 adds the two
// scene reads of P4.G27.1 and P4.G27.2 — `iwGetLinkInventoryKey` (Q557) and
// `iwGetLinkInventoryCreator` (Q558) (D181: scene calls the frame answers) —
// each under the same two-key pair, through `scene_set` lines beside the pure
// entries; the `ll` table carries the generated registration's copies of the
// two names as well.
// Q375's four notecard readers
// and Q558's five P4.G27.2 calls — the two item searches, the two link searches
// and the link inventory remove — carry their full names in the generated
// `register_scene(L, "iw")`, which runs after this function, the table it fills
// being the one made here, and bind their cut names in the block below.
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
    pure_set(L, "GetLocalTime", ll_get_local_time);
    pure_set(L, "GetLocalTimeOffset", ll_get_local_time_offset);
    pure_set(L, "FormatTime", ll_format_time);
    pure_set(L, "iwSubStringIndex", ll_substring_index);
    pure_set(L, "iwReverseString", ll_reverse_string);
    pure_set(L, "iwChar2Int", ll_char2int);
    pure_set(L, "iwInt2Char", ll_int2char);
    pure_set(L, "iwGetLocalTime", ll_get_local_time);
    pure_set(L, "iwGetLocalTimeOffset", ll_get_local_time_offset);
    pure_set(L, "iwFormatTime", ll_format_time);
    pure_set(L, "VerifyType", iw_verify_type);
    pure_set(L, "iwVerifyType", iw_verify_type);
    // The two `iw` helpers of P4.F1.12 (Q346), the same two keys as the four
    // above: their markers carry the cut names on `ll`, the way P4.F1.7's do,
    // and register_ossl's placeholder loop keeps these, so an LSL
    // `iwReplaceString` reaches the body and not the placeholder.
    pure_set(L, "ReplaceString", ll_iw_replace_string);
    pure_set(L, "ValidateURL", ll_iw_validate_url);
    pure_set(L, "iwReplaceString", ll_iw_replace_string);
    pure_set(L, "iwValidateURL", ll_iw_validate_url);
    // Q349's codec: the pure entry the generated `register_pure` also puts on
    // `ll`, under both of this table's keys.
    pure_set(L, "StringCodec", iw_string_codec);
    pure_set(L, "iwStringCodec", iw_string_codec);
    // Q432d's need 4: the two `iwGetLinkInventory*` reads are scene calls,
    // so their keys go in through `scene_set` — the same cut and full name
    // pairs, the frame answering.
    scene_set(L, "GetLinkInventoryKey", iw_get_link_inventory_key);
    scene_set(L, "GetLinkInventoryCreator", iw_get_link_inventory_creator);
    scene_set(L, "iwGetLinkInventoryKey", iw_get_link_inventory_key);
    scene_set(L, "iwGetLinkInventoryCreator", iw_get_link_inventory_creator);
    // Q375's notecard readers' cut names, the scene counterparts of the pure
    // entries above: the frame's scene handlers answer them (D39), and the
    // generated `register_scene(L, "iw")` — which the populate sites call
    // after this function — carries their full names. The trampolines are in
    // the generated include above, so both keys bind here the way the table's
    // other entries do.
    scene_set(L, "GetNotecardSegment", iw_get_notecard_segment);
    scene_set(L, "GetLinkNumberOfNotecardLines", iw_get_link_number_of_notecard_lines);
    scene_set(L, "GetLinkNotecardLine", iw_get_link_notecard_line);
    scene_set(L, "GetLinkNotecardSegment", iw_get_link_notecard_segment);
    // Q557's seven of P4.G27.1's nine getters — the count, the type, the
    // permission mask, the name, the prim's last owner, the description and
    // the item's last owner — on the same convention as Q375's four: the
    // markers name the `iw` table and carry the full names, so the generated
    // `register_scene(L, "iw")` installs those and the cut names go in here.
    // The frame's scene handlers answer all seven (D39).
    scene_set(L, "GetLinkInventoryNumber", iw_get_link_inventory_number);
    scene_set(L, "GetLinkInventoryType", iw_get_link_inventory_type);
    scene_set(L, "GetLinkInventoryPermMask", iw_get_link_inventory_perm_mask);
    scene_set(L, "GetLinkInventoryName", iw_get_link_inventory_name);
    scene_set(L, "GetLastOwner", iw_get_last_owner);
    scene_set(L, "GetLinkInventoryDesc", iw_get_link_inventory_desc);
    scene_set(L, "GetLinkInventoryLastOwner", iw_get_link_inventory_last_owner);
    // Q558's five P4.G27.2 calls — the two item searches, the two link searches
    // and the link inventory remove — on Q375's convention: each marker names
    // the `iw` table outright and its `lsl` already carries the prefix, so the
    // generated `register_scene(L, "iw")` carries the full name the patched LSL
    // compiler imports and this function carries the cut name an SLua script
    // calls. The trampolines are in the generated include above.
    scene_set(L, "RemoveLinkInventory", iw_remove_link_inventory);
    scene_set(L, "SearchInventory", iw_search_inventory);
    scene_set(L, "SearchLinkInventory", iw_search_link_inventory);
    scene_set(L, "SearchLinksByName", iw_search_links_by_name);
    scene_set(L, "SearchLinksByDesc", iw_search_links_by_desc);
    lua_setglobal(L, "iw");
}

// ── P4.F1.6 (Q340): random numbers and keys ───────────────────────────────
// The bodies follow Phlox's LSLSystemAPI.cs at the OpenSim-Tranquillity pin
// in REFERENCES.md (7dbaf74dd6d4c520d31875b7e37a31fade29323a): llFrand at
// 1373, llGenerateKey at 16024, and iwIntRand, iwIntRandRange and
// iwFrandRange at 18485-18491. The C# sources are not copied. The row's
// compare is the range, the type and the equal-bound result; it does not
// compare bits, so the stream below is Ferroan's own and not Phlox's
// ThreadRandom, and several runs may differ in value and not in a verdict.
//
// The integer results push through luaSL_pushinteger, the engine's integer
// push (llsl.h 113), not luaSL_pushnativeinteger: the native one pushes a
// double on an SLua VM (lua_pushinteger, lapi.cpp 748-753), and then the
// engine's own GetListEntryType reads the result as a float. Phlox returns
// an LSL integer there, so the row's type compare needs the integer
// subtype. On an LSL VM the two pushes are the same call.

// One splitmix64 stream per thread, seeded from std::random_device. The
// four number functions draw from it; the key does not — ll_generate_key
// takes its bytes from the operating system's CSPRNG, because a key is a
// secret and this stream is one state the whole thread shares. The
// script thread is the caller (D6 keeps the engine on it), and a second
// script thread draws its own numbers. No call starts a thread, keeps a
// handle, or reads anything outside this thread.
uint64_t random_u64() {
    static thread_local uint64_t state = [] {
        std::random_device device;
        return (static_cast<uint64_t>(device()) << 32) | static_cast<uint64_t>(device());
    }();
    state += 0x9E3779B97F4A7C15ULL;
    uint64_t z = state;
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ULL;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBULL;
    return z ^ (z >> 31);
}

// [0, 1), the shape of Random.NextDouble and of Phlox's llFrand factor.
double random_unit() {
    return static_cast<double>(random_u64() >> 11) * (1.0 / 9007199254740992.0);
}

// Uniform in 0 .. bound - 1 by rejection, so there is no modulo bias. Every
// path that calls it passes a bound of at least 1.
uint32_t random_below(uint32_t bound) {
    const uint64_t threshold = (0ULL - bound) % bound;
    uint64_t draw;
    do {
        draw = random_u64();
    } while (draw < threshold);
    return static_cast<uint32_t>(draw % bound);
}

// One argument as the number the call site passes: a number the LSL compiler
// has already coerced to the builtins' declared type, or the value an SLua
// script passed. The engine's lua_tonumberx also reads a numeric string, the
// way Phlox's ConvToInt and ConvToFloat parse one (SyscallShim.cs); anything
// else stops the script with a fault, the way a bad argument stops one there.
// luaL_error does not return.
double check_number(lua_State *L, int index, const char *name) {
    int is_number = 0;
    double value = lua_tonumberx(L, index, &is_number);
    if (is_number == 0) {
        luaL_error(L, "%s: expected a number", name);
    }
    return value;
}

// One integer argument. The LSL call site has coerced it into the 32-bit
// space; an SLua script may pass a wider finite number, which truncates and
// then wraps modulo 2^32 the way the engine's own pushes do (llsl.h 113).
int32_t check_int(lua_State *L, int index, const char *name) {
    double value = check_number(L, index, name);
    if (!std::isfinite(value)) {
        luaL_error(L, "%s: expected a finite number", name);
    }
    double truncated = std::trunc(value);
    if (truncated >= -2147483648.0 && truncated <= 2147483647.0) {
        return static_cast<int32_t>(truncated);
    }
    double wrapped = std::fmod(truncated, 4294967296.0);
    if (wrapped < 0.0) {
        wrapped += 4294967296.0;
    }
    uint32_t bits = static_cast<uint32_t>(wrapped);
    return bits <= 0x7FFFFFFFu
               ? static_cast<int32_t>(bits)
               : static_cast<int32_t>(static_cast<int64_t>(bits) - 0x100000000LL);
}

// Phlox 1373: (float)(ThreadRandom.NextDouble() * mag). The push narrows to
// float, as the cast does.
int ll_frand(lua_State *L) {
    float mag = static_cast<float>(check_number(L, 1, "llFrand"));
    luaSL_pushfloat(L, random_unit() * static_cast<double>(mag));
    return 1;
}

// The 16 bytes of one key, from the operating system's CSPRNG. Phlox's
// UUID.Random() reinterprets Guid.NewGuid(), a version-4 GUID the OS CSPRNG
// draws (libopenmetaverse UUID.cs 1080-1084 at the pin), and a script's key
// is a secret — an HTTP-in token, a handshake nonce — so its bytes must not
// come from the stream above: that stream is one 64-bit state every script
// on the thread shares, and enough keys recovered it would predict every
// later key on the thread, other scripts' included. This call keeps no
// state, starts no thread and reads nothing outside this thread (D6). It
// returns false only when the system source fails; there is no weak
// fallback, because a predictable key is the defect it replaces.
bool os_random_bytes(uint8_t *bytes, size_t len) {
#if defined(_WIN32)
    // bcrypt's system-preferred RNG fills the caller's buffer. The one call
    // site passes its own 16-byte frame array and the constant 16. The
    // answer is an NTSTATUS, and BCRYPT_SUCCESS is the SDK's own test for
    // it, defined by bcrypt.h as (((NTSTATUS)(Status)) >= 0): a non-error
    // code compares at or above zero and a failure code is negative.
    // STATUS_SUCCESS says the same but <windows.h> does not declare it; it
    // lives in ntstatus.h, which neither this file nor bcrypt.h includes.
    return BCRYPT_SUCCESS(BCryptGenRandom(nullptr, bytes, static_cast<ULONG>(len),
                                          BCRYPT_USE_SYSTEM_PREFERRED_RNG));
#elif defined(__APPLE__)
    // arc4random_buf cannot fail and never falls back to a weak source.
    arc4random_buf(bytes, len);
    return true;
#else
    // getrandom(2) blocks until the system CSPRNG is initialised and may
    // answer short or with EINTR, so the loop runs to the full length.
    size_t done = 0;
    while (done < len) {
        ssize_t got = getrandom(bytes + done, len - done, 0);
        if (got < 0) {
            if (errno == EINTR) {
                continue;
            }
            return false;
        }
        done += static_cast<size_t>(got);
    }
    return true;
#endif
}

// Phlox 16024: UUID.Random().ToString(). The 16 bytes come from the OS
// CSPRNG above and carry a version-4 GUID's two fixed digits — the 15th
// character is '4' and the 20th is 8, 9, a or b — so a script that checks a
// key's version digit gets the pin's answer, outside the 8-4-4-4-12 shape
// alone. luaSL_pushuuidbytes takes the bytes in string order (the engine
// formats them byte by byte, llsl.cpp 51-74 of the pinned engine), so byte
// 6 carries the version nibble and byte 8 the variant nibble. The string a
// script sees through tostring or a cast is the lowercase 8-4-4-4-12 hex
// with dashes, as OpenMetaverse's UUID formats. The engine's own GenerateKey
// builtin is not the model: it fills its bytes from a test PRNG that its own
// comment marks "not a good CSPRNG" (lll.cpp 987-988), while the pin's model
// is Guid.NewGuid.
int ll_generate_key(lua_State *L) {
    uint8_t bytes[16] = {0};
    if (!os_random_bytes(bytes, sizeof(bytes))) {
        // The system random source failed. The script stops the way a bad
        // argument does; no key is pushed and no weak bytes are invented.
        luaL_error(L, "llGenerateKey: the operating system random source failed");
    }
    bytes[6] = static_cast<uint8_t>((bytes[6] & 0x0fU) | 0x40U);
    bytes[8] = static_cast<uint8_t>((bytes[8] & 0x3fU) | 0x80U);
    luaSL_pushuuidbytes(L, bytes);
    return 1;
}

// Phlox 18485-18488: ThreadRandom.Next over 0 .. max inclusive, or the
// negation of that over max .. 0 when max is negative. The bound is clamped
// so the Next argument stays inside int.
int iw_int_rand(lua_State *L) {
    int32_t max = check_int(L, 1, "iwIntRand");
    int64_t bound = max < 0 ? static_cast<int64_t>(-(static_cast<int64_t>(max))) + 1
                            : static_cast<int64_t>(max) + 1;
    if (bound > INT32_MAX) {
        bound = INT32_MAX;
    }
    int32_t value = static_cast<int32_t>(random_below(static_cast<uint32_t>(bound)));
    if (max < 0) {
        value = -value;
    }
    luaSL_pushinteger(L, value);
    return 1;
}

// Phlox 18490: equal bounds return that bound; reversed bounds swap; the
// form is new Random().Next(min, max + 1), inclusive of max. At max
// 2147483647 the + 1 wraps to int.MinValue and Random.Next throws
// ArgumentOutOfRangeException unless min is that same value, in which case
// it returns it. The throw stops the script; the row records Phlox's shout
// and the stopped script, and the host raises the script error that stops a
// Ferroan script the same way, with Ferroan's own wording.
int iw_int_rand_range(lua_State *L) {
    int32_t min = check_int(L, 1, "iwIntRandRange");
    int32_t max = check_int(L, 2, "iwIntRandRange");
    if (min == max) {
        luaSL_pushinteger(L, min);
        return 1;
    }
    if (max < min) {
        int32_t swap = min;
        min = max;
        max = swap;
    }
    // The int wrap of max + 1, defined: the unsigned sum, then the
    // two's-complement reading.
    uint32_t raised = static_cast<uint32_t>(max) + 1u;
    int32_t limit =
        raised <= 0x7FFFFFFFu
            ? static_cast<int32_t>(raised)
            : static_cast<int32_t>(static_cast<int64_t>(raised) - 0x100000000LL);
    if (static_cast<int64_t>(min) > static_cast<int64_t>(limit)) {
        // Random.Next's ArgumentOutOfRangeException, whose text the pin's
        // runtime supplies: 'minValue' cannot be greater than maxValue.
        luaL_error(L, "iwIntRandRange: 'minValue' cannot be greater than maxValue");
    }
    if (min == limit) {
        // Next(int.MinValue, int.MinValue) returns that bound. The only
        // pair that reaches this arm is (int.MinValue, int.MaxValue).
        luaSL_pushinteger(L, min);
        return 1;
    }
    uint32_t span = static_cast<uint32_t>(max) - static_cast<uint32_t>(min) + 1u;
    int32_t value = static_cast<int32_t>(static_cast<int64_t>(min) +
                                         static_cast<int64_t>(random_below(span)));
    luaSL_pushinteger(L, value);
    return 1;
}

// Phlox 18491: equal bounds return that bound; reversed bounds swap; the
// form is NextDouble() * (max - min) + min, narrowed to float by the push.
// The arguments are the floats the LSL call site passes, and the span is
// the float subtraction Phlox makes before the double product.
int iw_frand_range(lua_State *L) {
    float min = static_cast<float>(check_number(L, 1, "iwFrandRange"));
    float max = static_cast<float>(check_number(L, 2, "iwFrandRange"));
    if (min == max) {
        luaSL_pushfloat(L, min);
        return 1;
    }
    if (max < min) {
        float swap = min;
        min = max;
        max = swap;
    }
    float span = max - min;
    luaSL_pushfloat(L, random_unit() * static_cast<double>(span) + static_cast<double>(min));
    return 1;
}

void register_random(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_frand, "Frand");
        lua_rawsetfield(L, -2, "Frand");
        lua_pushcfunction(L, ll_generate_key, "GenerateKey");
        lua_rawsetfield(L, -2, "GenerateKey");
    }
    lua_pop(L, 1);
}
// The family's three `iw*` names, bound where the patched compiler imports
// them from and where the SLua scripts call the cut names (D124, D167):
// `iwIntRand`, `iwIntRandRange` and `iwFrandRange` are declared at
// slua-patch/ossl-builtins.txt 73-75, so register_ossl holds a placeholder
// for each until this entry goes in, the way register_hash_iw's does — the
// entry goes in before that call at all three sites.
void register_random_iw(lua_State *L) {
    lua_getglobal(L, "iw");
    if (!lua_istable(L, -1)) {
        lua_pop(L, 1);
        lua_newtable(L);
    }
    // The table stays on the stack while the entries go in; `lua_setglobal`
    // pops it last, so both paths leave the stack where they found it.
    pure_set(L, "IntRand", iw_int_rand);
    pure_set(L, "IntRandRange", iw_int_rand_range);
    pure_set(L, "FrandRange", iw_frand_range);
    pure_set(L, "iwIntRand", iw_int_rand);
    pure_set(L, "iwIntRandRange", iw_int_rand_range);
    pure_set(L, "iwFrandRange", iw_frand_range);
    lua_setglobal(L, "iw");
}

// The F1.6 family installs into both builtin tables and the `iw` table from
// this one setup (Q336's pattern), at the same three sites: the
// default-script run, the region start and the quanta sessions, so a
// scheduled script and a default script resolve the five the same way.
void populate_random(IEnvironment &, lua_State *L) {
    register_random(L, "ll");
    register_random(L, "llcompat");
    register_random_iw(L);
}

// ── The `ossl`, `iw` and `bot` tables (Q418 and Q548, D167) ────────────────
//
// The patched LSL compiler imports every `os*` call from `ossl`, every `iw*`
// call from `iw` and every `bot*` call from `bot`, each under its full name,
// so `osMatchString`, `iwMatchString` and `botSay` stay three entries in three
// tables. Until a function's own row binds it, every declared name answers
// with the placeholder below. One row of kOsslForms per declared signature,
// generated from slua-patch/ossl-builtins.txt by build.rs; the numbers are
// LSLIType values.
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

// The answer of a declared `os*`, `iw*` or `bot*` name no row has bound yet.
//
// An `os*` call first meets the gate's master switch, the check every gated
// OSSL function in Phlox makes first (OsslGate.cs 115-128): while it is off
// the call kills the script with the gate's text, the path ll_modpow takes
// for its kill. The per-function threat levels and Allow_ lines belong to
// each function's own row. `iw*` and `bot*` functions are not OSSL and pass
// no gate: none of the pin's 58 `bot*` bodies calls `OsslCheck`
// (LSLSystemAPI.cs 18558-22470), so the gate's switch must not stop one.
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
    if (std::strcmp(named.table, "ossl") == 0) {
        // A placeholder body calls the bare `OsslCheck()`, so the master
        // switch is the only gate it meets (Q418).
        if (const char *stop = ossl_master_stop(); stop != nullptr) {
            ossl_gate_stop_script(L, stop);
            return 0;
        }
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
    say_on_debug_channel(L, text.c_str());
    return push_lsl_default(L, form->ret);
}

// Creates `ossl`, `iw` and `bot` and gives every declared name the placeholder,
// once per name. A name a row has already bound in the table is kept. The name
// says OSSL because Q418 started it there; it has always covered the tables a
// patch routes a prefix to, and Q548 added `bot` the same way.
void register_ossl(lua_State *L) {
    for (const char *table : {"ossl", "iw", "bot"}) {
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

// ── The four regex calls of P4.F1.13 (Q347) ───────────────────────────────
//
// The entries marshal the documented signature and hand the call to Rust;
// the result, the shout and the stop come back as the status, the kind and
// the block. The two shouted texts are the pin's: `ScriptRegex.TimedOutMessage`
// (ScriptRegex.cs 23) and osRegexIsMatch's bare catch's wording
// (LSLSystemAPI.cs 12422), each under `ShoutError`'s `Script error: ` prefix
// on the debug channel (LSLSystemAPI.cs 658-662), spoken through this
// environment's own `ll.Say` the way the placeholder's shout is — an
// environment without one drops it.

// The two texts, past `ShoutError`'s prefix.
const char kRegexTimeoutShout[] = "Script error: regex timed out";
const char kRegexInvalidShout[] =
    "Script error: Possible invalid regular expression detected.";

// The say-and-push holder: the status, the integer result, the string block,
// the list block and the shout kind, on `regex_invoke`'s frame for the
// duration of the guarded call.
struct RegexResultHolder {
    int32_t status;
    int32_t int_value;
    uint8_t *str;
    size_t str_len;
    size_t str_cap;
    const FerroanRegexList *list;
    int32_t shout;
};

// The guarded say-and-push. The closure runs inside a protected call, so a
// refusal of any of its allocations — the shout's string, the result's table
// or one of its elements — is the VM's longjmp, caught by `regex_invoke`,
// and every Rust-owned block is released before the VM's own error is
// re-raised: the discipline `pure_invoke` holds for one push, over a whole
// answer. The shout goes first, as the pin raises it inside the call, and
// through this environment's `ll.Say`; a table without one drops it, as the
// quanta print record does.
int regex_result_entry(lua_State *L) {
    auto *holder = static_cast<RegexResultHolder *>(lua_touserdata(L, 1));
    if (holder->shout == FERROAN_REGEX_SHOUT_TIMEOUT ||
        holder->shout == FERROAN_REGEX_SHOUT_INVALID) {
        const char *text = holder->shout == FERROAN_REGEX_SHOUT_TIMEOUT
                               ? kRegexTimeoutShout
                               : kRegexInvalidShout;
        lua_getglobal(L, "ll");
        if (lua_istable(L, -1)) {
            lua_rawgetfield(L, -1, "Say");
            if (lua_isfunction(L, -1)) {
                luaSL_pushnativeinteger(L, kDebugChannel);
                lua_pushlstring(L, text, std::strlen(text));
                lua_call(L, 2, 0);
                lua_pop(L, 1); // the ll table; Say went into the call
            } else {
                lua_pop(L, 2); // the non-function and the ll table
            }
        } else {
            lua_pop(L, 1); // no ll table
        }
    }
    switch (holder->status) {
    case FERROAN_REGEX_OK_INT:
        luaSL_pushnativeinteger(L, holder->int_value);
        return 1;
    case FERROAN_REGEX_OK_STR:
        lua_pushlstring(L, reinterpret_cast<const char *>(holder->str), holder->str_len);
        return 1;
    case FERROAN_REGEX_OK_LIST: {
        const FerroanRegexList *list = holder->list;
        // The count fits an int: the engine's capture-record bound is 65,536
        // records and the list carries one entry per group per match, so the
        // guard is here for the cast, not for a reachable shape.
        if (list->element_count > static_cast<size_t>(INT32_MAX)) {
            luaL_error(L, "%s", "regex list past the index cap");
            return 0;
        }
        luaL_checkstack(L, 3, "regex list");
        lua_createtable(L, static_cast<int>(list->element_count), 0);
        for (size_t i = 0; i < list->element_count; i++) {
            const FerroanRegexElement &element = list->elements[i];
            if (element.tag == FERROAN_REGEX_LIST_INT) {
                // An int element is pushed the way the engine's own list
                // builders push one (luaSL_pushnativeinteger, llsl.cpp
                // 1374-1385), as `ll_json_2_list` does.
                luaSL_pushnativeinteger(L, element.int_value);
            } else {
                lua_pushlstring(L, element.str_len == 0
                                        ? ""
                                        : reinterpret_cast<const char *>(element.str),
                                element.str_len);
            }
            lua_rawseti(L, -2, static_cast<int32_t>(i + 1));
        }
        return 1;
    }
    default:
        return 0;
    }
}

// Calls one Rust regex entry and pushes the result. A kill marks the fault
// and raises its text — the `ll_modpow` path (Q336), widened for the regex
// row's variable text by `t_host_kill` above; an internal error raises the
// shim's own. The result and the shout ride one guarded call, and every
// Rust-owned block is released on the VM's refusal of it.
int regex_invoke(lua_State *L, int32_t func, const FerroanPureArgs &args) {
    int32_t int_result = 0;
    uint8_t *out = nullptr;
    size_t out_len = 0;
    size_t out_cap = 0;
    FerroanRegexList *list = nullptr;
    int32_t shout = FERROAN_REGEX_SHOUT_NONE;
    char err[512];
    err[0] = '\0';
    // The closure goes on before the Rust call, as `pure_invoke`'s does: its
    // own allocation is the VM's, and a refusal of it is a longjmp no C++
    // catch sees, so nothing Rust-owned may exist when it fires.
    int top = lua_gettop(L);
    lua_pushcfunction(L, regex_result_entry, "regex_result_entry");
    int32_t status = ferroan_regex_call(func, &args, &int_result, &out, &out_len, &out_cap,
                                        &list, &shout, err, sizeof(err));
    if (status == FERROAN_REGEX_KILL) {
        // The pin's uncaught exception or the gate's denial. Mark the fault
        // first so the engine keeps it (Script.cpp setLuaFaultFromStatus does
        // not clobber an existing fault), then unwind with the same text.
        t_host_kill = err[0] != '\0' ? err : "regex call failed";
        Script *script = Script::fromLuaState(L);
        if (script != nullptr) {
            script->setFault(Luau::Executor::FaultKind::Unknown, t_host_kill.c_str());
        }
        lua_settop(L, top);
        luaL_error(L, "%s", t_host_kill.c_str());
        return 0;
    }
    if (status == FERROAN_REGEX_INTERNAL) {
        lua_settop(L, top);
        luaL_error(L, "%s", err[0] != '\0' ? err : "regex call failed");
        return 0;
    }
    RegexResultHolder holder{status, int_result, out, out_len, out_cap, list, shout};
    lua_pushlightuserdata(L, &holder);
    int pushed = lua_pcall(L, 1, 1, 0);
    if (pushed == 0) {
        // The Lua values own their copies; the blocks are free.
        if (status == FERROAN_REGEX_OK_STR) {
            ferroan_pure_free_string(out, out_len, out_cap);
        } else if (status == FERROAN_REGEX_OK_LIST) {
            ferroan_regex_list_free(list);
        }
        return 1;
    }
    // The refusal left the VM's error object on the stack. Read its text,
    // drop it, free the blocks, and re-raise the VM's own error, so the
    // script dies as the engine's memory error kills it and not as a new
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
    if (status == FERROAN_REGEX_OK_STR) {
        ferroan_pure_free_string(out, out_len, out_cap);
    } else if (status == FERROAN_REGEX_OK_LIST) {
        ferroan_regex_list_free(list);
    }
    luaL_error(L, "%s", msg[0] != '\0' ? msg : "regex result push failed");
    return 0;
}

// One entry per LSL function, each marshalling its documented signature. The
// ids match `REGEX_*` in executor.rs.

int os_match_string(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t pattern_len = 0;
    args.str[1] = pure_string(L, 2, &pattern_len);
    args.str_len[1] = pattern_len;
    args.str_count = 2;
    args.ints[0] = pure_int(L, 3);
    args.int_count = 1;
    return regex_invoke(L, FERROAN_REGEX_OS_MATCH_STRING, args);
}

int os_regex_is_match(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t pattern_len = 0;
    args.str[1] = pure_string(L, 2, &pattern_len);
    args.str_len[1] = pattern_len;
    args.str_count = 2;
    return regex_invoke(L, FERROAN_REGEX_OS_REGEX_IS_MATCH, args);
}

int os_replace_string(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t pattern_len = 0;
    args.str[1] = pure_string(L, 2, &pattern_len);
    args.str_len[1] = pattern_len;
    size_t replace_len = 0;
    args.str[2] = pure_string(L, 3, &replace_len);
    args.str_len[2] = replace_len;
    args.str_count = 3;
    args.ints[0] = pure_int(L, 4);
    args.ints[1] = pure_int(L, 5);
    args.int_count = 2;
    return regex_invoke(L, FERROAN_REGEX_OS_REPLACE_STRING, args);
}

int iw_match_string(lua_State *L) {
    FerroanPureArgs args{};
    size_t len = 0;
    args.str[0] = pure_string(L, 1, &len);
    args.str_len[0] = len;
    size_t pattern_len = 0;
    args.str[1] = pure_string(L, 2, &pattern_len);
    args.str_len[1] = pattern_len;
    args.str_count = 2;
    args.ints[0] = pure_int(L, 3);
    args.int_count = 1;
    return regex_invoke(L, FERROAN_REGEX_IW_MATCH_STRING, args);
}

// Binds the four under their full names in the two tables the patched
// compiler imports them from (Q418, D167): `ossl.osMatchString`,
// `ossl.osRegexIsMatch`, `ossl.osReplaceString` and `iw.iwMatchString`. No
// cut name is bound — Q418's routing test holds `ossl.MatchString` and
// `iw.MatchString` nil. This runs after `register_ossl` at the same three
// sites, so the four replace their placeholders there.
void register_regex(lua_State *L) {
    lua_getglobal(L, "ossl");
    if (lua_istable(L, -1)) {
        pure_set(L, "osMatchString", os_match_string);
        pure_set(L, "osRegexIsMatch", os_regex_is_match);
        pure_set(L, "osReplaceString", os_replace_string);
    }
    lua_pop(L, 1);
    lua_getglobal(L, "iw");
    if (lua_istable(L, -1)) {
        pure_set(L, "iwMatchString", iw_match_string);
    }
    lua_pop(L, 1);
}

// ── The format strings of P4.F1.13b (Q348) ─────────────────────────────────
//
// `osFormatString` (`LSLSystemAPI.cs` 12324-12327) and `iwFormatString`
// (15733-15766). The logic is Rust: the composite format port in
// `ferroan-format` for the os body, the replacement walk in
// `functions::formatstrings` for the iw body; the entries below marshal the
// format text and the member list and turn the answers into the push, the
// kill, the over-limit shout and the sleep the pin produces. The structs
// mirror the Rust ones field for field, and the statuses and tags are the
// `FORMAT_*` constants of executor.rs.
//
// A kill is the pin's throw: the gate's denial or the `FormatException`
// message, carried in `err` by `FERROAN_FORMAT_KILL`. The binding marks the
// fault first so the engine keeps it (the `ll_modpow` order), raises the
// same text, and `handler_killed` reads it back through `t_format_kill`;
// the region pair reports the kill as its own code and the host speaks the
// pin's shout with the message (Q336's path). A Ferroan bound — the member
// list past `script.format-bytes`, a text the boundary cannot transcode, a
// format limit — raises a plain fault with its text, the way the JSON and
// replace refusals answer.

/// Mirrors `FerroanFormatMember` in executor.rs. `tag` is one of the
/// `FERROAN_FORMAT_MEMBER_*` values, `str_ptr`/`str_len` the text of a
/// `FERROAN_FORMAT_MEMBER_TEXT` member (null only with a zero length),
/// `int_value` the integer of a `FERROAN_FORMAT_MEMBER_INT` member and
/// `float_bits` the raw f32 bits of the numeric members: one for SINGLE,
/// three in order for VECTOR, four in order for QUATERNION. The bytes live
/// for the call.
struct FerroanFormatMember {
    uint8_t tag;
    const uint8_t *str_ptr;
    size_t str_len;
    int32_t int_value;
    uint32_t float_bits[4];
};

/// Mirrors `FerroanFormatOut` in executor.rs: the result block the entry
/// writes (a heap block the shim frees with `ferroan_format_free_string`
/// after the push copied the bytes), the over-limit flag and the call's last
/// sleep in milliseconds, `-1` for none.
struct FerroanFormatOut {
    uint8_t *result_ptr;
    size_t result_len;
    size_t result_cap;
    int32_t over_limit;
    int32_t sleep_ms;
};

static_assert(sizeof(FerroanFormatMember) == 48, "the entries charge mirrors the block size");
static_assert(sizeof(FerroanFormatOut) == 32, "the out block matches the Rust struct");

/// The bodies `ferroan_format_call` runs, matching `FORMAT_OS`/`FORMAT_IW`
/// in executor.rs.
enum : int32_t {
    FERROAN_FORMAT_OS = 0,
    FERROAN_FORMAT_IW = 1,
};

/// The member tags, matching `FORMAT_MEMBER_*` in executor.rs.
enum : int32_t {
    FERROAN_FORMAT_MEMBER_TEXT = 0,
    FERROAN_FORMAT_MEMBER_INT = 1,
    FERROAN_FORMAT_MEMBER_SINGLE = 2,
    FERROAN_FORMAT_MEMBER_VECTOR = 3,
    FERROAN_FORMAT_MEMBER_QUATERNION = 4,
};

/// The statuses the entries return, matching `FORMAT_*` in executor.rs. `1`
/// is unused: the pure entries spend it on a string-status result, and the
/// format entries name their block through `FerroanFormatOut`.
enum : int32_t {
    FERROAN_FORMAT_OK = 0,
    FERROAN_FORMAT_THROW = 2,
    FERROAN_FORMAT_INTERNAL = 3,
    FERROAN_FORMAT_KILL = 4,
};

extern "C" {
/// One format body. The Rust side reads the format text and the member
/// blocks for the duration of the call and writes the answer through `out`;
/// a kill or a refusal carries its text in `err`. A null pointer is only
/// passed with a zero length or count.
int32_t ferroan_format_call(int32_t func, const uint8_t *format, size_t format_len,
                            const FerroanFormatMember *members, int32_t member_count,
                            FerroanFormatOut *out, char *err, size_t err_cap);
/// Frees a result block a format call wrote. A null pointer does nothing.
void ferroan_format_free_string(uint8_t *ptr, size_t len, size_t cap);
/// The call's charge check (docs/LIMITS.md, script.format-bytes): returns 1
/// when `entries` member blocks carrying `text` bytes of texts between them
/// stay inside the budget, 0 when they do not — the `script.format-bytes`
/// refusal is reported before the 0 comes back, so the marshalling's
/// readout exists at the site that would allocate.
int32_t ferroan_format_entries_ok(uint64_t entries, uint64_t text_bytes);
/// Writes the over-limit shout text into `out` (the capacity includes the
/// trailing NUL): returns 0 when it fits, `-1` when it does not and nothing
/// was written. The text has the one source the port keeps it in
/// (`IW_FORMAT_OVER_LIMIT_SHOUT` in executor.rs).
int32_t ferroan_format_over_limit_shout(char *out, size_t cap);
}

// Releases the marshalling before a raise. `luaL_error` is the VM's longjmp
// and skips destructors, so the file's order — nothing heap-owning alive
// across a longjmp the shim does not control, `pure_invoke`'s comment —
// releases the vector's buffer and the rendered texts here, at the two
// points this binding controls: the budget's refusal and every raise after
// the Rust call has read the marshalling. The marshal's own raising calls
// (a wrong-typed element, the cast's memory refusal) are the JSON marshal's
// pre-existing class and stay with it.
void release_format_marshalling(std::vector<FerroanFormatMember> &members,
                                std::deque<std::string> &rendered) {
    members = std::vector<FerroanFormatMember>{};
    rendered = std::deque<std::string>{};
}

// A protected call's refusal left the VM's error object on the stack. Read
// its text, restore the stack, free the block — the release the longjmp
// would skip, and with it the in-flight charge — and re-raise the VM's own
// error, so the script dies as the engine's memory error kills it and not
// as a new failure of the shim's.
[[noreturn]] void raise_format_refusal(lua_State *L, int top, const FerroanFormatOut &out,
                                       const char *fallback) {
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
    ferroan_format_free_string(out.result_ptr, out.result_len, out.result_cap);
    luaL_error(L, "%s", msg[0] != '\0' ? msg : fallback);
}

// Read the member list into the flat blocks the Rust call takes. A missing
// or nil list is empty — an LSL call always carries one, and an SLua call
// that passes none gets the empty-list answer. A non-table is the caller's
// error to raise. A key renders through the engine's cast into `rendered`,
// whose deque keeps the bytes alive: the cast's text is a new string the
// stack no longer references, and a slot may point into it for the whole
// call. A deque reference stays valid when later elements are added.
//
// The charge starts at the format text's own bytes, which join the member
// blocks and texts against `script.format-bytes`; `format_len` rides in so
// the two sides charge the same call. Returns false when the charge passes
// the budget (docs/LIMITS.md): the refusal is reported by
// ferroan_format_entries_ok before the false comes back, and the caller
// answers it without handing the list to Rust.
bool marshal_format_members(lua_State *L, int index, size_t format_len,
                            std::vector<FerroanFormatMember> &out, std::deque<std::string> &rendered) {
    if (lua_isnoneornil(L, index)) {
        return true;
    }
    luaL_checktype(L, index, LUA_TTABLE);
    int len = lua_objlen(L, index);
    if (len <= 0) {
        return true;
    }
    uint64_t text = static_cast<uint64_t>(format_len);
    if (!ferroan_format_entries_ok(static_cast<uint64_t>(len), text)) {
        return false;
    }
    out.resize(static_cast<size_t>(len));
    luaL_checkstack(L, 4, "format members");
    for (int i = 0; i < len; i++) {
        lua_rawgeti(L, index, i + 1);
        uint8_t type = luaSL_lsl_type(L, -1);
        FerroanFormatMember slot = {};
        // Whether this element's charge already ran in the case body (the
        // key/list cast path charges before its copy) and whether that charge
        // crossed the budget; both settle at the loop tail, after the pop, so
        // the stack stays balanced on either answer.
        bool charged = false;
        bool refuse = false;
        switch (type) {
        case static_cast<uint8_t>(LSLIType::LST_INTEGER): {
            lua_Integer value = lua_tointegerx(L, -1, nullptr);
            slot.tag = FERROAN_FORMAT_MEMBER_INT;
            slot.int_value = static_cast<int32_t>(value);
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_FLOATINGPOINT): {
            // The VM stores an LSL float as one f32 widened to a lua_Number;
            // narrowing back is exact.
            double value = lua_tonumberx(L, -1, nullptr);
            float narrow = static_cast<float>(value);
            std::memcpy(&slot.float_bits[0], &narrow, sizeof(float));
            slot.tag = FERROAN_FORMAT_MEMBER_SINGLE;
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_STRING): {
            size_t str_len = 0;
            const char *str = lua_tolstring(L, -1, &str_len);
            slot.tag = FERROAN_FORMAT_MEMBER_TEXT;
            slot.str_ptr = reinterpret_cast<const uint8_t *>(str);
            slot.str_len = str_len;
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_VECTOR): {
            const float *vector = luaL_checkvector(L, -1);
            slot.tag = FERROAN_FORMAT_MEMBER_VECTOR;
            for (int k = 0; k < 3; k++) {
                std::memcpy(&slot.float_bits[k], &vector[k], sizeof(float));
            }
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_QUATERNION): {
            const float *quaternion = luaSL_checkquaternion(L, -1);
            slot.tag = FERROAN_FORMAT_MEMBER_QUATERNION;
            for (int k = 0; k < 4; k++) {
                std::memcpy(&slot.float_bits[k], &quaternion[k], sizeof(float));
            }
            break;
        }
        case static_cast<uint8_t>(LSLIType::LST_KEY):
        case static_cast<uint8_t>(LSLIType::LST_LIST):
        case static_cast<uint8_t>(LSLIType::LST_ERROR): {
            // Phlox's lists hold keys as strings (16128-16129): the cast
            // renders the element's text and the format bodies see that
            // string. A failed cast answers the engine helper's default, ""
            // (lll.cpp 187-190), as the JSON cast does. The cast consumes
            // the element and leaves its result on the stack, which the pop
            // below removes in either case. The charge runs before the copy:
            // the element's text joins the running total and the budget
            // answers before the text enters `rendered`, so a refused call
            // leaves the deque holding nothing the refusal passed — this
            // loop's one copy is made only after every check on it.
            size_t str_len = 0;
            const char *str = cast_to_string(L, &str_len);
            slot.tag = FERROAN_FORMAT_MEMBER_TEXT;
            if (str != nullptr) {
                charged = true;
                uint64_t next = text + str_len;
                if (!ferroan_format_entries_ok(static_cast<uint64_t>(len), next)) {
                    refuse = true;
                } else {
                    text = next;
                    rendered.emplace_back(str, str_len);
                    const std::string &kept = rendered.back();
                    slot.str_ptr = reinterpret_cast<const uint8_t *>(kept.data());
                    slot.str_len = kept.size();
                }
            }
            break;
        }
        default:
            // LST_NULL, and any kind the switch cannot name: the pin renders
            // a null member as the empty string (.NET `string.Format` writes
            // null as ""), and Phlox's lists hold no kind the bodies cannot
            // read.
            slot.tag = FERROAN_FORMAT_MEMBER_TEXT;
            break;
        }
        lua_pop(L, 1);
        if (refuse) {
            return false;
        }
        if (!charged && slot.str_len != 0) {
            text += slot.str_len;
            if (!ferroan_format_entries_ok(static_cast<uint64_t>(len), text)) {
                return false;
            }
        }
        out[static_cast<size_t>(i)] = slot;
    }
    return true;
}

// The shared body of the two bindings: read the format and the member list,
// run the Rust entry, and answer the pin's shapes — the result push through
// the guarded push, the kill with the fault marked first (the `ll_modpow`
// order, so the engine keeps the text and `handler_killed` reads it back),
// the over-limit shout through this environment's own `ll.Say` on
// DEBUG_CHANNEL (the placeholder's shout path; an environment without one
// drops it), and the call's last sleep set on the script — the pin's
// `ScriptSleep` (241-250) replaces `NextWakeup`, so this sets the sleep the
// way `llSleep`'s binding writes it, without the add.
int format_invoke(lua_State *L, int32_t func) {
    const char *name = func == FERROAN_FORMAT_OS ? "osFormatString" : "iwFormatString";
    if (lua_type(L, 1) != LUA_TSTRING) {
        luaL_error(L, "%s: expected a string format", name);
    }
    size_t format_len = 0;
    const char *format = lua_tolstring(L, 1, &format_len);
    if (format == nullptr || format_len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        luaL_error(L, "%s: format is not a usable string", name);
    }
    // The closure goes on before the marshalling, not merely before the Rust
    // call: the VM can refuse the push with LUA_ERRMEM — the closure's own
    // allocation runs the script's `beforeallocate` check (luaF_newCclosure
    // through luaM_newgco_, lfunc.cpp 166-168, lmem.cpp 725-729) and the
    // debug name's interning runs the same refusal (lstring.cpp 201-206) —
    // and that refusal is the VM's longjmp, which skips C++ destructors. The
    // marshalled containers below are heap-owning, so the push has to fire
    // while only Lua stack values are live. The member list is read by
    // absolute index 2, so the earlier push does not disturb it; the
    // marshal's own raising calls — the JSON class recorded in
    // docs/found/Q348.md — cross only the closure, a GC object the VM owns;
    // and the stack is back at the closure by the result push, the marshal
    // and the shout path both being net-zero on it. `top` stays the height
    // found before the push, so the refusal helper's restore is unchanged.
    int top = lua_gettop(L);
    lua_pushcfunction(L, pure_push_entry, "pure_push_entry");
    std::vector<FerroanFormatMember> members;
    std::deque<std::string> rendered;
    if (!marshal_format_members(L, 2, format_len, members, rendered)) {
        // The budget refused the call; the refusal is reported in the
        // marshalling. A plain fault: the pin builds its lists with no cap.
        // The half-marshalled containers are released before the raise: the
        // longjmp would skip their destructors.
        release_format_marshalling(members, rendered);
        luaL_error(L, "%s: the call is over the script.format-bytes budget", name);
        return 0;
    }
    FerroanFormatOut out = {};
    char err[512];
    err[0] = '\0';
    int32_t status = ferroan_format_call(
        func, reinterpret_cast<const uint8_t *>(format), format_len,
        members.empty() ? nullptr : members.data(), static_cast<int32_t>(members.size()), &out, err,
        sizeof(err));
    // The call has read the marshalling, and every path below raises or runs
    // a VM call the memory limit can refuse — so the containers go here:
    // nothing heap-owning stays alive across a longjmp the shim does not
    // control.
    release_format_marshalling(members, rendered);
    if (status == FERROAN_FORMAT_KILL) {
        // The pin's throw: mark the fault first so the engine keeps it
        // (Script.cpp setLuaFaultFromStatus does not clobber an existing
        // fault), set the kill marker, then raise the same text. The engine's
        // `luaL_error` is a void longjmp (lualib.h 7).
        t_format_kill.assign(err);
        Script *script = Script::fromLuaState(L);
        if (script != nullptr) {
            script->setFault(Luau::Executor::FaultKind::Unknown, err);
        }
        luaL_error(L, "%s", err[0] != '\0' ? err : name);
        return 0;
    }
    if (status != FERROAN_FORMAT_OK) {
        luaL_error(L, "%s", err[0] != '\0' ? err : name);
        return 0;
    }
    if (out.over_limit != 0) {
        // The iw over-limit path (15751-15754): `LSLError` shouts on
        // DEBUG_CHANNEL (277, 658-662) and `ChatSleep` writes its 15, which
        // the Rust side answers as the call's last sleep. The shout goes
        // before the result push, the way the pin's runs inside the call,
        // and protected the way the push is: the call frame is the VM's
        // allocation, a memory refusal at the script's limit is a longjmp,
        // and the result block plus its in-flight charge must not outlive
        // the call — so a refused shout frees the block and re-raises the
        // VM's own error.
        char shout[512];
        if (ferroan_format_over_limit_shout(shout, sizeof(shout)) == 0) {
            lua_getglobal(L, "ll");
            if (lua_istable(L, -1)) {
                lua_rawgetfield(L, -1, "Say");
                if (lua_isfunction(L, -1)) {
                    luaSL_pushnativeinteger(L, kDebugChannel);
                    lua_pushlstring(L, shout, std::strlen(shout));
                    int shouted = lua_pcall(L, 2, 0, 0);
                    if (shouted != 0) {
                        raise_format_refusal(L, top, out, "format over-limit shout failed");
                    }
                } else {
                    lua_pop(L, 1);
                }
            }
            lua_pop(L, 1);
        }
    }
    if (out.sleep_ms >= 0) {
        Script *script = Script::fromLuaState(L);
        if (script != nullptr) {
            script->setSleep(static_cast<float>(out.sleep_ms) / 1000.0f);
            // The call's sleep is one the host glue wrote for the script
            // (Q630a). A zero-millisecond answer writes no sleep and marks
            // nothing.
            if (out.sleep_ms > 0) {
                mark_host_sleep(script);
            }
        }
    }
    // The result push runs inside a protected call, the way `pure_invoke`
    // runs it: a result larger than the script's whole memory limit is
    // refused before it is copied, and the block is freed on the refusal too
    // so nothing Rust-owned outlives the call.
    PurePushBlock block{out.result_ptr, out.result_len, out.result_cap};
    lua_pushlightuserdata(L, &block);
    int pushed = lua_pcall(L, 1, 1, 0);
    if (pushed == 0) {
        // The Lua string owns its own copy; the block is free.
        ferroan_format_free_string(out.result_ptr, out.result_len, out.result_cap);
        return 1;
    }
    // The refusal left the VM's error object on the stack. The helper reads
    // its text, restores the stack, frees the block — the release the
    // longjmp would skip — and re-raises the VM's own error, so the script
    // dies as the engine's memory error kills it and not as a new failure of
    // the shim's.
    raise_format_refusal(L, top, out, "format result push failed");
    return 0;
}

int format_os_string(lua_State *L) {
    return format_invoke(L, FERROAN_FORMAT_OS);
}

int format_iw_string(lua_State *L) {
    return format_invoke(L, FERROAN_FORMAT_IW);
}

// Binds the two bodies at the three populate sites, beside the placeholder
// installation: `osFormatString` on `ossl` under its full name (the compiler
// imports every `os*` call under the full name, D167), and `iwFormatString`
// on `iw` under both the cut name and the full name, the way `register_iw`
// binds the four string functions. `register_ossl` keeps a name a row has
// bound, so this runs before it and the placeholder never overwrites the
// body. Both tables are made when missing, as `register_ossl` makes them.
void register_formatstrings(lua_State *L) {
    for (const char *table : {"ossl", "iw"}) {
        lua_getglobal(L, table);
        bool missing = !lua_istable(L, -1);
        lua_pop(L, 1);
        if (missing) {
            lua_createtable(L, 0, 0);
            lua_setglobal(L, table);
        }
    }
    lua_getglobal(L, "ossl");
    lua_pushcfunction(L, format_os_string, "osFormatString");
    lua_rawsetfield(L, -2, "osFormatString");
    lua_pop(L, 1);
    lua_getglobal(L, "iw");
    pure_set(L, "FormatString", format_iw_string);
    pure_set(L, "iwFormatString", format_iw_string);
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

// ── The list accessors (P4.F2.1, Q354) ─────────────────────────────────────

// Phlox at Pin10 7dbaf74dd6 states the eight in LSLSystemAPI.cs:
// `llGetListLength` (16050), the six getters `llList2Integer`, `llList2Float`,
// `llList2String`, `llList2Key`, `llList2Vector` and `llList2Rot`
// (16056-16095), and `llGetListEntryType` (16119-16135), reading their
// elements through LSLList.cs's typed getters (345-463). The engine declares
// all eight in its builtins data and implements all eight with behaviour of
// its own (VM/src/lll.cpp 159-318, the table at 849-878): its `List2Vector`
// and `List2Rot` do not read a string element at all ("This accessor does
// NOT auto-cast!", lll.cpp 271 and 294), its `GetListEntryType` pushes the
// stored type code rather than the value's LSL type (lll.cpp 302-318), its
// string casts run through `strtoul` and `atof` (llsl.cpp) where the pin's
// `Encoding.CastToInt`/`CastToFloat` grammars differ, and its `List2Key`
// rejects an uncompressed UUID in SLua mode (lll.cpp 230-254). As the Q336
// integer family does, the replacements below state the pin's rule itself,
// and the value conversions the pin runs go through the D123 shim's eight
// named list-access entries — declared below, mirroring executor.rs's own
// exports — to the Rust ports in functions/net.rs: `Encoding.cs` 45-118 for
// the two casts, 128-164 for the `Fixed` texts, 172-227 for the two tuple
// parses, and the UUID test `llGetListEntryType` reads — so one
// implementation answers every caller. The entries are named symbols and not
// ids in `ferroan_pure_call`'s generated dispatch because the pure grammar
// has no slot for what they answer — a float's bits, a parsed tuple's
// components — and a missing symbol is a link error, so the two mirrors
// cannot drift.
//
// A list is a table whose elements are the LSL world's typed values (llsl.h,
// LSLIType); the raw API reads an element exactly, the way the engine's own
// builtins copy one with `setobj`. A negative index has the length added
// once (the pin's rule at every getter), and the sum of a negative index and
// a non-negative length cannot overflow. The length comes from the table the
// script already holds, and the engine's memory limit (128 KiB, Executor.h
// 24) bounds what a script can build, so every read below is in bounds.
//
// A key element needs one note. Phlox has no UUID type: the compiler gives
// every destination but int, float, vector, rotation and list the string cast
// (GenVisitor.cs 695-700 — `(key)x` emits `SCast`), so the pin's lists hold a
// key as the string the script wrote, and `llList2Key` returns a string
// element as it is (LSLSystemAPI.cs 16074-16082). The engine's `(key)` cast
// runs `lsl.cast` (LSLCompiler.cpp 989), which compresses a valid UUID string
// to its sixteen bytes (llsl.cpp 1231-1252). The handlers read a key element
// the way the pin reads its string: the stored text, or the engine's own
// dashed expansion of a compressed key — the "%02x" groups and dashes
// `uuid_bytes_to_str` writes (llsl.cpp 51-74), the same expansion the
// engine's string casts use, and the one Q356's element text applies. The
// compressed form holds bytes, not the text: a key the script wrote in a
// form the engine compresses and re-expands differently — 32 hex digits
// without dashes, or upper-case — reads back dashed (lower-cased) here and
// undashed (upper-cased) at the pin; no recording reaches those shapes, and
// docs/found/Q354.md records the class.
//
// The entry-type codes the pin answers (SlConst.cs 409-415: TYPE_INVALID 0,
// TYPE_INTEGER 1, TYPE_FLOAT 2, TYPE_STRING 3, TYPE_KEY 4, TYPE_VECTOR 5,
// TYPE_ROTATION 6) are the engine's own LSLIType codes for the first seven
// (llsl.h 7-14), which is why the stored-code native reads as it does for
// the typed values and differs only where the pin reads a value's content:
// a string that parses as a UUID, and the types a script cannot build.

// The eight named list-access entries of P4.F2.1, mirroring the
// `ferroan_list_*` exports in executor.rs. Each is the D123 boundary for one
// conversion the pin runs on a list element; the statuses are the pure call's
// own, and a string answer is a block `ferroan_pure_free_string` frees. A
// missing symbol is a link error, so the two mirrors cannot drift the way an
// id table can.
extern "C" {
/// `Encoding.CastToInt` over one element's text: `FERROAN_PURE_OK_INT` with
/// the integer in `int_result`, or `FERROAN_PURE_THROW` with the pin's
/// uncaught `FormatException` text in `err`.
int32_t ferroan_list_cast_to_int(const uint8_t *text, size_t text_len, int32_t *int_result,
                                 char *err, size_t err_cap);
/// `Encoding.CastToFloat` over one element's text: always
/// `FERROAN_PURE_OK_INT`, the answer in the float's IEEE-754 bits in
/// `int_result`.
int32_t ferroan_list_cast_to_float(const uint8_t *text, size_t text_len, int32_t *int_result,
                                   char *err, size_t err_cap);
/// The pin's `UUID.TryParse` test over one element's text: always
/// `FERROAN_PURE_OK_INT`, 1 in `int_result` when the text parses.
int32_t ferroan_list_is_uuid_text(const uint8_t *text, size_t text_len, int32_t *int_result,
                                  char *err, size_t err_cap);
/// `Encoding.Fixed`'s float form: `FERROAN_PURE_OK_STR` with the six-digit
/// text as a block to free with `ferroan_pure_free_string`.
int32_t ferroan_list_fixed_six(float value, uint8_t **out, size_t *out_len, size_t *out_cap,
                               char *err, size_t err_cap);
/// The vector's `<x, y, z>` six-digit text: as `ferroan_list_fixed_six`.
int32_t ferroan_list_vector_text(float x, float y, float z, uint8_t **out, size_t *out_len,
                                 size_t *out_cap, char *err, size_t err_cap);
/// The rotation's `<x, y, z, w>` six-digit text: as `ferroan_list_fixed_six`.
int32_t ferroan_list_quaternion_text(float x, float y, float z, float w, uint8_t **out,
                                     size_t *out_len, size_t *out_cap, char *err,
                                     size_t err_cap);
/// `Encoding.TryParseLslVector`: always `FERROAN_PURE_OK_INT`, 1 in `parsed`
/// when the text parses and the three components in `components`; 0 and
/// zeroes when it does not.
int32_t ferroan_list_parse_vector(const uint8_t *text, size_t text_len, int32_t *parsed,
                                  float *components, char *err, size_t err_cap);
/// `Encoding.TryParseLslRotation`: as `ferroan_list_parse_vector`, with four
/// components.
int32_t ferroan_list_parse_rotation(const uint8_t *text, size_t text_len, int32_t *parsed,
                                    float *components, char *err, size_t err_cap);
}

// The float half of the bit reading: the IEEE-754 bits the float cast's
// entry answers come back to a float. `memcpy` is the C++17 spelling of
// `std::bit_cast`, and it reads the platform's own order, which is what the
// Rust side wrote with `to_bits`.
float float_from_bits(int32_t bits) {
    uint32_t value = static_cast<uint32_t>(bits);
    float f = 0.0f;
    std::memcpy(&f, &value, sizeof(f));
    return f;
}

// Calls one of the three text entries — the two casts and the UUID test —
// and answers the integer it wrote. A throw or an internal error raises the
// entry's text, which stops the script the way the pin's exception stops it;
// an integer answer owns no block, so nothing Rust-owned exists across the
// raise. The entry is a named export above: a wrong argument shape is a
// compile error here and a missing symbol a link error.
int32_t list_text_int(lua_State *L,
                      int32_t (*entry)(const uint8_t *, size_t, int32_t *, char *, size_t),
                      const uint8_t *text, size_t text_len, const char *failure) {
    int32_t value = 0;
    char err[512];
    err[0] = '\0';
    int32_t status = entry(text, text_len, &value, err, sizeof(err));
    if (status == FERROAN_PURE_OK_INT) {
        return value;
    }
    luaL_error(L, "%s", err[0] != '\0' ? err : failure);
    return 0;
}

// Calls one of the two tuple-parse entries and answers whether the text
// parsed, the components in `out` as the platform's own floats. The entry
// zeroes the slots it does not fill, so a refused parse leaves the caller's
// typed zero behind and the raise contract is `list_text_int`'s.
bool list_parse(lua_State *L,
                int32_t (*entry)(const uint8_t *, size_t, int32_t *, float *, char *, size_t),
                const uint8_t *text, size_t text_len, float *out) {
    int32_t parsed = 0;
    char err[512];
    err[0] = '\0';
    int32_t status = entry(text, text_len, &parsed, out, err, sizeof(err));
    if (status == FERROAN_PURE_OK_INT) {
        return parsed != 0;
    }
    luaL_error(L, "%s", err[0] != '\0' ? err : "list access failed");
    return false;
}

// Calls one of the three text entries and pushes its answer, mirroring
// `pure_invoke`'s string branch: the push closure goes on before the Rust
// call (its allocation is the VM's, and a refused closure push must leave no
// block behind), the push itself runs inside a protected call, and a refusal
// frees the block and re-raises the VM's own error so the script dies as the
// engine's memory error kills it. The entries answer a string or raise a
// text; no other status can reach a list handler, and any non-string status
// raises the entry's text. No arena is held across the call — these entries
// take no list argument — so there is nothing to drain. Returns 1 or raises;
// the element the handler read stays below everything this pushes, so the
// borrowed element text cannot be collected across the call.
template <typename Entry>
int list_text_push(lua_State *L, Entry entry) {
    uint8_t *out = nullptr;
    size_t out_len = 0;
    size_t out_cap = 0;
    char err[512];
    err[0] = '\0';
    int top = lua_gettop(L);
    lua_pushcfunction(L, pure_push_entry, "pure_push_entry");
    int32_t status = entry(&out, &out_len, &out_cap, err, sizeof(err));
    if (status != FERROAN_PURE_OK_STR) {
        // The stack goes back where it was found, and the entry's text stops
        // the script.
        lua_settop(L, top);
        luaL_error(L, "%s", err[0] != '\0' ? err : "list access failed");
        return 0;
    }
    // The push runs inside a protected call: a result larger than the
    // script's whole memory limit is refused before it is copied, and the
    // refusal is the VM's longjmp, which would otherwise skip the release
    // below.
    PurePushBlock block{out, out_len, out_cap};
    lua_pushlightuserdata(L, &block);
    int pushed = lua_pcall(L, 1, 1, 0);
    if (pushed == 0) {
        // The Lua string owns its own copy; the block is free.
        ferroan_pure_free_string(out, out_len, out_cap);
        return 1;
    }
    // The refusal left the VM's error object on the stack. Read its text,
    // drop it, free the block, and re-raise the VM's own error, so the
    // script dies as the engine's memory error kills it and not as a new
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
    luaL_error(L, "%s", msg[0] != '\0' ? msg : "list result push failed");
    return 0;
}

// The element text as borrowed storage: a pointer and a length the caller
// keeps on its own frame or borrows from the VM — never a heap buffer this
// code owns. A raise is a longjmp past the C++ frames and never runs the
// destructors of the locals it passes, so a `std::string` copy of the
// element would leak its buffer on the FormatException stop, once per
// killed script; the Q341 handlers pass `pure_string`'s pointer the same
// way, and the key's text form borrows for the same reason. A compressed
// key lands in the caller's 37-byte dashed buffer, and an uncompressed one
// borrows the VM's stored text.
struct lsl_text {
    const uint8_t *data;
    size_t len;
};

// A key element as the text the pin's string would carry: the engine's
// dashed expansion of a compressed key, or the stored text of an
// uncompressed one. `luaSL_checkuuid` returns the stored bytes and says
// which form the value holds (llsl.cpp 1284-1300). The sixteen-byte read of
// a compressed key is bounded by the engine's own construction rather than
// by a length this code can check: every call that passes `compressed` as
// true passes `UUID_BYTES` (16) as the length (llsl.cpp 148, 164, 173,
// 1228, 1237, 1245), and the one call that passes an arbitrary length
// passes false (1252) — the same bound Q356's element text documents. The
// uncompressed text stops at its first NUL: the public API returns it
// without a length, and the VM's own string bound is what that text was
// stored under.
bool lsl_key_text(lua_State *L, int idx, char *dashed, lsl_text *out) {
    bool compressed = false;
    const char *text = luaSL_checkuuid(L, idx, &compressed);
    if (text == nullptr) {
        return false;
    }
    if (compressed) {
        // The engine's own buffer is 37 bytes for the 36 characters plus
        // the terminator it does not push (`UUID_STR_LENGTH` - 1).
        std::snprintf(dashed, 37,
            "%02x%02x%02x%02x-%02x%02x-%02x%02x-%02x%02x-%02x%02x%02x%02x%02x%02x",
            static_cast<uint8_t>(text[0]), static_cast<uint8_t>(text[1]),
            static_cast<uint8_t>(text[2]), static_cast<uint8_t>(text[3]),
            static_cast<uint8_t>(text[4]), static_cast<uint8_t>(text[5]),
            static_cast<uint8_t>(text[6]), static_cast<uint8_t>(text[7]),
            static_cast<uint8_t>(text[8]), static_cast<uint8_t>(text[9]),
            static_cast<uint8_t>(text[10]), static_cast<uint8_t>(text[11]),
            static_cast<uint8_t>(text[12]), static_cast<uint8_t>(text[13]),
            static_cast<uint8_t>(text[14]), static_cast<uint8_t>(text[15]));
        out->data = reinterpret_cast<const uint8_t *>(dashed);
        out->len = 36;
    } else {
        out->data = reinterpret_cast<const uint8_t *>(text);
        out->len = std::strlen(text);
    }
    return true;
}

// The text a string-shaped element reads through the shim: a string element
// as it is — the VM's own text, bounded the way every pure-string argument
// is, `pure_string`'s type check and chunk cap, which the memory limit puts
// out of reach of a script's own strings — or a key element through its
// text form (above). False when the element is neither; the caller then
// answers the pin's typed default. The element stays on the stack across
// the call, so the borrowed text cannot be collected while the Rust side
// reads it.
bool lsl_element_stored_text(lua_State *L, int idx, char *dashed, lsl_text *out) {
    uint8_t type = luaSL_lsl_type(L, idx);
    if (type == (uint8_t)LSLIType::LST_STRING) {
        size_t text_len = 0;
        out->data = pure_string(L, idx, &text_len);
        out->len = text_len;
        return true;
    }
    if (type == (uint8_t)LSLIType::LST_KEY) {
        return lsl_key_text(L, idx, dashed, out);
    }
    return false;
}

// The index a getter reads: the pin wraps a negative index once — each
// getter's `if (index < 0) index = src.Length + index;` (LSLSystemAPI.cs
// 16056-16095) — and the body still compares the result against the length.
// `luaL_checkinteger` is the engine's own argument check for these natives
// (laux.cpp 227-234).
int lsl_getter_index(lua_State *L, int len) {
    int index = luaL_checkinteger(L, 2);
    if (index < 0) {
        index += len;
    }
    return index;
}

int ll_getlistlength(lua_State *L) {
    // Phlox (LSLSystemAPI.cs 16050): the length, and 0 for a null source.
    // An LSL script cannot hold a null list, and the engine's own native
    // refuses a non-table the same way (lll.cpp 159-165), so the table is
    // the list.
    luaL_checktype(L, 1, LUA_TTABLE);
    luaSL_pushnativeinteger(L, lua_objlen(L, 1));
    return 1;
}

int ll_list2integer(lua_State *L) {
    // Phlox (LSLSystemAPI.cs 16056-16061, LSLList.cs 414-434): the element
    // as int; a float goes through `LslConvert.FloatToInteger` (NaN and out
    // of range give int.MinValue, LslConvert.cs 22-27), a string through
    // `Encoding.CastToInt` — so "0x1F" is 31 and an overflow -1 (Encoding.cs
    // 45-83) — and anything else is 0. Out of range is 0. The engine stores
    // an LSL float as its own width (the list construction truncates doubles,
    // LSLCompiler.cpp 1013-1017), so the narrowing cast is the pin's.
    luaL_checkstack(L, 3, "list accessor");
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    int index = lsl_getter_index(L, len);
    if (index < 0 || index >= len) {
        luaSL_pushnativeinteger(L, 0);
        return 1;
    }
    lua_rawgeti(L, 1, index + 1);
    uint8_t type = luaSL_lsl_type(L, -1);
    int32_t answer = 0;
    if (type == (uint8_t)LSLIType::LST_INTEGER) {
        answer = static_cast<int32_t>(lua_tointeger(L, -1));
    } else if (type == (uint8_t)LSLIType::LST_FLOATINGPOINT) {
        float f = static_cast<float>(lua_tonumber(L, -1));
        answer = float_to_integer(static_cast<double>(f));
    } else {
        // The text is borrowed, not owned: the raise below longjmps past
        // this frame, and a heap copy would leak on the FormatException
        // stop (the struct's comment above carries the reason).
        char dashed[37];
        lsl_text text{};
        if (lsl_element_stored_text(L, -1, dashed, &text)) {
            // A key element reads the way the pin reads its string: the
            // cast of the key's text.
            answer = list_text_int(L, ferroan_list_cast_to_int, text.data, text.len,
                                   "list access failed");
        }
    }
    lua_pop(L, 1);
    luaSL_pushnativeinteger(L, answer);
    return 1;
}

int ll_list2float(lua_State *L) {
    // Phlox (LSLSystemAPI.cs 16062-16067, LSLList.cs 391-411): the element
    // as float; an int widens, a string goes through `Encoding.CastToFloat`
    // (Encoding.cs 85-118: the mantissa grammar, so "1e39" is the infinity
    // and a word like "abc" is 0.0, where the engine's `atof` takes both),
    // and anything else is 0.0. Out of range is 0.0.
    luaL_checkstack(L, 3, "list accessor");
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    int index = lsl_getter_index(L, len);
    if (index < 0 || index >= len) {
        luaSL_pushfloat(L, 0.0);
        return 1;
    }
    lua_rawgeti(L, 1, index + 1);
    uint8_t type = luaSL_lsl_type(L, -1);
    float answer = 0.0f;
    if (type == (uint8_t)LSLIType::LST_FLOATINGPOINT) {
        answer = static_cast<float>(lua_tonumber(L, -1));
    } else if (type == (uint8_t)LSLIType::LST_INTEGER) {
        answer = static_cast<float>(lua_tointeger(L, -1));
    } else {
        char dashed[37];
        lsl_text text{};
        if (lsl_element_stored_text(L, -1, dashed, &text)) {
            // The answer is the float's bits; the handler reads them as the
            // value its LSL function answers.
            answer = float_from_bits(
                list_text_int(L, ferroan_list_cast_to_float, text.data, text.len,
                              "list access failed"));
        }
    }
    lua_pop(L, 1);
    luaSL_pushfloat(L, static_cast<double>(answer));
    return 1;
}

int ll_list2string(lua_State *L) {
    // Phlox (LSLSystemAPI.cs 16068-16073, LSLList.cs 437-463): the element
    // as text; a string is itself, a float, a vector and a rotation take
    // their six-digit `Fixed` forms (Encoding.cs 128-164), an int its
    // decimal, and anything else `ToString()` — which the script cannot
    // reach with a value of its own making: a nested list is not
    // constructible in LSL, and a null element would throw at the pin. The
    // key's text form reads as the pin reads its string, as it is. Out of
    // range is the empty text.
    luaL_checkstack(L, 4, "list accessor");
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    int index = lsl_getter_index(L, len);
    if (index < 0 || index >= len) {
        lua_pushstring(L, "");
        return 1;
    }
    lua_rawgeti(L, 1, index + 1);
    uint8_t type = luaSL_lsl_type(L, -1);
    if (type == (uint8_t)LSLIType::LST_STRING || type == (uint8_t)LSLIType::LST_KEY) {
        char dashed[37];
        lsl_text text{};
        bool is_text = lsl_element_stored_text(L, -1, dashed, &text);
        lua_pop(L, 1);
        if (is_text) {
            lua_pushlstring(L, reinterpret_cast<const char *>(text.data), text.len);
        } else {
            // A STRING or KEY the text reader refuses: the VM's own value
            // and its type reader disagree; nothing here can answer it.
            lua_pushstring(L, "");
        }
        return 1;
    }
    if (type == (uint8_t)LSLIType::LST_INTEGER) {
        // The int's decimal, on the frame: an int32 is at most eleven
        // characters and the terminator.
        char int_text[16];
        int written = std::snprintf(int_text, sizeof(int_text), "%d",
                                    static_cast<int>(lua_tointeger(L, -1)));
        lua_pop(L, 1);
        lua_pushlstring(L, int_text, written > 0 ? static_cast<size_t>(written) : 0);
        return 1;
    }
    // The element's value goes into a local before the entry is called: the
    // closure `list_text_push` puts on the stack can grow the stack and move
    // the element's storage, and a vector's or quaternion's pointer into it
    // dangles with the move.
    if (type == (uint8_t)LSLIType::LST_FLOATINGPOINT) {
        const float value = static_cast<float>(lua_tonumber(L, -1));
        // The text lands above the element; the element goes, and the text
        // is the answer.
        int pushed = list_text_push(L, [&](uint8_t **out, size_t *out_len, size_t *out_cap,
                                           char *err, size_t err_cap) -> int32_t {
            return ferroan_list_fixed_six(value, out, out_len, out_cap, err, err_cap);
        });
        lua_remove(L, -2);
        return pushed;
    }
    if (type == (uint8_t)LSLIType::LST_VECTOR) {
        const LUA_VECTOR_TYPE *vector = lua_tovector(L, -1);
        if (vector == nullptr) {
            lua_pop(L, 1);
            lua_pushstring(L, "");
            return 1;
        }
        const float x = static_cast<float>(vector[0]);
        const float y = static_cast<float>(vector[1]);
        const float z = static_cast<float>(vector[2]);
        int pushed = list_text_push(L, [&](uint8_t **out, size_t *out_len, size_t *out_cap,
                                           char *err, size_t err_cap) -> int32_t {
            return ferroan_list_vector_text(x, y, z, out, out_len, out_cap, err, err_cap);
        });
        lua_remove(L, -2);
        return pushed;
    }
    if (type == (uint8_t)LSLIType::LST_QUATERNION) {
        const float *quaternion = luaSL_checkquaternion(L, -1);
        const float x = quaternion[0];
        const float y = quaternion[1];
        const float z = quaternion[2];
        const float w = quaternion[3];
        int pushed = list_text_push(L, [&](uint8_t **out, size_t *out_len, size_t *out_cap,
                                           char *err, size_t err_cap) -> int32_t {
            return ferroan_list_quaternion_text(x, y, z, w, out, out_len, out_cap, err, err_cap);
        });
        lua_remove(L, -2);
        return pushed;
    }
    // LST_NULL, LST_LIST and LST_ERROR: the pin's `ToString()` fall-
    // through, unreachable from a script's own values; the empty text
    // is what the engine's own cast fall-through answers.
    lua_pop(L, 1);
    lua_pushstring(L, "");
    return 1;
}

int ll_list2key(lua_State *L) {
    // Phlox (LSLSystemAPI.cs 16074-16082): an empty list is the empty text,
    // a negative index wraps once, an index outside is the empty text, and a
    // string element is returned as it is — including a string that is not a
    // UUID — while anything else is "". Keys are strings in Phlox's lists
    // (GenVisitor.cs 695-700), so the engine's key element reads through its
    // text form (above); a plain text is what the pin answers, not the
    // engine's key userdata.
    luaL_checkstack(L, 3, "list accessor");
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    if (len == 0) {
        lua_pushstring(L, "");
        return 1;
    }
    int index = lsl_getter_index(L, len);
    if (index < 0 || index >= len) {
        lua_pushstring(L, "");
        return 1;
    }
    lua_rawgeti(L, 1, index + 1);
    char dashed[37];
    lsl_text text{};
    bool is_text = lsl_element_stored_text(L, -1, dashed, &text);
    lua_pop(L, 1);
    if (is_text) {
        lua_pushlstring(L, reinterpret_cast<const char *>(text.data), text.len);
    } else {
        lua_pushstring(L, "");
    }
    return 1;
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

int ll_list2vector(lua_State *L) {
    // Phlox (LSLSystemAPI.cs 16085-16090, LSLList.cs 345-366): a vector
    // element is itself, a string element is Halcyon's tuple parse
    // (`TryParseLslVector`, Encoding.cs 172-227), and anything else — an int,
    // a float, a text that does not parse, an index outside — is the zero
    // vector. The engine's own native does not read a string element at all
    // (lll.cpp 256-277), which is the divergence this replacement ends.
    luaL_checkstack(L, 3, "list accessor");
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    int index = lsl_getter_index(L, len);
    if (index < 0 || index >= len) {
        lua_pushvector(L, 0.0, 0.0, 0.0);
        return 1;
    }
    lua_rawgeti(L, 1, index + 1);
    uint8_t type = luaSL_lsl_type(L, -1);
    float components[3] = {0.0f, 0.0f, 0.0f};
    bool parsed = false;
    if (type == (uint8_t)LSLIType::LST_VECTOR) {
        const LUA_VECTOR_TYPE *vector = lua_tovector(L, -1);
        if (vector != nullptr) {
            for (int k = 0; k < 3; k++) {
                components[k] = static_cast<float>(vector[k]);
            }
            parsed = true;
        }
    } else {
        char dashed[37];
        lsl_text text{};
        if (lsl_element_stored_text(L, -1, dashed, &text)) {
            parsed = list_parse(L, ferroan_list_parse_vector, text.data, text.len, components);
        }
    }
    lua_pop(L, 1);
    if (parsed) {
        lua_pushvector(L, components[0], components[1], components[2]);
    } else {
        lua_pushvector(L, 0.0, 0.0, 0.0);
    }
    return 1;
}

int ll_list2rot(lua_State *L) {
    // Phlox (LSLSystemAPI.cs 16091-16096, LSLList.cs 368-389): a quaternion
    // element is itself, a string element is Halcyon's tuple parse
    // (`TryParseLslRotation`: the three-part form takes the w the unit rule
    // leaves, the four-part form its own), and anything else — an int, a
    // float, a text that does not parse, an index outside — is
    // `Quaternion.Identity`. The engine's own native does not read a string
    // element at all (lll.cpp 279-300), and pushes the identity as
    // (0, 0, 0, 1) the same way (lll.cpp 298).
    luaL_checkstack(L, 3, "list accessor");
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    int index = lsl_getter_index(L, len);
    if (index < 0 || index >= len) {
        luaSL_pushquaternion(L, 0.0, 0.0, 0.0, 1.0);
        return 1;
    }
    lua_rawgeti(L, 1, index + 1);
    uint8_t type = luaSL_lsl_type(L, -1);
    float components[4] = {0.0f, 0.0f, 0.0f, 1.0f};
    bool parsed = false;
    if (type == (uint8_t)LSLIType::LST_QUATERNION) {
        // The type test is the guard `luaSL_checkquaternion` needs; it
        // raises on anything else.
        const float *quaternion = luaSL_checkquaternion(L, -1);
        if (quaternion != nullptr) {
            for (int k = 0; k < 4; k++) {
                components[k] = quaternion[k];
            }
            parsed = true;
        }
    } else {
        char dashed[37];
        lsl_text text{};
        if (lsl_element_stored_text(L, -1, dashed, &text)) {
            parsed = list_parse(L, ferroan_list_parse_rotation, text.data, text.len, components);
        }
    }
    lua_pop(L, 1);
    if (parsed) {
        luaSL_pushquaternion(L, components[0], components[1], components[2], components[3]);
    } else {
        luaSL_pushquaternion(L, 0.0, 0.0, 0.0, 1.0);
    }
    return 1;
}

int ll_getlistentrytype(lua_State *L) {
    // Phlox (LSLSystemAPI.cs 16119-16135, SlConst.cs 409-415): an empty
    // list or an index outside is 0; an int is TYPE_INTEGER (1), a float or
    // a double TYPE_FLOAT (2), a string `UUID.TryParse` accepts is
    // TYPE_KEY (4) and any other string TYPE_STRING (3), a UUID is
    // TYPE_KEY, a Vector3 is TYPE_VECTOR (5), a Quaternion is
    // TYPE_ROTATION (6), a nested list is TYPE_INVALID (0) — which an LSL
    // script cannot build — and anything else falls through to 3. The
    // engine's own native pushes the stored type code (lll.cpp 302-318),
    // which reads a key-looking string as TYPE_STRING where the pin reads
    // TYPE_KEY; the value's own content answers here. A key element takes
    // the string test on its text form (above): a compressed key is a valid
    // UUID by construction and reads 4, and the stored text of an
    // uncompressed one is tested like any string.
    luaL_checkstack(L, 3, "list accessor");
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    if (len == 0) {
        luaSL_pushnativeinteger(L, 0);
        return 1;
    }
    int index = lsl_getter_index(L, len);
    if (index < 0 || index >= len) {
        luaSL_pushnativeinteger(L, 0);
        return 1;
    }
    lua_rawgeti(L, 1, index + 1);
    uint8_t type = luaSL_lsl_type(L, -1);
    int answer = 3;
    if (type == (uint8_t)LSLIType::LST_INTEGER) {
        answer = 1;
    } else if (type == (uint8_t)LSLIType::LST_FLOATINGPOINT) {
        answer = 2;
    } else if (type == (uint8_t)LSLIType::LST_VECTOR) {
        answer = 5;
    } else if (type == (uint8_t)LSLIType::LST_QUATERNION) {
        answer = 6;
    } else if (type == (uint8_t)LSLIType::LST_LIST) {
        answer = 0;
    } else if (type == (uint8_t)LSLIType::LST_STRING ||
               type == (uint8_t)LSLIType::LST_KEY) {
        char dashed[37];
        lsl_text text{};
        if (lsl_element_stored_text(L, -1, dashed, &text)) {
            answer = list_text_int(L, ferroan_list_is_uuid_text, text.data, text.len,
                                   "list access failed") != 0
                         ? 4
                         : 3;
        }
    }
    // The remaining codes — LST_NULL and LST_ERROR — take the pin's
    // fall-through, 3. A script cannot build either; the engine's own
    // native would push the stored code.
    lua_pop(L, 1);
    luaSL_pushnativeinteger(L, answer);
    return 1;
}

void register_listaccess(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_getlistlength, "GetListLength");
        lua_rawsetfield(L, -2, "GetListLength");
        lua_pushcfunction(L, ll_list2integer, "List2Integer");
        lua_rawsetfield(L, -2, "List2Integer");
        lua_pushcfunction(L, ll_list2float, "List2Float");
        lua_rawsetfield(L, -2, "List2Float");
        lua_pushcfunction(L, ll_list2string, "List2String");
        lua_rawsetfield(L, -2, "List2String");
        lua_pushcfunction(L, ll_list2key, "List2Key");
        lua_rawsetfield(L, -2, "List2Key");
        lua_pushcfunction(L, ll_list2vector, "List2Vector");
        lua_rawsetfield(L, -2, "List2Vector");
        lua_pushcfunction(L, ll_list2rot, "List2Rot");
        lua_rawsetfield(L, -2, "List2Rot");
        lua_pushcfunction(L, ll_getlistentrytype, "GetListEntryType");
        lua_rawsetfield(L, -2, "GetListEntryType");
    }
    lua_pop(L, 1);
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

// The list accessors install into both builtin tables from this one setup,
// at the same three sites the say, memory and F1.2 bindings install: the
// default-script run, the region start and the quanta sessions. In an LSL
// environment the compat-eligible builtins live in `ll` itself and there is
// no `llcompat`; in an SLua environment `ll` keeps the engine's own SLua
// semantics and the LSL-semantics replacements belong to `llcompat`, the
// compat table.
void populate_listaccess(IEnvironment &environment, lua_State *L) {
    if (environment.isLSL()) {
        register_listaccess(L, "ll");
    }
    register_listaccess(L, "llcompat");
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

// ── The P4.F1.11 numeric helpers (Q345) ────────────────────────────────────
//
// Phlox at Pin10 7dbaf74dd6 has the row's eleven names at LSLSystemAPI.cs
// 12188-12192 (osPerlinNoise2D), 12284-12306 (osApproxEquals: six forms over
// the three helpers at 12308-12314), 12331-12337 (osIsNotValidNumber),
// 12406-12410 (osMax) and 12413-12416 (osMin), 12428-12433 (osRound),
// 12568-12571 (osUnixTimeToTimestamp), 18350-18377 (iwVerifyType, whose type
// numbers are SlConst.cs 409-415) and 18472-18477 with 18478-18483
// (iwClampInt and iwClampFloat), with TerrainUtil.cs 71-122 for the noise.
//
// The split follows P4.F1.7: a body whose answer is .NET's own rule — a
// parser, a culture, a format — is Rust, in `src/functions/numeric.rs`, and
// reaches the script through the pure boundary above; a body that is
// arithmetic is here. The three Rust ones are osIsUUID, iwVerifyType and
// osUnixTimeToTimestamp, and since Q432b their three trampolines are not in
// this file either: each is its own file under `src/bindings/` with one
// marker line carrying the id (34500, 34501 and 34502, this row's block),
// and build.rs generates the enum, the registration and the Rust dispatch
// from the scan, so this row lists no id here. The eight arithmetic bodies
// stay below: a marker describes a body that crosses into Rust, and these do
// not. The recording is `fixtures/script-oracle/numeric.txt`, and the rules
// the probe against the runtime the pin runs on settled — the saturating
// `(int)` cast, the NaN bits `Math.Max` and `Math.Min` answer, and
// `Math.Round`'s scale-round-unscale — are in `docs/found/Q345.md`.
//
// Two widths the row's floats cross are kept as the pin writes them. The
// scalar `osApproxEquals` compares in double, because `1.0e-6` is a C# double
// literal and `b + 1.0e-6` widens the float beside it (12284-12294), while the
// vector and rotation forms compare in float, because `Off` takes three
// floats (12314). Contraction is off for this file (build.rs), as
// RyuJIT does not contract either.

// One argument read as the float the form's parameter is: an LSL integer
// widens through its own value, and the engine holds an LSL float as one
// widened to a lua_Number (llsl.cpp 202-233).
float ossl_float_arg(lua_State *L, int index) {
    if (luaSL_lsl_type(L, index) == static_cast<uint8_t>(LSLIType::LST_INTEGER)) {
        int is_integer = 0;
        lua_Integer value = lua_tointegerx(L, index, &is_integer);
        return static_cast<float>(static_cast<int32_t>(value));
    }
    return static_cast<float>(luaL_checknumber(L, index));
}

// One argument read as the LSL integer the form's parameter is. The compiler
// types every LSL argument, so an LSL script passes an integer; a float with
// an exact integer value converts the way `lua_tointegerx` reads one.
int32_t ossl_int_arg(lua_State *L, int index) {
    int is_integer = 0;
    lua_Integer value = lua_tointegerx(L, index, &is_integer);
    if (is_integer == 0) {
        luaL_error(L, "numeric helper: argument %d is not an integer", index);
    }
    return static_cast<int32_t>(value);
}

// `Off(a, b, e)` (LSLSystemAPI.cs 12314): `a` is outside `b`'s margin. The
// vector and rotation forms call it with three floats, so the sum and the
// difference are float sums.
bool ossl_off(float a, float b, float e) {
    return a > b + e || a < b - e;
}

// The scalar form's test (12284-12294), which runs on the two floats the
// parameters hold widened to double: `1.0e-6` is a double literal and the
// passed margin is assigned to a `double` (12292).
bool ossl_off_double(double a, double b, double e) {
    return a > b + e || a < b - e;
}

// The bits .NET 10's `Math.Max` and `Math.Min` answer when either argument is
// NaN: `0xFFC00000`, the negative quiet NaN an invalid operation leaves, for
// every pair of NaN operands the probe tried (docs/found/Q345.md). `F()` and
// `(string)` print every NaN as `nan`, so no script sees the sign; the
// constant is here so the bits match too.
float net_nan() {
    uint32_t bits = 0xFFC00000u;
    float value = 0.0f;
    std::memcpy(&value, &bits, sizeof(value));
    return value;
}

// `Math.Max(float, float)`: NaN when either argument is NaN, else the larger.
// The two zeros are where a plain `a > b ? a : b` differs from it, and the
// recording says which way: `osMax(0.0, -0.0)` and `osMax(-0.0, 0.0)` both
// answer `+0` (`max_zero_signs`, `max_zero_signs_reversed`), so the larger of
// two equal zeros is `+0` unless both are `-0`.
float net_max(float a, float b) {
    if (std::isnan(a) || std::isnan(b)) {
        return net_nan();
    }
    if (a > b) {
        return a;
    }
    if (b > a) {
        return b;
    }
    if (a == 0.0f) {
        return (std::signbit(a) && std::signbit(b)) ? -0.0f : 0.0f;
    }
    return a;
}

// `Math.Min(float, float)`: the same with the smaller, and the mirror rule for
// the two zeros — the smaller is `-0` when either argument is `-0`
// (`min_zero_signs` answers `-0` for `osMin(0.0, -0.0)`), and `+0` when both
// are `+0`.
float net_min(float a, float b) {
    if (std::isnan(a) || std::isnan(b)) {
        return net_nan();
    }
    if (a < b) {
        return a;
    }
    if (b < a) {
        return b;
    }
    if (a == 0.0f) {
        return (std::signbit(a) || std::signbit(b)) ? -0.0f : 0.0f;
    }
    return a;
}

// C#'s unchecked `double`-to-`int` cast on .NET 10 x64, which the probe read
// as saturating and as answering 0 for a NaN (docs/found/Q345.md): the value
// truncates toward zero inside the range, and `int.MaxValue` or `int.MinValue`
// outside it. C++ has no rule for the out-of-range cast, so the guard is here.
int32_t net_trunc_int(double value) {
    if (std::isnan(value)) {
        return 0;
    }
    if (value >= 2147483648.0) {
        return std::numeric_limits<int32_t>::max();
    }
    if (value < -2147483648.0) {
        return std::numeric_limits<int32_t>::min();
    }
    return static_cast<int32_t>(value);
}

// `osApproxEquals`, all six forms (LSLSystemAPI.cs 12284-12306). The compiler
// picked the form from the argument types (D167's rule), so the shim reads
// which one it was from the first two: a vector pair, a rotation pair, or the
// scalar pair, where an integer widens to the float the parameters are. The
// margin of the three-argument forms is the caller's by its absolute value
// (12292, 12300, 12306), and the two-argument forms use `1.0e-6` — the double
// literal on the scalar form and the float literal on the other two.
int os_approx_equals(lua_State *L) {
    int args = lua_gettop(L);
    if (args != 2 && args != 3) {
        luaL_error(L, "osApproxEquals takes two or three arguments, not %d", args);
        return 0;
    }
    uint8_t first = luaSL_lsl_type(L, 1);
    uint8_t second = luaSL_lsl_type(L, 2);
    if (first == static_cast<uint8_t>(LSLIType::LST_VECTOR) &&
        second == static_cast<uint8_t>(LSLIType::LST_VECTOR)) {
        const float *a = luaL_checkvector(L, 1);
        const float *b = luaL_checkvector(L, 2);
        float margin = 1.0e-6f;
        if (args == 3) {
            margin = std::fabs(ossl_float_arg(L, 3));
        }
        // Each component, not the length (12308-12309).
        bool off = ossl_off(a[0], b[0], margin) || ossl_off(a[1], b[1], margin) ||
                   ossl_off(a[2], b[2], margin);
        luaSL_pushnativeinteger(L, off ? 0 : 1);
        return 1;
    }
    if (first == static_cast<uint8_t>(LSLIType::LST_QUATERNION) &&
        second == static_cast<uint8_t>(LSLIType::LST_QUATERNION)) {
        const float *a = luaSL_checkquaternion(L, 1);
        const float *b = luaSL_checkquaternion(L, 2);
        float margin = 1.0e-6f;
        if (args == 3) {
            margin = std::fabs(ossl_float_arg(L, 3));
        }
        // All four components, W included (12311-12312).
        bool off = ossl_off(a[0], b[0], margin) || ossl_off(a[1], b[1], margin) ||
                   ossl_off(a[2], b[2], margin) || ossl_off(a[3], b[3], margin);
        luaSL_pushnativeinteger(L, off ? 0 : 1);
        return 1;
    }
    if (first != static_cast<uint8_t>(LSLIType::LST_INTEGER) &&
        first != static_cast<uint8_t>(LSLIType::LST_FLOATINGPOINT)) {
        luaL_error(L, "osApproxEquals: argument 1 is not a float or a vector or a rotation");
        return 0;
    }
    double a = ossl_float_arg(L, 1);
    double b = ossl_float_arg(L, 2);
    double margin = 1.0e-6;
    if (args == 3) {
        // `double e = Math.Abs(margin);` (12292): the float's absolute value
        // widened, which is the same as widening then taking the absolute
        // value.
        margin = std::fabs(static_cast<double>(ossl_float_arg(L, 3)));
    }
    luaSL_pushnativeinteger(L, ossl_off_double(a, b, margin) ? 0 : 1);
    return 1;
}

// `osMax` (12406-12410). The body's first statement is the gate, and the key
// it passes is `osGetRezzingObject`, not `osMax` — upstream copy-pastes it
// there and the pin honours that (TB288), so `Allow_osMax` is not the line
// that is read and the recording's `max-other-key` section proves it. Threat
// `None` cannot fail the threat test at any configured maximum, so the only
// denial this name reaches is `AllowedControl` 0.
int os_max(lua_State *L) {
    if (const char *stop = ossl_master_stop(); stop != nullptr) {
        ossl_gate_stop_script(L, stop);
        return 0;
    }
    if (const char *stop = ossl_named_stop("osMax"); stop != nullptr) {
        ossl_gate_stop_script(L, stop);
        return 0;
    }
    luaSL_pushfloat(L, net_max(ossl_float_arg(L, 1), ossl_float_arg(L, 2)));
    return 1;
}

// `osMin` (12413-12416): ungated upstream, and the body is `Math.Min`.
int os_min(lua_State *L) {
    luaSL_pushfloat(L, net_min(ossl_float_arg(L, 1), ossl_float_arg(L, 2)));
    return 1;
}

// The sixteen exact powers of ten `Math.Round`'s digit count scales by
// (LSLSystemAPI.cs 12432). Every one is exactly representable as a double.
const double kPowersOfTen[16] = {
    1e0,   1e1,   1e2,   1e3,   1e4,   1e5,   1e6,   1e7,
    1e8,   1e9,   1e10,  1e11,  1e12,  1e13,  1e14,  1e15,
};

// `Math.Round(value, digits, MidpointRounding.AwayFromZero)` for 0 <= digits
// <= 15: scale by 10^digits, round half away from zero, unscale. The probe
// checked that against .NET 10's three-argument form on 320 pairs of values
// and digit counts and found no difference (docs/found/Q345.md). .NET throws
// `ArgumentOutOfRangeException` outside 0..15, which is why `osRound` clamps
// a larger count first and sends 0 or less to the two-argument form.
double net_round_digits(double value, int digits) {
    double scale = kPowersOfTen[digits];
    return std::round(value * scale) / scale;
}

// `osRound` (12428-12433): `ndigits <= 0` rounds to an integer with
// `AwayFromZero`, a larger count is clamped to 15 first, and both then narrow
// the double back to a float. `std::round` rounds halfway cases away from
// zero, the pin's rule.
int os_round(lua_State *L) {
    double value = static_cast<double>(ossl_float_arg(L, 1));
    int32_t ndigits = ossl_int_arg(L, 2);
    if (ndigits <= 0) {
        luaSL_pushfloat(L, static_cast<float>(std::round(value)));
        return 1;
    }
    if (ndigits > 15) {
        ndigits = 15;
    }
    luaSL_pushfloat(L, static_cast<float>(net_round_digits(value, ndigits)));
    return 1;
}

// `osIsNotValidNumber` (12331-12337): 1 for NaN, 2 for negative infinity,
// 3 for positive infinity, 0 otherwise.
int os_is_not_valid_number(lua_State *L) {
    float v = ossl_float_arg(L, 1);
    int32_t answer = 0;
    if (std::isnan(v)) {
        answer = 1;
    } else if (v < 0.0f && std::isinf(v)) {
        answer = 2;
    } else if (std::isinf(v)) {
        answer = 3;
    }
    luaSL_pushnativeinteger(L, answer);
    return 1;
}

// ── The noise of `osPerlinNoise2D` (TerrainUtil.cs 71-122) ─────────────────
//
// The chain is the pin's, in doubles: `Noise` hashes the two integer cells,
// `SmoothedNoise1` averages the nine cells around one, `InterpolatedNoise`
// interpolates the four corners and `PerlinNoise2D` sums the octaves. No
// project in the pin sets `CheckForOverflowUnderflow`, so the chain's `int`
// arithmetic is unchecked and wraps; every sum here is computed in `uint32_t`,
// which the standard defines as modulo 2^32 and which carries the same bits,
// and the two `(int)` casts saturate as `net_trunc_int` states. `Math.Pow` is
// libm's `pow` on this host, bit for bit over the bases and exponents the
// probe tried (docs/found/Q345.md), so `std::pow` stands for it.

// One `int` sum the pin leaves unchecked. The two operands go across as their
// bits, are added modulo 2^32 and come back as an `int32_t`.
int32_t net_wrap_add(int32_t a, int32_t b) {
    uint32_t sum = static_cast<uint32_t>(a) + static_cast<uint32_t>(b);
    int32_t out = 0;
    std::memcpy(&out, &sum, sizeof(out));
    return out;
}

// `Noise(x, y)` (TerrainUtil.cs 71-76). Both arguments are the integer cell or
// one of its neighbours widened to double, so the two `(int)` casts are exact
// except where `net_trunc_int` saturated one; `y * 749` is the double product
// the C# widens the literal to.
double terrain_noise(double x, double y) {
    uint32_t n = static_cast<uint32_t>(net_trunc_int(x)) +
                 static_cast<uint32_t>(net_trunc_int(y * 749.0));
    n = (n << 13) ^ n;
    uint32_t hashed = n * (n * n * 15731u + 789221u) + 1376312589u;
    return 1.0 - static_cast<double>(hashed & 0x7fffffffu) / 1073741824.0;
}

// `SmoothedNoise1(x, y)` (78-84). The four corners over 16, the four sides
// over 8 and the centre over 4, summed in that order. The C# parameters are
// doubles and the ±1 is double arithmetic on the widened cell (78-84), so a
// cell at either end of the int range steps out of it and `Noise`'s `(int)`
// casts saturate the step back (71-76): the pin answers the cell's own end of
// the range, not the opposite end as a wrapping int would. The saturating
// cast is `net_trunc_int` inside `terrain_noise`; the one int `+1` the chain
// does, `integer_X + 1` in `InterpolatedNoise` (101-102), is the wrapping sum
// and keeps `net_wrap_add`.
double terrain_smoothed_noise1(int32_t x, int32_t y) {
    double left = static_cast<double>(x) - 1.0;
    double right = static_cast<double>(x) + 1.0;
    double down = static_cast<double>(y) - 1.0;
    double up = static_cast<double>(y) + 1.0;
    double centre_x = static_cast<double>(x);
    double centre_y = static_cast<double>(y);
    double corners =
        (terrain_noise(left, down) + terrain_noise(right, down) + terrain_noise(left, up) +
         terrain_noise(right, up)) /
        16;
    double sides =
        (terrain_noise(left, centre_y) + terrain_noise(right, centre_y) +
         terrain_noise(centre_x, down) + terrain_noise(centre_x, up)) /
        8;
    double centre = terrain_noise(centre_x, centre_y) / 4;
    return corners + sides + centre;
}

// `Interpolate(x, y, z)` (86-89).
double terrain_interpolate(double x, double y, double z) {
    return (x * (1.0 - z)) + (y * z);
}

// `InterpolatedNoise(x, y)` (91-108). The two fractions are the doubles the
// saturated cells leave, and the four smoothed cells are the integer cell and
// its neighbours, the +1 the C# int wraps.
double terrain_interpolated_noise(double x, double y) {
    int32_t integer_x = net_trunc_int(x);
    double fractional_x = x - static_cast<double>(integer_x);
    int32_t integer_y = net_trunc_int(y);
    double fractional_y = y - static_cast<double>(integer_y);
    int32_t next_x = net_wrap_add(integer_x, 1);
    int32_t next_y = net_wrap_add(integer_y, 1);
    double v1 = terrain_smoothed_noise1(integer_x, integer_y);
    double v2 = terrain_smoothed_noise1(next_x, integer_y);
    double v3 = terrain_smoothed_noise1(integer_x, next_y);
    double v4 = terrain_smoothed_noise1(next_x, next_y);
    double i1 = terrain_interpolate(v1, v2, fractional_x);
    double i2 = terrain_interpolate(v3, v4, fractional_x);
    return terrain_interpolate(i1, i2, fractional_y);
}

// `PerlinNoise2D(x, y, octaves, persistence)` (110-122). A count of 0 or less
// skips the loop and answers 0; it does not read the heightmap.
double terrain_perlin_noise2d(double x, double y, int32_t octaves, double persistence) {
    double total = 0.0;
    for (int32_t i = 0; i < octaves; i++) {
        double frequency = std::pow(2.0, static_cast<double>(i));
        double amplitude = std::pow(persistence, static_cast<double>(i));
        total += terrain_interpolated_noise(x * frequency, y * frequency) * amplitude;
    }
    return total;
}

// The count `osPerlinNoise2D` will run for (Q345). The pin's loop has no bound
// (`TerrainUtil.cs` 110-122) and the count is the script's own, so without this
// a script asks for 2^31-1 octaves and the noise chain runs about two billion
// times over on the one thread every region's scripts share. 1024 is the
// largest count whose every `Math.Pow(2, i)` is finite on the runtime the pin
// runs on — 1023 is 8.98846567431158E+307 and 1024 is Infinity, probed on
// .NET 10.0.15 — and past it the pin's own answer is an overflow artifact
// rather than terrain noise. The crossing is reported as `script.perlin-octaves`
// and the script dies with the refusal text below, the way the pin's exception
// stops it (docs/found/Q345.md).
constexpr int32_t PERLIN_OCTAVES_MAX = 1024;

// `osPerlinNoise2D` (LSLSystemAPI.cs 12188-12192). The body's first statement
// is the bare `OsslCheck()`, the master switch, so this name is gated by it
// alone; the answer is the double narrowed to a float.
int os_perlin_noise2d(lua_State *L) {
    if (const char *stop = ossl_master_stop(); stop != nullptr) {
        ossl_gate_stop_script(L, stop);
        return 0;
    }
    float x = ossl_float_arg(L, 1);
    float y = ossl_float_arg(L, 2);
    int32_t octaves = ossl_int_arg(L, 3);
    float persistence = ossl_float_arg(L, 4);
    if (octaves > PERLIN_OCTAVES_MAX) {
        // The bound is Ferroan's: the pin runs whatever count it is handed.
        ferroan_limit_refuse("script.perlin-octaves",
                             static_cast<unsigned long long>(PERLIN_OCTAVES_MAX),
                             static_cast<unsigned long long>(octaves), "script.perlin");
        luaL_error(L, "osPerlinNoise2D: %d octaves is over the %d cap (script.perlin-octaves)",
                   static_cast<int>(octaves), static_cast<int>(PERLIN_OCTAVES_MAX));
    }
    luaSL_pushfloat(L, static_cast<float>(
                           terrain_perlin_noise2d(static_cast<double>(x), static_cast<double>(y),
                                                  octaves, static_cast<double>(persistence))));
    return 1;
}

// `iwClampInt` and `iwClampFloat` (18472-18483), one body each: equal bounds
// answer that bound whatever the value is, reversed bounds still clamp into
// the interval, and otherwise the value is clamped. The float form goes
// through `net_max` and `net_min`, so a NaN value or bound answers a NaN and
// the two zeros keep the IEEE rule.
int32_t iw_clamp_int(int32_t value, int32_t min, int32_t max) {
    if (min == max) {
        return min;
    }
    if (max < min) {
        return std::min(min, std::max(value, max));
    }
    return std::min(max, std::max(value, min));
}

float iw_clamp_float(float value, float min, float max) {
    if (min == max) {
        return min;
    }
    if (max < min) {
        return net_min(min, net_max(value, max));
    }
    return net_min(max, net_max(value, min));
}

int iw_clamp_int_entry(lua_State *L) {
    luaSL_pushnativeinteger(
        L, iw_clamp_int(ossl_int_arg(L, 1), ossl_int_arg(L, 2), ossl_int_arg(L, 3)));
    return 1;
}

int iw_clamp_float_entry(lua_State *L) {
    luaSL_pushfloat(L,
                    iw_clamp_float(ossl_float_arg(L, 1), ossl_float_arg(L, 2),
                                   ossl_float_arg(L, 3)));
    return 1;
}

// The three bodies whose answers are .NET's own rules — `osIsUUID`
// (12340-12343), `iwVerifyType` (the type switch at 18350-18377) and
// `osUnixTimeToTimestamp` (`Util.ToDateTime(time).ToString(
// "yyyy-MM-ddTHH:mm:ss.fffffffZ")`, 12568-12571) — have their trampolines in
// `src/bindings/is_uuid.cpp`, `src/bindings/verify_type.cpp` and
// `src/bindings/unix_time_to_timestamp.cpp`, each with the marker line that
// generates its id. None of the three is gated. They are named here only
// because `register_numeric` below binds them.
//
// The row's eleven names into the two tables the patched compiler imports
// from (D167, Q418): the `os*` names on `ossl` and the `iw*` names on `iw`,
// each under its full name. `register_ossl` runs after these and keeps a name
// a row has already bound, so the eleven keep their bodies and every other
// declared name keeps its placeholder.
//
// The two `iw*` arithmetic names also go on under the cut name SLua scripts
// call, the two keys per body Q341's four carry (D124, D167): a compiled LSL
// call reaches `iw.iwClampInt`, a scheduled script written in SLua reaches
// `iw.ClampInt`, and both must find the body rather than nil. The `iw` table
// is Ferroan's own — the engine does not create it, `register_iw` does — so
// these two keys are additive and no compiled call reads them. The third,
// `iwVerifyType`, is not here: its marker carries the `IW_` prefix, so
// `register_iw` carries both of its keys beside Q341's four, and
// `tests/bindings_generated.rs` ties that hand-written list to the markers.
//
// `osApproxEquals` is one entry for its six forms: the compiler picked the
// form and the call reaches the name, so the body reads the form off the
// arguments.
void bind_numeric(lua_State *L, const char *table, const char *name, int (*fn)(lua_State *)) {
    // The global's table, made when it is not there yet. `ossl` is the one
    // `register_ossl` would make, and this runs before it so the placeholder
    // pass sees a bound name and keeps it; `iw` is already there, carried by
    // `register_iw`, and is not made twice — making it again would drop the
    // four names that carried it.
    lua_getglobal(L, table);
    if (!lua_istable(L, -1)) {
        lua_pop(L, 1);
        lua_createtable(L, 0, 0);
        lua_setglobal(L, table);
        lua_getglobal(L, table);
    }
    pure_set(L, name, fn);
    lua_pop(L, 1);
}

void register_numeric(lua_State *L) {
    bind_numeric(L, "ossl", "osApproxEquals", os_approx_equals);
    bind_numeric(L, "ossl", "osMax", os_max);
    bind_numeric(L, "ossl", "osMin", os_min);
    bind_numeric(L, "ossl", "osRound", os_round);
    bind_numeric(L, "ossl", "osIsNotValidNumber", os_is_not_valid_number);
    bind_numeric(L, "ossl", "osIsUUID", os_is_uuid);
    bind_numeric(L, "ossl", "osPerlinNoise2D", os_perlin_noise2d);
    bind_numeric(L, "ossl", "osUnixTimeToTimestamp", os_unix_time_to_timestamp);
    bind_numeric(L, "iw", "iwClampInt", iw_clamp_int_entry);
    bind_numeric(L, "iw", "iwClampFloat", iw_clamp_float_entry);
    // The same two bodies under the cut name an SLua script calls them by,
    // beside the full name the patched compiler imports (D124, D167). Without
    // these a scheduled script's `iw.ClampInt(1, 0, 2)` reads nil and the call
    // faults, which is what Q341's four keys already prevent. `iwVerifyType`
    // carries both of its keys in `register_iw`, beside those four.
    bind_numeric(L, "iw", "ClampInt", iw_clamp_int_entry);
    bind_numeric(L, "iw", "ClampFloat", iw_clamp_float_entry);
}

// The F1.11 family installs where the other families do: at the
// default-script run, the region start and the quanta sessions, so a scheduled
// script and a default script resolve the eleven the same way. It runs after
// `register_iw`, which makes the `iw` table, and before `register_ossl`, which
// would give every declared name its placeholder.
void populate_numeric(IEnvironment &, lua_State *L) {
    register_numeric(L);
}

// ── The F1.10 colour family (Q344) ─────────────────────────────────────────
//
// Phlox at Pin10 7dbaf74dd6 declares the three `ll` spellings at
// LSLSystemAPI.cs 17068-17093, with `llsRGB2Linear` forwarding to
// `llSRGB2Linear` at 21550, `osTemperature2sRGB` at 11960-11986, and
// `iwColorConvert` and `iwNameToColor` at 18245-18262 with their five helpers
// at 18266-18349. Each body below is the pin's own arithmetic, widened and
// narrowed where C# does: `Math.Pow` and `MathF.Pow` run on doubles and their
// answer narrows to float, an int literal beside a float is float arithmetic
// because the literal converts, and `Math.Clamp` leaves a NaN alone. The
// build compiles this file with `-ffp-contract=off` (build.rs 895), so no
// product below is fused into an FMA on a host that has one.
//
// Four things about reachability are recorded in docs/found/Q344.md and
// summarised here so the bodies are not read as dead code:
//   * `llSRGB2Linear` is Phlox's own spelling (17081) and the pinned SLua
//     compiler does not declare it. builtins.txt carries `llLinear2sRGB`
//     (257), `llSignRSA` (475), `llVerifyRSA` (520) and `llsRGB2Linear` (530)
//     and no `llSRGB2Linear`, so an LSL call to that spelling is a parse error
//     here — and on the pin too, because that file is the compiler's name
//     authority on both sides: the engine's `CMakeLists.txt` 58-59 embeds it
//     into a header at configure time, `LSLBuiltins.h` and
//     `Compiler/include/Luau/LSLCompiler.h` 165 read it, and the pin's tree
//     carries no builtins file of its own for Phlox to substitute. Phlox's
//     runtime table declares both spellings and 21550 forwards one to the
//     other, so the body is installed under both cut names and the recording
//     reaches it through `llsRGB2Linear`. There is no deviation from the pin
//     here, and so no TB or D row for it.
//   * builtins.txt 475 and 520 declare the SL argument order,
//     `llSignRSA(private_key, msg, algorithm)` and `llVerifyRSA(public_key,
//     msg, signature, algorithm)`. The pin's Phlox takes `(data,
//     privateKeyPem, algorithm)` (20749) and `(data, signature,
//     publicKeyPem, algorithm)` (20775). D124 makes Phlox the reference, so
//     the bodies follow Phlox; every argument of both is a string, which is
//     why the two orders compile to the same call and the difference is
//     invisible to the compiler.
//   * The LSL compiler chops the leading `ll` off a builtin's name and
//     imports the rest from the `ll` table (LSLCompiler.cpp 2065-2068 and
//     1699), so `llLinear2sRGB`, `llSRGB2Linear` and `llsRGB2Linear` are three
//     entries and two bodies: the last two cut to `SRGB2Linear` and
//     `sRGB2Linear` and share `ll_srgb2linear`, as the pin's forward does.
//   * The `os*` and `iw*` names are declared by D167's patch
//     (slua-patch/ossl-builtins.txt 61, 62 and 366) and route to the `ossl`
//     and `iw` tables under their full names. None of the three bodies is
//     gated: `osTemperature2sRGB` (11960-11986), `iwColorConvert` (18245-18256)
//     and `iwNameToColor` (18257-18262) carry no `OsslCheck`, so the gate does
//     not change what any of them answers and Q418's `ossl` recording covers
//     the gate for the names that do check it.
//
// The float rules below were measured on the pin's runtime (.NET 10.0.15 on
// x64) rather than recalled, and docs/found/Q344.md carries the measurements:
// `Math.Min`/`Math.Max` propagate a NaN in both argument orders and answer a
// signed zero on a tie the way `fmin`/`fmax` do; an unchecked `(int)` cast
// saturates and answers 0 for a NaN; `Math.Clamp` leaves a NaN alone and
// answers -0 for a -0, while `Math.Max(0f, Math.Min(1f, -0f))` answers +0, so
// the two clamps are two functions here and not one.

// The vector push for either width the pin's luaconf.h allows (139: 3), the
// same guard the snapshot vector case uses.
void push_vector3(lua_State *L, float x, float y, float z) {
#if LUA_VECTOR_SIZE == 4
    lua_pushvector(L, x, y, z, 0.0f);
#else
    lua_pushvector(L, x, y, z);
#endif
}

// .NET's `Math.Min` and `Math.Max` on floats, which `std::min` and `std::max`
// are not: a NaN in either argument answers a NaN here and the other argument
// there, and on a numerical tie the pin answers -0 for a Min when either
// argument is -0 (+0 when both are +0) and -0 for a Max only when both are -0.
// A non-zero tie answers itself.
float fmin(float a, float b) {
    if (std::isnan(a) || std::isnan(b)) {
        return std::numeric_limits<float>::quiet_NaN();
    }
    if (a < b) {
        return a;
    }
    if (b < a) {
        return b;
    }
    if (a == 0.0f) {
        return (std::signbit(a) || std::signbit(b)) ? -0.0f : a;
    }
    return a;
}

float fmax(float a, float b) {
    if (std::isnan(a) || std::isnan(b)) {
        return std::numeric_limits<float>::quiet_NaN();
    }
    if (a > b) {
        return a;
    }
    if (b > a) {
        return b;
    }
    if (a == 0.0f) {
        return (std::signbit(a) && std::signbit(b)) ? -0.0f : 0.0f;
    }
    return a;
}

// `Math.Clamp(value, 0f, 1.0f)` (11971, 11976, 11982 and 11984): the pin's
// two comparisons in its own order, so a NaN answers a NaN and an infinity
// clamps to the nearer bound. A -0 stays -0, which is what `Math.Clamp`
// answers and what `srgb_clamp` below does not.
float clamp01(float value) {
    if (value < 0.0f) {
        return 0.0f;
    }
    if (value > 1.0f) {
        return 1.0f;
    }
    return value;
}

// `Math.Max(0f, Math.Min(1f, ToSRGB(c)))`, the clamp inside `llLinear2sRGB`
// (17077-17079) and `llSRGB2Linear` (17090-17092). It is **not** `Math.Clamp`
// and the two differ on a -0: measured on the pin's runtime (.NET 10.0.15 on
// x64, docs/found/Q344.md) `Math.Clamp(-0f, 0f, 1f)` answers -0 while
// `Math.Max(0f, Math.Min(1f, -0f))` answers +0, because `Math.Max` answers +0
// on a tie unless both arguments are -0. `ToSRGB(-0f)` and `ToLinear(-0f)`
// both answer -0 - `-0f * 12.92f` and `-0f / 12.92f` keep the sign - so a
// script that passes `-0.0` in the x slot reaches exactly this difference, and
// `linear2srgb_neg_zero` in the recording is that case. `fmin` and `fmax`
// above carry the pin's NaN and tie rules, which the C library's do not,
// so the pair answers +0 here as there.
float srgb_clamp(float value) {
    return fmax(0.0f, fmin(1.0f, value));
}

// `MathF.Pow` is `(float)Math.Pow((double)x, (double)y)` on the pin's runtime.
float mathf_pow(float base, float exponent) {
    return static_cast<float>(
        std::pow(static_cast<double>(base), static_cast<double>(exponent)));
}

// The pin's unchecked `(int)vH` (18295). .NET 10 on x64 saturates: a NaN
// answers 0, an infinity or a value past the range answers the nearer bound,
// and the rest truncate toward zero. The C++ cast is undefined outside the
// range, so the bounds are taken by hand.
int32_t truncate_float(float value) {
    if (std::isnan(value)) {
        return 0;
    }
    if (value >= 2147483648.0f) {
        return std::numeric_limits<int32_t>::max();
    }
    if (value < -2147483648.0f) {
        return std::numeric_limits<int32_t>::min();
    }
    return static_cast<int32_t>(value);
}

// `ToSRGB`, the local function inside `llLinear2sRGB` (17071-17075): at or
// below 0.0031308f the line `c * 12.92f`, else
// `1.055f * (float)Math.Pow(c, 1.0 / 2.4) - 0.055f`. `Math.Pow` runs on
// doubles, so `c` widens and the answer narrows before the two float steps.
float to_srgb(float c) {
    if (c <= 0.0031308f) {
        return c * 12.92f;
    }
    return 1.055f * static_cast<float>(std::pow(static_cast<double>(c), 1.0 / 2.4)) - 0.055f;
}

// `ToLinear`, inside `llSRGB2Linear` (17084-17088). `(c + 0.055) / 1.055` and
// the exponent 2.4 are doubles, so the whole power runs in double and narrows
// once at the end.
float to_linear(float c) {
    if (c <= 0.04045f) {
        return c / 12.92f;
    }
    return static_cast<float>(std::pow((static_cast<double>(c) + 0.055) / 1.055, 2.4));
}

int ll_linear2srgb(lua_State *L) {
    // Phlox 17068-17080: each component through `ToSRGB`, then `Math.Max` over
    // `Math.Min`, which is `srgb_clamp` and not `clamp01`.
    const float *v = luaL_checkvector(L, 1);
    push_vector3(L, srgb_clamp(to_srgb(v[0])), srgb_clamp(to_srgb(v[1])), srgb_clamp(to_srgb(v[2])));
    return 1;
}

int ll_srgb2linear(lua_State *L) {
    // Phlox 17081-17093, and 21550 forwards `llsRGB2Linear` here.
    const float *v = luaL_checkvector(L, 1);
    push_vector3(L, srgb_clamp(to_linear(v[0])), srgb_clamp(to_linear(v[1])), srgb_clamp(to_linear(v[2])));
    return 1;
}

int ll_os_temperature2srgb(lua_State *L) {
    // Phlox 11960-11986. The two endpoints are literals there and the tests
    // are `<=` and `>=`, so 1000 and 40000 answer them and 6600 takes the
    // second branch. Every literal in the two polynomials carries an `f`
    // suffix, so the arithmetic is float; `MathF.Pow` widens and narrows
    // around the power. The `temp <= 19.0f` arm at 11972 cannot be reached,
    // because the `<= 1000f` test above has already returned; it is kept
    // because the pin has it, and the recording says so.
    float temp = (float)luaL_checknumber(L, 1);
    if (temp <= 1000.0f) {
        push_vector3(L, 1.0f, 0.0401f, 0.0f);
        return 1;
    }
    if (temp >= 40000.0f) {
        push_vector3(L, 0.3277f, 0.5022f, 1.0f);
        return 1;
    }
    if (temp < 6600.0f) {
        float green = temp - 1000.0f;
        green = ((((-7.87308e-13f * green) - 7.10085e-9f) * green) + 0.00022693f) * green +
                0.0374249f;
        green = clamp01(green);
        if (temp <= 19.0f) {
            push_vector3(L, 1.0f, green, 0.0f);
            return 1;
        }
        float blue = temp - 1900.0f;
        blue = ((((-5.97E-12f * blue) + 5.49E-08f) * blue) + 8.85465E-05f) * blue - 0.0058959f;
        blue = clamp01(blue);
        push_vector3(L, 1.0f, green, blue);
        return 1;
    }
    temp = 0.01f * (temp - 6000.0f);
    float red = 1.897315f * mathf_pow(temp, -0.346837f) + 0.0622044f;
    red = clamp01(red);
    float green = 1.261989f * mathf_pow(temp, -0.251708f) + 0.200836f;
    green = clamp01(green);
    push_vector3(L, red, green, 1.0f);
    return 1;
}

// `H2RGB` (18266-18273): one wrap on each side, then the four ranges in the
// pin's order. The products are left-associative in both languages, so
// `(v2 - v1) * 6.0f * vH` is the pin's `(v2 - v1) * 6f * vH`.
float h2rgb(float v1, float v2, float vH) {
    if (vH < 0.0f) {
        vH += 1.0f;
    }
    if (vH > 1.0f) {
        vH -= 1.0f;
    }
    if ((6.0f * vH) < 1.0f) {
        return (v1 + (v2 - v1) * 6.0f * vH);
    }
    if ((2.0f * vH) < 1.0f) {
        return (v2);
    }
    if ((3.0f * vH) < 2.0f) {
        return (v1 + (v2 - v1) * ((2.0f / 3.0f) - vH) * 6.0f);
    }
    return v1;
}

// `HSL_TO_RGB` (18275-18287). `1 + S` and `2 * L` are float because the int
// literals convert, and a zero saturation answers the lightness three times.
void hsl_to_rgb(float h, float s, float l, float out[3]) {
    if (s == 0.0f) {
        out[0] = l;
        out[1] = l;
        out[2] = l;
        return;
    }
    float v2 = (l < 0.5f) ? (l * (1.0f + s)) : ((l + s) - (s * l));
    float v1 = 2.0f * l - v2;
    out[0] = h2rgb(v1, v2, h + (1.0f / 3.0f));
    out[1] = h2rgb(v1, v2, h);
    out[2] = h2rgb(v1, v2, h - (1.0f / 3.0f));
}

// `HSV_TO_RGB` (18289-18311). `if (vH == 6) vH = 0` catches only the exact
// six, so a value just past it and a negative one both fall to the last arm;
// the cast saturates as .NET does, and `vH - i` converts the int to float.
void hsv_to_rgb(float h, float s, float v, float out[3]) {
    if (s == 0.0f) {
        out[0] = v;
        out[1] = v;
        out[2] = v;
        return;
    }
    float vH = h * 6.0f;
    if (vH == 6.0f) {
        vH = 0.0f;
    }
    int32_t i = truncate_float(vH);
    float fraction = vH - static_cast<float>(i);
    float v1 = v * (1.0f - s);
    float v2 = v * (1.0f - s * fraction);
    float v3 = v * (1.0f - s * (1.0f - fraction));
    if (i == 0) {
        out[0] = v;
        out[1] = v3;
        out[2] = v1;
    } else if (i == 1) {
        out[0] = v2;
        out[1] = v;
        out[2] = v1;
    } else if (i == 2) {
        out[0] = v1;
        out[1] = v;
        out[2] = v3;
    } else if (i == 3) {
        out[0] = v1;
        out[1] = v2;
        out[2] = v;
    } else if (i == 4) {
        out[0] = v3;
        out[1] = v1;
        out[2] = v;
    } else {
        out[0] = v;
        out[1] = v1;
        out[2] = v2;
    }
}

// `RGB_TO_HSV` (18313-18334). `S = delta / max` divides by zero when the
// largest component is zero and another is not, which answers an infinity or a
// NaN as IEEE does on both sides. The value is the maximum before the delta
// test, as the pin initialises it.
void rgb_to_hsv(float r, float g, float b, float out[3]) {
    float minimum = fmin(fmin(r, g), b);
    float maximum = fmax(fmax(r, g), b);
    float delta = maximum - minimum;
    float h = 0.0f;
    float s = 0.0f;
    float v = maximum;
    if (delta != 0.0f) {
        s = delta / maximum;
        float vr = (((maximum - r) / 6.0f) + (maximum / 2.0f)) / delta;
        float vg = (((maximum - g) / 6.0f) + (maximum / 2.0f)) / delta;
        float vb = (((maximum - b) / 6.0f) + (maximum / 2.0f)) / delta;
        if (r == maximum) {
            h = vb - vg;
        } else if (g == maximum) {
            h = (1.0f / 3.0f) + vr - vb;
        } else if (b == maximum) {
            h = (2.0f / 3.0f) + vg - vr;
        }
        if (h < 0.0f) {
            h += 1.0f;
        }
        if (h > 1.0f) {
            h -= 1.0f;
        }
    }
    out[0] = h;
    out[1] = s;
    out[2] = v;
}

// `RGB_TO_HSL` (18336-18357). The same shape with `L = (max + min) / 2` and
// the saturation split at 0.5; the pin compares `max == R` here and `R == max`
// in `RGB_TO_HSV`, which is the same float comparison in both orders.
void rgb_to_hsl(float r, float g, float b, float out[3]) {
    float minimum = fmin(fmin(r, g), b);
    float maximum = fmax(fmax(r, g), b);
    float delta = maximum - minimum;
    float h = 0.0f;
    float s = 0.0f;
    float l = (maximum + minimum) / 2.0f;
    if (delta != 0.0f) {
        s = (l < 0.5f) ? (delta / (maximum + minimum)) : (delta / (2.0f - maximum - minimum));
        float vr = (((maximum - r) / 6.0f) + (maximum / 2.0f)) / delta;
        float vg = (((maximum - g) / 6.0f) + (maximum / 2.0f)) / delta;
        float vb = (((maximum - b) / 6.0f) + (maximum / 2.0f)) / delta;
        if (maximum == r) {
            h = vb - vg;
        } else if (maximum == g) {
            h = (1.0f / 3.0f) + vr - vb;
        } else if (maximum == b) {
            h = (2.0f / 3.0f) + vg - vr;
        }
        if (h < 0.0f) {
            h += 1.0f;
        }
        if (h > 1.0f) {
            h -= 1.0f;
        }
    }
    out[0] = h;
    out[1] = s;
    out[2] = l;
}

int ll_iw_color_convert(lua_State *L) {
    // Phlox 18245-18256. The same space answers the input unchanged; a source
    // space of 1 or 2 converts to RGB first and a target space of 1 or 2
    // converts out of RGB. Any other space number is treated as already RGB on
    // both sides, so 0 to 0, 3 to 3 and 5 to 1 all answer what they say.
    const float *input = luaL_checkvector(L, 1);
    int32_t color1 = pure_int(L, 2);
    int32_t color2 = pure_int(L, 3);
    float r = input[0];
    float g = input[1];
    float b = input[2];
    float out[3];
    if (color1 == color2) {
        push_vector3(L, r, g, b);
        return 1;
    }
    if (color1 == 1) {
        hsl_to_rgb(r, g, b, out);
        r = out[0];
        g = out[1];
        b = out[2];
    } else if (color1 == 2) {
        hsv_to_rgb(r, g, b, out);
        r = out[0];
        g = out[1];
        b = out[2];
    }
    if (color2 == 1) {
        rgb_to_hsl(r, g, b, out);
    } else if (color2 == 2) {
        rgb_to_hsv(r, g, b, out);
    } else {
        push_vector3(L, r, g, b);
        return 1;
    }
    push_vector3(L, out[0], out[1], out[2]);
    return 1;
}

// The 175 `KnownColor` names `System.Drawing.Color.FromName` resolves, each
// with its R, G and B. Generated from the pin's runtime, not recalled; see the
// comment above `ll_iw_name_to_color` and docs/found/Q344.md for how.
struct KnownColour {
    const char *name;
    uint8_t r;
    uint8_t g;
    uint8_t b;
};

const KnownColour kKnownColours[] = {
    {"ActiveBorder", 212, 208, 200},
    {"ActiveCaption", 0, 84, 227},
    {"ActiveCaptionText", 255, 255, 255},
    {"AppWorkspace", 128, 128, 128},
    {"Control", 236, 233, 216},
    {"ControlDark", 172, 168, 153},
    {"ControlDarkDark", 113, 111, 100},
    {"ControlLight", 241, 239, 226},
    {"ControlLightLight", 255, 255, 255},
    {"ControlText", 0, 0, 0},
    {"Desktop", 0, 78, 152},
    {"GrayText", 172, 168, 153},
    {"Highlight", 49, 106, 197},
    {"HighlightText", 255, 255, 255},
    {"HotTrack", 0, 0, 128},
    {"InactiveBorder", 212, 208, 200},
    {"InactiveCaption", 122, 150, 223},
    {"InactiveCaptionText", 216, 228, 248},
    {"Info", 255, 255, 225},
    {"InfoText", 0, 0, 0},
    {"Menu", 255, 255, 255},
    {"MenuText", 0, 0, 0},
    {"ScrollBar", 212, 208, 200},
    {"Window", 255, 255, 255},
    {"WindowFrame", 0, 0, 0},
    {"WindowText", 0, 0, 0},
    {"Transparent", 255, 255, 255},
    {"AliceBlue", 240, 248, 255},
    {"AntiqueWhite", 250, 235, 215},
    {"Aqua", 0, 255, 255},
    {"Aquamarine", 127, 255, 212},
    {"Azure", 240, 255, 255},
    {"Beige", 245, 245, 220},
    {"Bisque", 255, 228, 196},
    {"Black", 0, 0, 0},
    {"BlanchedAlmond", 255, 235, 205},
    {"Blue", 0, 0, 255},
    {"BlueViolet", 138, 43, 226},
    {"Brown", 165, 42, 42},
    {"BurlyWood", 222, 184, 135},
    {"CadetBlue", 95, 158, 160},
    {"Chartreuse", 127, 255, 0},
    {"Chocolate", 210, 105, 30},
    {"Coral", 255, 127, 80},
    {"CornflowerBlue", 100, 149, 237},
    {"Cornsilk", 255, 248, 220},
    {"Crimson", 220, 20, 60},
    {"Cyan", 0, 255, 255},
    {"DarkBlue", 0, 0, 139},
    {"DarkCyan", 0, 139, 139},
    {"DarkGoldenrod", 184, 134, 11},
    {"DarkGray", 169, 169, 169},
    {"DarkGreen", 0, 100, 0},
    {"DarkKhaki", 189, 183, 107},
    {"DarkMagenta", 139, 0, 139},
    {"DarkOliveGreen", 85, 107, 47},
    {"DarkOrange", 255, 140, 0},
    {"DarkOrchid", 153, 50, 204},
    {"DarkRed", 139, 0, 0},
    {"DarkSalmon", 233, 150, 122},
    {"DarkSeaGreen", 143, 188, 143},
    {"DarkSlateBlue", 72, 61, 139},
    {"DarkSlateGray", 47, 79, 79},
    {"DarkTurquoise", 0, 206, 209},
    {"DarkViolet", 148, 0, 211},
    {"DeepPink", 255, 20, 147},
    {"DeepSkyBlue", 0, 191, 255},
    {"DimGray", 105, 105, 105},
    {"DodgerBlue", 30, 144, 255},
    {"Firebrick", 178, 34, 34},
    {"FloralWhite", 255, 250, 240},
    {"ForestGreen", 34, 139, 34},
    {"Fuchsia", 255, 0, 255},
    {"Gainsboro", 220, 220, 220},
    {"GhostWhite", 248, 248, 255},
    {"Gold", 255, 215, 0},
    {"Goldenrod", 218, 165, 32},
    {"Gray", 128, 128, 128},
    {"Green", 0, 128, 0},
    {"GreenYellow", 173, 255, 47},
    {"Honeydew", 240, 255, 240},
    {"HotPink", 255, 105, 180},
    {"IndianRed", 205, 92, 92},
    {"Indigo", 75, 0, 130},
    {"Ivory", 255, 255, 240},
    {"Khaki", 240, 230, 140},
    {"Lavender", 230, 230, 250},
    {"LavenderBlush", 255, 240, 245},
    {"LawnGreen", 124, 252, 0},
    {"LemonChiffon", 255, 250, 205},
    {"LightBlue", 173, 216, 230},
    {"LightCoral", 240, 128, 128},
    {"LightCyan", 224, 255, 255},
    {"LightGoldenrodYellow", 250, 250, 210},
    {"LightGray", 211, 211, 211},
    {"LightGreen", 144, 238, 144},
    {"LightPink", 255, 182, 193},
    {"LightSalmon", 255, 160, 122},
    {"LightSeaGreen", 32, 178, 170},
    {"LightSkyBlue", 135, 206, 250},
    {"LightSlateGray", 119, 136, 153},
    {"LightSteelBlue", 176, 196, 222},
    {"LightYellow", 255, 255, 224},
    {"Lime", 0, 255, 0},
    {"LimeGreen", 50, 205, 50},
    {"Linen", 250, 240, 230},
    {"Magenta", 255, 0, 255},
    {"Maroon", 128, 0, 0},
    {"MediumAquamarine", 102, 205, 170},
    {"MediumBlue", 0, 0, 205},
    {"MediumOrchid", 186, 85, 211},
    {"MediumPurple", 147, 112, 219},
    {"MediumSeaGreen", 60, 179, 113},
    {"MediumSlateBlue", 123, 104, 238},
    {"MediumSpringGreen", 0, 250, 154},
    {"MediumTurquoise", 72, 209, 204},
    {"MediumVioletRed", 199, 21, 133},
    {"MidnightBlue", 25, 25, 112},
    {"MintCream", 245, 255, 250},
    {"MistyRose", 255, 228, 225},
    {"Moccasin", 255, 228, 181},
    {"NavajoWhite", 255, 222, 173},
    {"Navy", 0, 0, 128},
    {"OldLace", 253, 245, 230},
    {"Olive", 128, 128, 0},
    {"OliveDrab", 107, 142, 35},
    {"Orange", 255, 165, 0},
    {"OrangeRed", 255, 69, 0},
    {"Orchid", 218, 112, 214},
    {"PaleGoldenrod", 238, 232, 170},
    {"PaleGreen", 152, 251, 152},
    {"PaleTurquoise", 175, 238, 238},
    {"PaleVioletRed", 219, 112, 147},
    {"PapayaWhip", 255, 239, 213},
    {"PeachPuff", 255, 218, 185},
    {"Peru", 205, 133, 63},
    {"Pink", 255, 192, 203},
    {"Plum", 221, 160, 221},
    {"PowderBlue", 176, 224, 230},
    {"Purple", 128, 0, 128},
    {"Red", 255, 0, 0},
    {"RosyBrown", 188, 143, 143},
    {"RoyalBlue", 65, 105, 225},
    {"SaddleBrown", 139, 69, 19},
    {"Salmon", 250, 128, 114},
    {"SandyBrown", 244, 164, 96},
    {"SeaGreen", 46, 139, 87},
    {"SeaShell", 255, 245, 238},
    {"Sienna", 160, 82, 45},
    {"Silver", 192, 192, 192},
    {"SkyBlue", 135, 206, 235},
    {"SlateBlue", 106, 90, 205},
    {"SlateGray", 112, 128, 144},
    {"Snow", 255, 250, 250},
    {"SpringGreen", 0, 255, 127},
    {"SteelBlue", 70, 130, 180},
    {"Tan", 210, 180, 140},
    {"Teal", 0, 128, 128},
    {"Thistle", 216, 191, 216},
    {"Tomato", 255, 99, 71},
    {"Turquoise", 64, 224, 208},
    {"Violet", 238, 130, 238},
    {"Wheat", 245, 222, 179},
    {"White", 255, 255, 255},
    {"WhiteSmoke", 245, 245, 245},
    {"Yellow", 255, 255, 0},
    {"YellowGreen", 154, 205, 50},
    {"ButtonFace", 240, 240, 240},
    {"ButtonHighlight", 255, 255, 255},
    {"ButtonShadow", 160, 160, 160},
    {"GradientActiveCaption", 185, 209, 234},
    {"GradientInactiveCaption", 215, 228, 242},
    {"MenuBar", 240, 240, 240},
    {"MenuHighlight", 51, 153, 255},
    {"RebeccaPurple", 102, 51, 153},
};

// The lookup is an ordinal-ignore-case comparison over the table and nothing
// else: the pin resolves no name outside the enum, has no `Grey` spellings, no
// trimming and no alias, and a name it does not know answers ARGB 0. The table
// keeps the canonical `KnownColor` spelling so a reader can check a row against
// the runtime, and A-Z folds on the entry side against the input the caller has
// already lower-cased. Every table name is ASCII letters, and the pin's lookup
// folds ASCII A-Z and nothing else, which is not the same as Unicode simple case:
// a scan of all 1,112,064 code points finds exactly two non-ASCII scalars whose
// invariant case fold is an ASCII letter, U+017F which upper-cases to `S` and
// U+212A which lower-cases to `k`, and `Color.FromName` resolves neither in any
// of the 1,650 substitutions made for each of them. The recording pins that with
// `name_long_s_sienna` and `name_kelvin_khaki`, both answering the unknown-name
// vector, so a port folding case the Unicode way answers Sienna and Khaki there
// and fails; the measurement, and two earlier probes of it that were wrong, are
// in docs/found/Q344.md.
const KnownColour *find_known_colour(const char *folded, size_t len) {
    for (const KnownColour &entry : kKnownColours) {
        size_t at = 0;
        while (at < len && entry.name[at] != '\0') {
            char right = entry.name[at];
            if (right >= 'A' && right <= 'Z') {
                right = static_cast<char>(right - 'A' + 'a');
            }
            if (folded[at] != right) {
                break;
            }
            ++at;
        }
        if (at == len && entry.name[at] == '\0') {
            return &entry;
        }
    }
    return nullptr;
}

int ll_iw_name_to_color(lua_State *L) {
    // Phlox 18257-18262: `Color.FromName(name.Replace(" ", null))`, then R, G
    // and B over 255. The replacement deletes every U+0020 and nothing else —
    // a tab, a line feed and a Unicode space all survive and make the name
    // unresolvable — so "White Smoke", "Re d" and "  Red  " reach the table and
    // "white smoke" does not. `Transparent` has alpha 0 and RGB 255, so it
    // answers white, not black. A name the table does not have answers ARGB 0,
    // so the vector is <0, 0, 0>.
    //
    // The bound is `pure_string`'s: an LSL string is at most
    // FERROAN_EXECUTOR_CHUNK_BYTES (ferroan_executor.h 28, 1 MiB), and
    // deleting spaces only shrinks it, so the buffer below is at most that.
    size_t len = 0;
    const uint8_t *text = pure_string(L, 1, &len);
    std::string folded;
    folded.reserve(len);
    for (size_t i = 0; i < len; ++i) {
        const uint8_t byte = text[i];
        if (byte == 0x20) {
            continue;
        }
        folded.push_back(static_cast<char>(byte));
    }
    for (char &c : folded) {
        if (c >= 'A' && c <= 'Z') {
            c = static_cast<char>(c - 'A' + 'a');
        }
    }
    const KnownColour *entry = find_known_colour(folded.c_str(), folded.size());
    const float r = entry == nullptr ? 0.0f : static_cast<float>(entry->r) / 255.0f;
    const float g = entry == nullptr ? 0.0f : static_cast<float>(entry->g) / 255.0f;
    const float b = entry == nullptr ? 0.0f : static_cast<float>(entry->b) / 255.0f;
    push_vector3(L, r, g, b);
    return 1;
}

// The three `ll` colour spellings, on both builtin tables where the F1.3 and
// F1.5 families install.
void register_colour(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        pure_set(L, "Linear2sRGB", ll_linear2srgb);
        pure_set(L, "SRGB2Linear", ll_srgb2linear);
        pure_set(L, "sRGB2Linear", ll_srgb2linear);
    }
    lua_pop(L, 1);
}

// The two `iw` names, each under the cut name an SLua script calls and the full
// name the patched LSL compiler imports (D167), the shape `register_iw` uses.
void register_iw_colour(lua_State *L) {
    lua_getglobal(L, "iw");
    if (!lua_istable(L, -1)) {
        lua_pop(L, 1);
        lua_newtable(L);
    }
    // The table stays on the stack while the entries go in; `lua_setglobal`
    // pops it last, so both paths leave the stack where they found it.
    pure_set(L, "ColorConvert", ll_iw_color_convert);
    pure_set(L, "NameToColor", ll_iw_name_to_color);
    pure_set(L, "iwColorConvert", ll_iw_color_convert);
    pure_set(L, "iwNameToColor", ll_iw_name_to_color);
    lua_setglobal(L, "iw");
}

// The one `os*` name this row delivers. `register_ossl` gives every declared
// name it has not already bound the placeholder, so this runs before it, and
// `osTemperature2sRGB` is ungated in the pin, so there is no gate check here.
void register_ossl_colour(lua_State *L) {
    lua_getglobal(L, "ossl");
    if (!lua_istable(L, -1)) {
        lua_pop(L, 1);
        lua_newtable(L);
    }
    pure_set(L, "osTemperature2sRGB", ll_os_temperature2srgb);
    lua_setglobal(L, "ossl");
}

// The F1.10 colour family installs at the same three sites as the F1.2, F1.3
// and F1.5 families, and before `register_ossl`, which keeps a name a row has
// already bound.
void populate_colour(IEnvironment &, lua_State *L) {
    register_colour(L, "ll");
    register_colour(L, "llcompat");
    register_iw_colour(L);
    register_ossl_colour(L);
}

// ── Game control, floaters and point-at (P4.G9.7, Q481) ───────────────────

// The pin's game-control getters read what a viewer sends about its game
// controller. No viewer sends it to this region, so every call is the case
// the SL wiki (LlGetGameControlMode) documents as -1: the script has no
// game-control data for the avatar (LSLSystemAPI.cs 10534-10543; the pin's
// own MissingLlFunctionTests.cs answers -1, an empty list and 0 for an
// avatar key, a random key and "not a key" alike). The three bodies ignore
// their argument, so these bindings read none either: a key and a string
// answer the same, as at the pin, and the engine's `key id` declaration
// (builtins.txt 124-126) needs no marshalling.

// The pin's NotImplemented (LSLSystemAPI.cs 278) shouts
// "Command not implemented: <name>" through ScriptShoutError (275-279), and
// ShoutError (658-662) prefixes "Script error: " and sends it on
// DEBUG_CHANNEL. The shout goes through this environment's own `ll.Say`, so
// it lands where a script's say lands; an environment without one (the
// quanta print record) drops it, the way the OSSL placeholder's shout does.
// The 15 ms chat pause ScriptShoutError adds is not modelled, as the say
// throttle is not (the strings recording's note).
void shout_not_implemented(lua_State *L, const char *name) {
    lua_getglobal(L, "ll");
    if (lua_istable(L, -1)) {
        lua_rawgetfield(L, -1, "Say");
        if (lua_isfunction(L, -1)) {
            luaSL_pushnativeinteger(L, kDebugChannel);
            // Neither call below may run with a Rust-owned container live.
            // `lua_pushfstring` interns its text and the memory check can
            // refuse the interning with the VM's longjmp, and `lua_call`
            // runs the environment's `ll.Say`; that refusal is one no C++
            // catch sees, so nothing Rust-owned may exist when it fires (the
            // rule `pure_invoke`'s comment states). The stack owns the text
            // instead, through the collector.
            lua_pushfstring(L, "Script error: Command not implemented: %s", name);
            lua_call(L, 2, 0);
        } else {
            lua_pop(L, 1);
        }
    }
    lua_pop(L, 1);
}

// llGetGameControlMode (LSLSystemAPI.cs 10537): -1, the wiki's no-data read.
int ll_get_game_control_mode(lua_State *L) {
    luaSL_pushnativeinteger(L, -1);
    return 1;
}

// llGetGameControlModeAxes (LSLSystemAPI.cs 10539): a new empty LSLList, the
// same "no data" read. An empty LSL list is an empty table, the way the
// engine's list functions read one (`lll.cpp` 547-553 checks `LUA_TTABLE` and
// takes the length with `lua_objlen`) and the way push_lsl_default answers one.
int ll_get_game_control_mode_axes(lua_State *L) {
    lua_createtable(L, 0, 0);
    return 1;
}

// llGetGameControlModeButtons (LSLSystemAPI.cs 10541): 0, the same read.
int ll_get_game_control_mode_buttons(lua_State *L) {
    luaSL_pushnativeinteger(L, 0);
    return 1;
}

// llPointAt (LSLSystemAPI.cs 11328): `NotImplemented("llPointAt")`. The
// vector argument is not read, as at the pin. YEngine's copy is an empty
// body (LSL_Api.cs 4696-4698); Phlox is the reference (D124), so the shout
// is the recorded behaviour and the YEngine difference is not the pass rule.
int ll_point_at(lua_State *L) {
    shout_not_implemented(L, "llPointAt");
    return 0;
}

// llStopPointAt (LSLSystemAPI.cs 11329): `NotImplemented("llStopPointAt")`,
// as above. YEngine's copy is an empty body (LSL_Api.cs 4700-4702).
int ll_stop_point_at(lua_State *L) {
    shout_not_implemented(L, "llStopPointAt");
    return 0;
}

// llOpenFloater (LSLSystemAPI.cs 21169-21188): the pin sends the granter's
// viewer a LoadURL when the URL is not empty and the granter is present and
// not a child agent. The harness has no granter, so the recorded behaviour
// is the silent case, and Ferroan's scripting layer has no LoadURL packet
// path at all, so the call is the silent no-op the recording shows;
// docs/found/Q481.md records the unported branch. The pin declares it void
// (ISystemAPI.cs 1066, Defaults.cs 4510-4516) and the engine's table now says
// the same: it ships `integer` at builtins.txt 324 and
// slua-patch/ll-declarations.patch corrects the copy, so an expression that
// uses the call's value does not compile here either. The engine refuses a
// void call's value where one is needed ("May not cast none to string",
// logger.cc 209), as it refuses llCloseFloater's and llPointAt's, and the VM
// therefore never reads a result slot from this call, which answers nothing,
// as the pin's body does. A statement call discards nothing either way and the
// recording's is one.
int ll_open_floater(lua_State *L) {
    (void)L;
    return 0;
}

// llCloseFloater (LSLSystemAPI.cs 21190-21194): the pin's stub — a viewer-
// dependent close with no reliable protocol message, so it does nothing. The
// pinned engine's builtins.txt does not declare this name (it is one of the
// Phlox-only `ll` names), so slua-patch/ll-builtins.txt declares it for the
// build; without that declaration an LSL script calling it does not compile
// here while the pin compiles it.
int ll_close_floater(lua_State *L) {
    (void)L;
    return 0;
}

// The seven install into both builtin tables, at the same three sites the
// F1.2, F1.3 and F1.5 families install (Q336, Q337, Q339), so a scheduled
// script and a default script resolve them the same way.
void register_game_control(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_get_game_control_mode, "GetGameControlMode");
        lua_rawsetfield(L, -2, "GetGameControlMode");
        lua_pushcfunction(L, ll_get_game_control_mode_axes, "GetGameControlModeAxes");
        lua_rawsetfield(L, -2, "GetGameControlModeAxes");
        lua_pushcfunction(L, ll_get_game_control_mode_buttons, "GetGameControlModeButtons");
        lua_rawsetfield(L, -2, "GetGameControlModeButtons");
        lua_pushcfunction(L, ll_point_at, "PointAt");
        lua_rawsetfield(L, -2, "PointAt");
        lua_pushcfunction(L, ll_stop_point_at, "StopPointAt");
        lua_rawsetfield(L, -2, "StopPointAt");
        lua_pushcfunction(L, ll_open_floater, "OpenFloater");
        lua_rawsetfield(L, -2, "OpenFloater");
        lua_pushcfunction(L, ll_close_floater, "CloseFloater");
        lua_rawsetfield(L, -2, "CloseFloater");
    }
    lua_pop(L, 1);
}

void populate_game_control(IEnvironment &, lua_State *L) {
    register_game_control(L, "ll");
    register_game_control(L, "llcompat");
}

// ── Structural list edits (P4.F2.2, Q355) ──────────────────────────────────

// Phlox at Pin10 7dbaf74dd6 states the six in LSLSystemAPI.cs: the range
// rule `NormaliseLslRange` and `InLslRange` (15579-15586), `llList2List`
// and `llDeleteSubList` (16097-16117), `llList2ListStrided` and
// `llListInsertList` (16211-16239), `llList2ListSlice` (16301-16321) and
// `llListReplaceList` (16363-16388). The engine has its own `List2List`,
// `DeleteSubList`, `ListInsertList` and `ListReplaceList` (VM/src/lll.cpp
// 320-608) with Halcyon-derived edge behaviour, and no `List2ListStrided`
// or `List2ListSlice` builtin at all. As the Q336 integer family does,
// the replacements below state the pin's rule itself and keep the contract
// in one place. The row's seventh name, `osOldList2ListStrided`
// (11992-12025), waits on the `ossl` routing: D10 puts the OSSL surface on
// that table, the row lists a P4.16 dependency for it, and the manager's
// standing order of 8 December holds the os* halves of mixed rows until the
// Q418 compiler patch lands (docs/found/Q355.md). Its nine recorded cases
// stay in the fixture as recorded-but-pending for the row that registers
// the body under `ossl`.
//
// A list is a table whose elements are the LSL world's typed TValues
// (llsl.h, LSLIType); the raw API copies an element exactly, the way the
// engine's own builtins copy with `setobj`. A list length comes from the
// table the script already holds, and the engine's memory limit bounds
// what a script can build (kDefaultMemoryLimit, Script.h), so every size
// below is a sum of two existing lengths and every loop is bounded by a
// length the VM already charged for.

// InLslRange (LSLSystemAPI.cs 15585-15586): a normal range takes
// [start, end]; an inverted one takes everything outside (end, start).
bool in_lsl_range(int index, int start, int end) {
    return start <= end ? (index >= start && index <= end)
                        : (index <= end || index >= start);
}

// NormaliseLslRange (LSLSystemAPI.cs 15579-15582): a negative index has
// the length added once. The start is negative and the length is not, so
// the sum cannot overflow; an index still outside selects nothing.
void normalise_lsl_range(int length, int *start, int *end) {
    if (*start < 0) *start += length;
    if (*end < 0) *end += length;
}

// The selection llList2List states (LSLSystemAPI.cs 16097-16106), left on
// top of the stack as a new list. `src` is the source list's stack index
// and `len` its length; `keep` false states llDeleteSubList (16108-16117),
// the complement. A count pass runs first so the result is built at its
// exact size, the way the engine's own list2list pre-sizes with
// `lua_createtable`, and a fill pass then copies from the source; the
// predicate is pure integer arithmetic, so both passes select the same
// indexes in the same order. No buffer this code owns is live across the
// VM's calls: a refusal at the memory limit is the VM's longjmp (build.rs
// keeps LUA_USE_LONGJMP), which skips every C++ destructor, so a collected
// index buffer would be abandoned native memory the script's account never
// sees — the rule the pure family's comments above state.
void push_lsl_selection(lua_State *L, int src, int len, int start, int end, bool keep) {
    if (len == 0) {
        // Phlox: a null or empty source is an empty list.
        lua_newtable(L);
        return;
    }
    normalise_lsl_range(len, &start, &end);
    int picked = 0;
    for (int i = 0; i < len; i++) {
        if (in_lsl_range(i, start, end) == keep) {
            picked++;
        }
    }
    lua_createtable(L, picked, 0);
    int k = 0;
    for (int i = 0; i < len; i++) {
        if (in_lsl_range(i, start, end) == keep) {
            lua_rawgeti(L, src, i + 1);
            lua_rawseti(L, -2, ++k);
        }
    }
}

int ll_list2list(lua_State *L) {
    luaL_checkstack(L, 3, "list conversion");
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    int start = static_cast<int>(luaL_checkinteger(L, 2));
    int end = static_cast<int>(luaL_checkinteger(L, 3));
    push_lsl_selection(L, 1, len, start, end, true);
    return 1;
}

int ll_deletesublist(lua_State *L) {
    luaL_checkstack(L, 3, "list slice");
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    int start = static_cast<int>(luaL_checkinteger(L, 2));
    int end = static_cast<int>(luaL_checkinteger(L, 3));
    push_lsl_selection(L, 1, len, start, end, false);
    return 1;
}

int ll_list2liststrided(lua_State *L) {
    luaL_checkstack(L, 3, "list stride");
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    if (len == 0) {
        lua_newtable(L);
        return 1;
    }
    int start = static_cast<int>(luaL_checkinteger(L, 2));
    int end = static_cast<int>(luaL_checkinteger(L, 3));
    int stride = static_cast<int>(luaL_checkinteger(L, 4));
    // Phlox (16211-16226): a stride under 1 is taken as 1; the range is
    // normalised once; a start past end is not an exclusion range but
    // start 0 and end len-1; the selected indexes are the multiples of
    // the stride inside the range. The pin computes the first multiple in
    // long arithmetic so the sum cannot overflow; int64 answers the same
    // value here, and the loop bound keeps the index inside the list.
    if (stride < 1) stride = 1;
    normalise_lsl_range(len, &start, &end);
    if (start > end) {
        start = 0;
        end = len - 1;
    }
    int64_t first = ((int64_t)std::max(start, 0) + stride - 1) / stride * stride;
    int64_t last = std::min(end, len - 1);
    // The count pass, the table at its exact size and the fill walk the
    // same indexes, and no buffer this code owns is live across the VM's
    // calls (the rule push_lsl_selection's comment states). The walk's
    // `i < len` bound keeps the cast to the source index inside the list.
    int picked = 0;
    for (int64_t i = first; i <= last && i < len; i += stride) {
        picked++;
    }
    lua_createtable(L, picked, 0);
    int k = 0;
    for (int64_t i = first; i <= last && i < len; i += stride) {
        lua_rawgeti(L, 1, static_cast<int>(i) + 1);
        lua_rawseti(L, -2, ++k);
    }
    return 1;
}

int ll_listinsertlist(lua_State *L) {
    luaL_checkstack(L, 4, "list insert");
    luaL_checktype(L, 1, LUA_TTABLE);
    luaL_checktype(L, 2, LUA_TTABLE);
    int dest_len = lua_objlen(L, 1);
    int src_len = lua_objlen(L, 2);
    int start = static_cast<int>(luaL_checkinteger(L, 3));
    if (src_len == 0) {
        // Phlox (16228-16239): an empty source returns the destination.
        // The engine clones rather than handing back the caller's table
        // (lll.cpp 505-512); LSL lists are immutable, so the clone is the
        // same value.
        int clone_len = dest_len;
        lua_createtable(L, clone_len, 0);
        for (int i = 0; i < clone_len; i++) {
            lua_rawgeti(L, 1, i + 1);
            lua_rawseti(L, -2, i + 1);
        }
        return 1;
    }
    // A negative start has the length added once and clamps into
    // [0, len]; a start past the end clamps to the end.
    if (start < 0) start += dest_len;
    if (start < 0) start = 0;
    if (start > dest_len) start = dest_len;
    int wanted = dest_len + src_len;
    lua_createtable(L, wanted, 0);
    int n = 0;
    for (int i = 0; i < start; i++) {
        lua_rawgeti(L, 1, i + 1);
        lua_rawseti(L, -2, ++n);
    }
    for (int i = 0; i < src_len; i++) {
        lua_rawgeti(L, 2, i + 1);
        lua_rawseti(L, -2, ++n);
    }
    for (int i = start; i < dest_len; i++) {
        lua_rawgeti(L, 1, i + 1);
        lua_rawseti(L, -2, ++n);
    }
    return 1;
}

int ll_list2listslice(lua_State *L) {
    luaL_checkstack(L, 4, "list slice");
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    if (len == 0) {
        lua_newtable(L);
        return 1;
    }
    int start = static_cast<int>(luaL_checkinteger(L, 2));
    int end = static_cast<int>(luaL_checkinteger(L, 3));
    int stride = static_cast<int>(luaL_checkinteger(L, 4));
    int slice_index = static_cast<int>(luaL_checkinteger(L, 5));
    // Phlox (16301-16321): a stride under 1 is taken as 1; a negative
    // slice_index counts back from the stride's end, even when the stride
    // runs past the list; an index outside -stride .. stride-1 selects
    // nothing; the range itself is llList2List's exclusion range,
    // inverted included.
    if (stride < 1) stride = 1;
    if (slice_index < 0) slice_index += stride;
    if (slice_index < 0 || slice_index >= stride) {
        lua_newtable(L);
        return 1;
    }
    // The range first, as its own list (the pin reads `llList2List(src,
    // start, end).Data`), then `slice_index` of each stride. The slice
    // index walks the range's length, which the selection already bounded;
    // the walk is wide because the pin's is `long` and `i += stride` must
    // not overflow an int on the way past the end.
    push_lsl_selection(L, 1, len, start, end, true);
    int range_len = lua_objlen(L, -1);
    int64_t wanted = 0;
    for (int64_t i = slice_index; i < range_len; i += stride) wanted++;
    lua_createtable(L, static_cast<int>(wanted), 0);
    int n = 0;
    for (int64_t i = slice_index; i < range_len; i += stride) {
        lua_rawgeti(L, -2, static_cast<int>(i) + 1);
        lua_rawseti(L, -2, ++n);
    }
    lua_remove(L, -2); // the range list
    return 1;
}

int ll_listreplacelist(lua_State *L) {
    luaL_checkstack(L, 4, "list replace");
    luaL_checktype(L, 1, LUA_TTABLE);
    luaL_checktype(L, 2, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    int src_len = lua_objlen(L, 2);
    int start = static_cast<int>(luaL_checkinteger(L, 3));
    int end = static_cast<int>(luaL_checkinteger(L, 4));
    // Phlox (16363-16388): the exclusion range. A normal range replaces
    // [start, end] with the source, keeping the head before the insert
    // point and the tail after the end. An inverted range keeps what lies
    // between end and start and puts the source after it. The tail bound
    // `end >= len ? len : max(end + 1, insert_at)` never computes end + 1
    // at INT_MAX, because that arm needs end < len.
    normalise_lsl_range(len, &start, &end);
    int wanted = 0;
    int insert_at = 0;
    int tail_from = 0;
    int keep_from = 0;
    int keep_to = 0;
    if (start <= end) {
        insert_at = std::min(std::max(start, 0), len);
        tail_from = end >= len ? len : std::max(end + 1, insert_at);
        wanted = insert_at + src_len + (len - tail_from);
    } else {
        keep_from = std::max(end + 1, 0);
        keep_to = std::min(start, len);
        wanted = (keep_to > keep_from ? keep_to - keep_from : 0) + src_len;
    }
    lua_createtable(L, wanted, 0);
    int n = 0;
    if (start <= end) {
        for (int i = 0; i < insert_at; i++) {
            lua_rawgeti(L, 1, i + 1);
            lua_rawseti(L, -2, ++n);
        }
        for (int i = 0; i < src_len; i++) {
            lua_rawgeti(L, 2, i + 1);
            lua_rawseti(L, -2, ++n);
        }
        for (int i = tail_from; i < len; i++) {
            lua_rawgeti(L, 1, i + 1);
            lua_rawseti(L, -2, ++n);
        }
    } else {
        for (int i = keep_from; i < keep_to; i++) {
            lua_rawgeti(L, 1, i + 1);
            lua_rawseti(L, -2, ++n);
        }
        for (int i = 0; i < src_len; i++) {
            lua_rawgeti(L, 2, i + 1);
            lua_rawseti(L, -2, ++n);
        }
    }
    return 1;
}

void register_listedit(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_list2list, "List2List");
        lua_rawsetfield(L, -2, "List2List");
        lua_pushcfunction(L, ll_deletesublist, "DeleteSubList");
        lua_rawsetfield(L, -2, "DeleteSubList");
        lua_pushcfunction(L, ll_list2liststrided, "List2ListStrided");
        lua_rawsetfield(L, -2, "List2ListStrided");
        lua_pushcfunction(L, ll_listinsertlist, "ListInsertList");
        lua_rawsetfield(L, -2, "ListInsertList");
        lua_pushcfunction(L, ll_list2listslice, "List2ListSlice");
        lua_rawsetfield(L, -2, "List2ListSlice");
        lua_pushcfunction(L, ll_listreplacelist, "ListReplaceList");
        lua_rawsetfield(L, -2, "ListReplaceList");
    }
    lua_pop(L, 1);
}

// The structural list family installs at the same three sites the say,
// memory and F1.2 bindings install (Q336): the default-script run, the
// region start and the quanta sessions. In an LSL environment the
// compat-eligible builtins live in `ll` itself and there is no
// `llcompat`; in an SLua environment `ll` keeps the engine's own SLua
// semantics and the LSL-semantics replacements belong to `llcompat`, the
// compat table (D10's tables).
void populate_listedit(IEnvironment &environment, lua_State *L) {
    if (environment.isLSL()) {
        register_listedit(L, "ll");
    }
    register_listedit(L, "llcompat");
}

// ── List search (P4.F2.3, Q356) ─────────────────────────────────────────────

// Phlox at Pin10 7dbaf74dd6 states the three in LSLSystemAPI.cs:
// `llListFindList` (16241-16255), `llListFindListNext` (16257-16273) and
// `llListFindStrided` (16275-16299). The engine declares all three in its
// builtins data (builtins.txt 289-291), so a script compiles a call to one,
// and implements none of them: neither the SLua `ll` table nor the
// compat-eligible table (VM/src/lll.cpp 845-884) carries a `ListFindList`,
// `ListFindListNext` or `ListFindStrided` entry. The handlers below state the
// pin's rule itself, in the same place as the structural list family.
//
// `osListFindListNext` (12033-12073) is the row's fourth name and is not
// here: the manager's 8 December note stops the os* half of this row until a
// routing row lands, because the pinned compiler declares no os* name and no
// Ferroan row routes one to an `ossl` table (D10, SLUA_TRANQUILLITY.md S1.2).
// docs/found/Q356.md records what the pin does with it.
//
// All three compare the elements' .NET `ToString()` text, not the six-digit
// LSL string `GetLSLStringItem` gives (LSLList.cs 437-463), so an int `1` and
// a float `1.0` are the same text and match each other. The text below is what
// the pin's runtime writes for one element, measured against .NET 10 under the
// server's en-US culture (Culture.cs 84), which the oracle records under
// since Q341's switch:
//
//   1f "1"   2.5f "2.5"   100f "100"   -0f "-0"   0f "0"
//   0.0001f "0.0001"   1e-05f "1E-05"   1e8f "100000000"   1e9f "1E+09"
//   123456792f "123456790"   2147483648f "2.1474836E+09"
//   NaN "NaN"   +inf "∞"   -inf "-∞"
//   Vector3 (1, -2.5, 1e8) "<1, -2.5, 100000000>"
//   Quaternion (1, 2, 3, 4) "<1, 2, 3, 4>"
//
// Every finite text and NaN above re-measured the same under en-US and the
// invariant culture; the infinity symbols are the one pair that differs —
// en-US writes "∞"/"-∞" (U+221E) where the invariant writes "Infinity"/
// "-Infinity" — which is why `find_infinity_text` and
// `find_negative_infinity_text` answer -1 against their literals under the
// server culture (docs/found/Q356.md).
//
// A Single reads back from at most nine significant digits, so the shortest is
// the first width whose text parses back to the value, and the decimal
// exponent then chooses the notation: fixed while it is in -4..8, exponential
// outside it. Every width's text comes from "%.*e", whose digits are the
// correctly rounded ones, so the shortest is the pin's shortest except where
// two decimals of one width are equally close and the two libraries break the
// tie differently; the recorded cases stay on values where that cannot arise
// and docs/found/Q356.md records the difference.

// The pin's unchecked int32 arithmetic, reduced to the int range the way
// C#'s does: the value is taken modulo 2^32 and read as two's complement.
int32_t wrap_int32(int64_t value) {
    int64_t reduced = value % (1LL << 32);
    if (reduced < 0) {
        reduced += (1LL << 32);
    }
    if (reduced >= (1LL << 31)) {
        reduced -= (1LL << 32);
    }
    return static_cast<int32_t>(reduced);
}

// The shortest decimal digits of `value` and their decimal exponent, the two
// the notation rule below needs. `false` means no width up to nine parses back
// to the value, which cannot happen for a finite Single.
bool single_digits(float value, std::string *digits, int *exponent) {
    char buffer[40];
    for (int precision = 1; precision <= 9; precision++) {
        std::snprintf(buffer, sizeof(buffer), "%.*e", precision - 1, static_cast<double>(value));
        if (std::strtof(buffer, nullptr) != value) {
            continue;
        }
        // "%.*e" writes "-?d.ddddde±XX". Take the digits, skipping the point,
        // then the exponent's sign and its digits. The value's own sign is
        // read from the value below, not from the text, so -0.0f keeps it.
        std::string text;
        const char *p = buffer;
        if (*p == '-' || *p == '+') {
            p++;
        }
        while (*p >= '0' && *p <= '9') {
            text.push_back(*p++);
            if (*p == '.') {
                p++;
            }
        }
        if (*p != 'e' && *p != 'E') {
            return false;
        }
        p++;
        bool negative_exponent = false;
        if (*p == '-' || *p == '+') {
            negative_exponent = (*p == '-');
            p++;
        }
        int power = 0;
        while (*p >= '0' && *p <= '9') {
            power = power * 10 + (*p - '0');
            p++;
        }
        // The trailing zeros a wider precision wrote are not part of the
        // shortest form. A zero value keeps its one digit.
        while (text.size() > 1 && text.back() == '0') {
            text.pop_back();
        }
        *digits = text;
        *exponent = negative_exponent ? -power : power;
        return true;
    }
    return false;
}

// .NET's `Single.ToString()` for one value, the text the search compares.
bool dotnet_single_text(float value, std::string *out) {
    if (std::isnan(value)) {
        *out = "NaN";
        return true;
    }
    if (std::isinf(value)) {
        // The en-US infinity symbols (U+221E, written here as UTF-8): the
        // server runs under Culture.cs 84's en-US and .NET 10 writes
        // "∞"/"-∞" there, where the invariant culture writes the words.
        // The recording's two infinity-text cases answer -1 against their
        // "Infinity" literals under the server culture (docs/found/Q356.md).
        *out = value < 0.0f ? "-\xE2\x88\x9E" : "\xE2\x88\x9E";
        return true;
    }
    std::string digits;
    int exponent = 0;
    if (!single_digits(value, &digits, &exponent)) {
        return false;
    }
    std::string text;
    if (std::signbit(value)) {
        text.push_back('-');
    }
    if (exponent >= -4 && exponent <= 8) {
        // Fixed notation. The digits are the significant digits and
        // `exponent + 1` of them sit before the point.
        int64_t integer_digits = static_cast<int64_t>(exponent) + 1;
        if (integer_digits <= 0) {
            text += "0.";
            text.append(static_cast<size_t>(-integer_digits), '0');
            text += digits;
        } else if (integer_digits >= static_cast<int64_t>(digits.size())) {
            text += digits;
            text.append(static_cast<size_t>(integer_digits - static_cast<int64_t>(digits.size())), '0');
        } else {
            size_t split = static_cast<size_t>(integer_digits);
            text += digits.substr(0, split);
            text.push_back('.');
            text += digits.substr(split);
        }
    } else {
        // Exponential notation: one digit before the point, and the exponent
        // with its sign and at least two digits ("1E+09", "1E-05").
        text += digits.substr(0, 1);
        if (digits.size() > 1) {
            text.push_back('.');
            text += digits.substr(1);
        }
        text.push_back('E');
        text.push_back(exponent < 0 ? '-' : '+');
        int magnitude = exponent < 0 ? -exponent : exponent;
        char power[8];
        std::snprintf(power, sizeof(power), "%02d", magnitude);
        text += power;
    }
    *out = text;
    return true;
}

// The kill the strided walk reproduces: the pin's `src.Data[i + j]` read out
// of range, in the words the .NET 10 runtime gives it and the way the Q336 and
// Q355 bodies raise one (the fault is marked before the raise so the engine
// keeps it, and the region pair reports the text as the stop's reason).
void raise_index_out_of_range(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script != nullptr) {
        script->setFault(Luau::Executor::FaultKind::Unknown, kIndexOutOfRange);
    }
    luaL_error(L, "%s", kIndexOutOfRange);
}

// One list element's .NET `ToString()` text. `false` is the two element types
// the engine's own list machinery does not carry as LSL values — a nested list
// and the engine's error sentinel — which the pin's list cannot hold either:
// `lsl_list_to_string` refuses a table element with "non-LSL value in list"
// and its comment states that lists cannot nest (VM/src/llsl.cpp 540-550). A
// position whose element has no text matches nothing, so such a list answers
// -1 rather than guessing. docs/found/Q356.md records it.
//
// Every branch REPLACES `*out`, and the two that build their text from parts
// — vector and rotation — assemble it in a local and assign once. They have to:
// `lsl_sublist_matches` reuses one string for every element of the test it
// walks, so a branch that appended would carry the previous element's text into
// this element's and answer -1 where the pin answers a hit, whenever the two
// sides differ in kind at that position. The pin compares one element's
// `ToString()` against another element's and nothing carries over
// (LSLSystemAPI.cs 16249-16250). On `false` the output keeps what it held; the
// caller short-circuits on the flag before it compares, so that text is never
// read. docs/found/Q356.md records the cases that reach it.
bool lsl_element_text(lua_State *L, int index, std::string *out) {
    uint8_t type = luaSL_lsl_type(L, index);
    switch (type) {
    case (uint8_t)LSLIType::LST_INTEGER:
        // The pin holds an LSL integer as an int32 (LSLList.cs 414-434 reads
        // `is int`), and `int.ToString()` is its decimal.
        out->assign(std::to_string(static_cast<int>(lua_tointeger(L, index))));
        return true;
    case (uint8_t)LSLIType::LST_FLOATINGPOINT:
        // The pin holds an LSL float as a Single (LSLList.cs 391-411 reads
        // `is float`), and the engine holds it as a Lua number, so the cast is
        // the pin's own storage width.
        return dotnet_single_text(static_cast<float>(lua_tonumber(L, index)), out);
    case (uint8_t)LSLIType::LST_STRING: {
        size_t length = 0;
        const char *text = lua_tolstring(L, index, &length);
        if (text == nullptr) {
            return false;
        }
        out->assign(text, length);
        return true;
    }
    case (uint8_t)LSLIType::LST_VECTOR: {
        const LUA_VECTOR_TYPE *vector = lua_tovector(L, index);
        if (vector == nullptr) {
            return false;
        }
        // OpenMetaverse's Vector3.ToString(): "<x, y, z>", each component by
        // the same Single text. The text is assembled in a local and assigned
        // once at the end, so the branch replaces `*out` whatever it held and a
        // component with no text assigns nothing rather than half a vector.
        // Appending to `*out` here would concatenate this element onto the
        // previous one the caller compared, which is a different text from the
        // pin's whenever the two sides differ in kind at this position.
        std::string text;
        text.push_back('<');
        for (int k = 0; k < 3; k++) {
            if (k > 0) {
                text += ", ";
            }
            std::string part;
            if (!dotnet_single_text(static_cast<float>(vector[k]), &part)) {
                return false;
            }
            text += part;
        }
        text.push_back('>');
        *out = std::move(text);
        return true;
    }
    case (uint8_t)LSLIType::LST_QUATERNION: {
        // Quaternion.ToString(): "<x, y, z, w>". The type test above is the
        // guard `luaSL_checkquaternion` needs; it raises on anything else. The
        // text is assembled in a local and assigned once at the end, for the
        // same reason the vector branch does it: this call replaces `*out`,
        // and appending here would carry the previous element's text into this
        // rotation's.
        const float *quaternion = luaSL_checkquaternion(L, index);
        std::string text;
        text.push_back('<');
        for (int k = 0; k < 4; k++) {
            if (k > 0) {
                text += ", ";
            }
            std::string part;
            if (!dotnet_single_text(quaternion[k], &part)) {
                return false;
            }
            text += part;
        }
        text.push_back('>');
        *out = std::move(text);
        return true;
    }
    case (uint8_t)LSLIType::LST_KEY: {
        // OpenMetaverse's UUID.ToString() is the 36 dashed lowercase
        // characters, and the engine stores a key in one of two forms.
        // `luaSL_pushuuidlstring` tries the compact form first, so a valid
        // UUID *string* becomes the 16 raw bytes (`llsl.cpp` 1231-1252), and
        // anything it cannot parse stays the stored text (LSL mode allows an
        // arbitrary string as a key). `luaSL_checkuuid` returns the stored
        // bytes and says which form they are (`llsl.cpp` 1284-1300), so the
        // flag is read here and a compressed key is expanded by the engine's
        // own rule — the "%02x" groups and dashes `uuid_bytes_to_str` writes
        // (`llsl.cpp` 46-74), which `lsl_tostring_uuid` and the element's
        // string cast use too (`llsl.cpp` 486-492, 1094-1099). Reading the
        // compressed bytes as text would be wrong twice over: they are not
        // text, and they stop at the first NUL, which a key such as
        // 00000000-0000-0000-0000-000000002222 begins with.
        //
        // The sixteen-byte read below is bounded by the engine's own
        // construction rather than by a length this code can check. Every call
        // that passes `compressed` as true to `push_uuid_common` passes
        // `UUID_BYTES` (16) as the length (`llsl.cpp` 148, 164, 173, 1228,
        // 1237, 1245), and the one call that passes an arbitrary length passes
        // false (1252), so a compact key always holds exactly those sixteen
        // bytes. The public API offers no length for a userdata — `luaSL_checkuuid`
        // returns the stored bytes and the flag, and nothing else — so there is
        // no second source to check it against here. A Lua string carries a
        // trailing NUL, which makes the buffer seventeen bytes and the read
        // inside it. docs/found/Q356.md records this.
        bool compressed = false;
        const char *text = luaSL_checkuuid(L, index, &compressed);
        if (text == nullptr) {
            return false;
        }
        if (compressed) {
            // The engine's own buffer is 37 bytes for the 36 characters plus
            // the terminator it does not push (`UUID_STR_LENGTH` - 1).
            char dashed[37] = {};
            std::snprintf(dashed, sizeof(dashed),
                "%02x%02x%02x%02x-%02x%02x-%02x%02x-%02x%02x-%02x%02x%02x%02x%02x%02x",
                static_cast<uint8_t>(text[0]), static_cast<uint8_t>(text[1]),
                static_cast<uint8_t>(text[2]), static_cast<uint8_t>(text[3]),
                static_cast<uint8_t>(text[4]), static_cast<uint8_t>(text[5]),
                static_cast<uint8_t>(text[6]), static_cast<uint8_t>(text[7]),
                static_cast<uint8_t>(text[8]), static_cast<uint8_t>(text[9]),
                static_cast<uint8_t>(text[10]), static_cast<uint8_t>(text[11]),
                static_cast<uint8_t>(text[12]), static_cast<uint8_t>(text[13]),
                static_cast<uint8_t>(text[14]), static_cast<uint8_t>(text[15]));
            out->assign(dashed, 36);
        } else {
            // The stored text, which the engine's own conversion pushes as it
            // is. The public API returns it without a length, so the text
            // stops at the first NUL; docs/found/Q356.md records that.
            out->assign(text);
        }
        return true;
    }
    case (uint8_t)LSLIType::LST_NULL:
        // The pin reads `src.Data[i + j]?.ToString() ?? string.Empty`
        // (LSLSystemAPI.cs 16249-16250), so a missing member is the empty text.
        out->clear();
        return true;
    default:
        // LST_LIST and LST_ERROR: no LSL value, no text (above).
        return false;
    }
}

// The inner comparison the three bodies share (LSLSystemAPI.cs 16246-16252,
// 16262-16268, 16288-16294): every element of `test` against the element at
// `at + j` of `src`, in order, stopping at the first difference. `at` is inside
// the source, so the raw reads are in bounds; the stack goes back up by one at
// every step, so the walk needs no room beyond the two arguments.
bool lsl_sublist_matches(lua_State *L, int src, int at, int test) {
    int test_len = lua_objlen(L, test);
    std::string left;
    std::string right;
    for (int j = 0; j < test_len; j++) {
        lua_rawgeti(L, src, at + j + 1);
        bool has_left = lsl_element_text(L, -1, &left);
        lua_pop(L, 1);
        lua_rawgeti(L, test, j + 1);
        bool has_right = lsl_element_text(L, -1, &right);
        lua_pop(L, 1);
        if (!has_left || !has_right || left != right) {
            return false;
        }
    }
    return true;
}

int ll_listfindlist(lua_State *L) {
    luaL_checkstack(L, 2, "list find");
    luaL_checktype(L, 1, LUA_TTABLE);
    luaL_checktype(L, 2, LUA_TTABLE);
    int src_len = lua_objlen(L, 1);
    int test_len = lua_objlen(L, 2);
    // Phlox (16241-16255): an empty test, or one longer than the source, is
    // -1; otherwise every start the test fits in is tried in order. The bound
    // is `src.Length - test.Length`, a difference of two non-negative lengths,
    // and `at + j` stays inside the source for every start the loop reaches.
    if (test_len == 0 || src_len < test_len) {
        luaSL_pushnativeinteger(L, -1);
        return 1;
    }
    for (int i = 0; i <= src_len - test_len; i++) {
        if (lsl_sublist_matches(L, 1, i, 2)) {
            luaSL_pushnativeinteger(L, i);
            return 1;
        }
    }
    luaSL_pushnativeinteger(L, -1);
    return 1;
}

int ll_listfindlistnext(lua_State *L) {
    luaL_checkstack(L, 2, "list find next");
    luaL_checktype(L, 1, LUA_TTABLE);
    luaL_checktype(L, 2, LUA_TTABLE);
    int src_len = lua_objlen(L, 1);
    int test_len = lua_objlen(L, 2);
    int ofs = static_cast<int>(luaL_checkinteger(L, 3));
    // Phlox (16257-16273): the same guards as `llListFindList`, then a
    // negative offset is clamped up to 0. It does not count from the end, and
    // an offset past the last start simply finds nothing.
    if (test_len == 0 || src_len < test_len) {
        luaSL_pushnativeinteger(L, -1);
        return 1;
    }
    if (ofs < 0) {
        ofs = 0;
    }
    for (int i = ofs; i <= src_len - test_len; i++) {
        if (lsl_sublist_matches(L, 1, i, 2)) {
            luaSL_pushnativeinteger(L, i);
            return 1;
        }
    }
    luaSL_pushnativeinteger(L, -1);
    return 1;
}

int ll_listfindstrided(lua_State *L) {
    luaL_checkstack(L, 2, "strided list find");
    luaL_checktype(L, 1, LUA_TTABLE);
    luaL_checktype(L, 2, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    int test_len = lua_objlen(L, 2);
    int start = static_cast<int>(luaL_checkinteger(L, 3));
    int end = static_cast<int>(luaL_checkinteger(L, 4));
    int stride = static_cast<int>(luaL_checkinteger(L, 5));
    // Phlox (16275-16299): an empty test is -1; a stride under 1 is taken as
    // 1; a test longer than the stride is -1, because the walk compares the
    // whole test at one stride position. A negative bound has the length added
    // once, then the start clamps up to 0 and the end down to the last index.
    if (test_len == 0) {
        luaSL_pushnativeinteger(L, -1);
        return 1;
    }
    if (stride < 1) {
        stride = 1;
    }
    if (test_len > stride) {
        luaSL_pushnativeinteger(L, -1);
        return 1;
    }
    if (start < 0) {
        start += len;
    }
    if (end < 0) {
        end += len;
    }
    if (start < 0) {
        start = 0;
    }
    if (end > len - 1) {
        end = len - 1;
    }
    // The last start the pin's condition admits. Both the bound and the step
    // are the pin's unchecked int32 arithmetic, so both are reduced the same
    // way here: `end - test.Length + 1` wraps when the end is near the bottom
    // of the int range and the test is long, and `i += stride` wraps when the
    // start is near the top. Either wrap leaves the walk reading an index the
    // pin's `src.Data[i + j]` would refuse, and the test below raises the
    // pin's throw there instead of guessing.
    int32_t bound = wrap_int32(static_cast<int64_t>(end) - test_len + 1);
    for (int32_t i = start;; i = wrap_int32(static_cast<int64_t>(i) + stride)) {
        if (i > bound) {
            break;
        }
        if (i < 0 || static_cast<int64_t>(i) + test_len - 1 > len - 1) {
            raise_index_out_of_range(L);
            return 0;
        }
        if (lsl_sublist_matches(L, 1, i, 2)) {
            luaSL_pushnativeinteger(L, i);
            return 1;
        }
    }
    luaSL_pushnativeinteger(L, -1);
    return 1;
}

void register_listsearch(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_listfindlist, "ListFindList");
        lua_rawsetfield(L, -2, "ListFindList");
        lua_pushcfunction(L, ll_listfindlistnext, "ListFindListNext");
        lua_rawsetfield(L, -2, "ListFindListNext");
        lua_pushcfunction(L, ll_listfindstrided, "ListFindStrided");
        lua_rawsetfield(L, -2, "ListFindStrided");
    }
    lua_pop(L, 1);
}

// The search family installs at the same three sites the structural list
// family does (Q355): the default-script run, the region start and the quanta
// sessions, with the same LSL/compat split.
void populate_listsearch(IEnvironment &environment, lua_State *L) {
    if (environment.isLSL()) {
        register_listsearch(L, "ll");
    }
    register_listsearch(L, "llcompat");
}

// ── P4.F2.4b (Q358): list statistics and randomize ────────────────────────
// The bodies follow Phlox's LSLSystemAPI.cs at the OpenSim-Tranquillity pin
// in REFERENCES.md (7dbaf74dd6d4c520d31875b7e37a31fade29323a):
// llListStatistics at 16401-16437 and llListRandomize at 16189-16208, with
// the operation constants from DefaultConstants.cs 577-587 and the copies at
// LSLSystemAPI.cs 16391-16393. The C# sources are not copied.
//
// A list is read the way the engine's own list functions read one (lll.cpp):
// a table whose array part holds the elements. lua_objlen is the public form
// of the luaH_getn that GetListLength uses (lapi.cpp 626-640), and
// lua_rawgeti/lua_rawseti move array elements without touching the rest of
// the table. Nothing here starts a thread, keeps a handle, or reads anything
// outside the script's own data; the randomize stream is Q340's thread-local
// splitmix64, and the row compares the type and the length, not the
// permutation, so the stream is Ferroan's own and not Phlox's Random.
//
// The statistics arithmetic stays in double and casts to float once at the
// push, as the C# method does, and the sums run over the sorted list in the
// order .NET's Sum walks it. The shim compiles with -ffp-contract=off
// (build.rs), so no platform fuses a multiply into the variance add and
// moves the last bit away from the pin's.

// The LIST_STAT operations, as DefaultConstants.cs 577-587 numbers them.
// LIST_STAT_HARMONIC_MEAN is 100, not 10. The engine's builtins text carries
// no name for it, so the recording spells the value and the comment there
// names the constant (docs/found/Q358.md).
constexpr int kListStatRange = 0;
constexpr int kListStatMin = 1;
constexpr int kListStatMax = 2;
constexpr int kListStatMean = 3;
constexpr int kListStatMedian = 4;
constexpr int kListStatStdDev = 5;
constexpr int kListStatSum = 6;
constexpr int kListStatSumSquares = 7;
constexpr int kListStatNumCount = 8;
constexpr int kListStatGeometricMean = 9;
constexpr int kListStatHarmonicMean = 100;

bool is_stat_space(char c) {
    return c == ' ' || c == '\t' || c == '\n' || c == '\v' || c == '\f' || c == '\r';
}

// Case-insensitive compare of the whole remaining text against a lowercase
// word, for the NaN and Infinity forms Convert accepts. The length is the
// element's own, and an embedded NUL makes the text longer than the word:
// comparing past the word's terminator would read the literal's neighbours
// in the object file, and .NET rejects "nan\0", "NaN\0", "NaN\0\0" and
// "infinity\0" anyway (the probe in docs/found/Q358.md), so a length that
// is not the word's rejects and neither index can leave the literal.
bool stat_word(const char *text, size_t len, const char *word) {
    size_t word_len = strlen(word);
    if (len != word_len) {
        return false;
    }
    for (size_t i = 0; i < len; i++) {
        char c = text[i];
        if (c >= 'A' && c <= 'Z') {
            c = static_cast<char>(c - 'A' + 'a');
        }
        if (c != word[i]) {
            return false;
        }
    }
    return true;
}

bool is_stat_digit(char c) { return c >= '0' && c <= '9'; }

// The exact decimal-to-double conversion (Q358). .NET's Convert.ToDouble
// rounds the full digit string: the 2026-12-08 probe in docs/found/Q358.md
// records the pin resolving midpoints that differ in the twentieth
// significant digit, and agreeing with a correctly rounded parser on every
// one of the 142 probed cases. The code this replaced accumulated the
// mantissa in a double and multiplied by std::pow, which is inexact ("2.9"
// became 29 * 0.1 = 2.9000000000000004), loses subnormals ("5e-324" became
// 5 * 0 = 0) and turns a zero mantissa with an overflowing exponent into
// NaN ("0e999999" became 0 * infinity). The conversion here is exact: the
// digits accumulate into a base-2^32 big integer, two magnitude
// short-circuits (past 10^309 is infinity, below 10^-325 is zero, each with
// a factor of five of margin) bound the value's work, and the round-half-even
// decision, the subnormals and the overflow are exact integer comparisons.
// The accumulation is quadratic in the digit count, so the count itself is
// bounded before any of it runs: parse_stat_double refuses an element past
// kStatDigitBudget digits and reports it on script.stat-digits.
namespace stat_exact {

struct bigint {
    // Little-endian base 2^32. Zero is the empty vector; every producer
    // trims the top zero limb, so cmp and bitlen see normalized values.
    std::vector<uint32_t> d;

    bool is_zero() const { return d.empty(); }
    void trim() {
        while (!d.empty() && d.back() == 0) {
            d.pop_back();
        }
    }
};

size_t bitlen(const bigint &a) {
    if (a.d.empty()) {
        return 0;
    }
    uint32_t top = a.d.back();
    size_t bits = 0;
    while (top != 0) {
        top >>= 1;
        bits += 1;
    }
    return (a.d.size() - 1) * 32 + bits;
}

// Both operands must be trimmed: the limb counts then decide, and the top
// limbs differ as soon as the sizes match.
int cmp(const bigint &a, const bigint &b) {
    if (a.d.size() != b.d.size()) {
        return a.d.size() < b.d.size() ? -1 : 1;
    }
    for (size_t i = a.d.size(); i-- > 0;) {
        if (a.d[i] != b.d[i]) {
            return a.d[i] < b.d[i] ? -1 : 1;
        }
    }
    return 0;
}

// a = a * m + add with m and add below 2^32: a limb product plus the carry
// is at most (2^32 - 1)^2 + 2^32 - 1 + 2^32 - 1 < 2^64, so uint64_t holds
// every step.
void mul_add(bigint &a, uint64_t m, uint64_t add) {
    uint64_t carry = add;
    for (uint32_t &limb : a.d) {
        uint64_t cur = static_cast<uint64_t>(limb) * m + carry;
        limb = static_cast<uint32_t>(cur);
        carry = cur >> 32;
    }
    while (carry != 0) {
        a.d.push_back(static_cast<uint32_t>(carry));
        carry >>= 32;
    }
}

bigint shl_copy(const bigint &a, size_t bits) {
    bigint r;
    if (a.is_zero()) {
        return r;
    }
    if (bits == 0) {
        r.d = a.d;
        return r;
    }
    size_t words = bits / 32;
    size_t rem = bits % 32;
    // The bit shift can push one carry limb past the word shift, so the
    // buffer carries room for it and trim takes it back off when zero.
    r.d.assign(a.d.size() + words + (rem != 0 ? 1 : 0), 0u);
    if (rem == 0) {
        for (size_t i = 0; i < a.d.size(); i++) {
            r.d[i + words] = a.d[i];
        }
    } else {
        uint32_t carry = 0;
        for (size_t i = 0; i < a.d.size(); i++) {
            uint32_t cur = (a.d[i] << rem) | carry;
            carry = a.d[i] >> (32 - rem);
            r.d[i + words] = cur;
        }
        r.d[a.d.size() + words] = carry;
    }
    r.trim();
    return r;
}

bigint shr_copy(const bigint &a, size_t bits) {
    bigint r;
    size_t words = bits / 32;
    size_t rem = bits % 32;
    if (words >= a.d.size()) {
        return r;
    }
    r.d.assign(a.d.begin() + static_cast<ptrdiff_t>(words), a.d.end());
    if (rem != 0) {
        uint32_t carry = 0;
        for (size_t i = r.d.size(); i-- > 0;) {
            uint32_t cur = (r.d[i] >> rem) | carry;
            carry = r.d[i] << (32 - rem);
            r.d[i] = cur;
        }
    }
    r.trim();
    return r;
}

// a -= b; the callers only subtract a value they compared as not bigger.
void sub_assign(bigint &a, const bigint &b) {
    int64_t borrow = 0;
    for (size_t i = 0; i < a.d.size(); i++) {
        int64_t b_limb = (i < b.d.size()) ? static_cast<int64_t>(b.d[i]) : 0;
        int64_t cur = static_cast<int64_t>(a.d[i]) - b_limb - borrow;
        if (cur < 0) {
            cur += int64_t(1) << 32;
            borrow = 1;
        } else {
            borrow = 0;
        }
        a.d[i] = static_cast<uint32_t>(cur);
    }
    a.trim();
}

void set_bit(bigint &a, size_t pos) {
    if (a.d.size() <= pos / 32) {
        a.d.resize(pos / 32 + 1, 0u);
    }
    a.d[pos / 32] |= uint32_t(1) << (pos % 32);
}

bool bit_at(const bigint &a, size_t pos) {
    if (pos / 32 >= a.d.size()) {
        return false;
    }
    return ((a.d[pos / 32] >> (pos % 32)) & 1u) != 0;
}

// Whether any bit of a below position pos is set (the rounding's sticky).
bool any_below(const bigint &a, size_t pos) {
    size_t word = pos / 32;
    size_t rem = pos % 32;
    for (size_t i = 0; i < word && i < a.d.size(); i++) {
        if (a.d[i] != 0) {
            return true;
        }
    }
    if (word < a.d.size()) {
        uint32_t mask = (rem == 0) ? 0u : static_cast<uint32_t>((uint64_t(1) << rem) - 1);
        if ((a.d[word] & mask) != 0) {
            return true;
        }
    }
    return false;
}

// The value of a bigint of at most 64 bits; every caller here scales the
// value to 53 or 54 bits before dividing, so the quotient fits.
uint64_t to_u64(const bigint &a) {
    uint64_t v = 0;
    for (size_t i = a.d.size(); i-- > 0;) {
        v = (v << 32) | a.d[i];
    }
    return v;
}

bigint pow10(size_t n) {
    bigint r;
    r.d.push_back(1u);
    while (n >= 9) {
        mul_add(r, 1000000000u, 0u);
        n -= 9;
    }
    for (size_t i = 0; i < n; i++) {
        mul_add(r, 10u, 0u);
    }
    return r;
}

// (q, r) with n = q * dv + r and 0 <= r < dv; dv is positive. The callers
// scale the value to 53 bits first, so the quotient has at most 54 bits and
// the loop runs at most 54 times, each step one shift and compare of the
// divisor; the operand sizes never enter the loop count.
void divmod(const bigint &n, const bigint &dv, bigint &q, bigint &r) {
    int hi = static_cast<int>(bitlen(n)) - static_cast<int>(bitlen(dv));
    if (hi < 0) {
        q.d.clear();
        r = n;
        return;
    }
    q.d.assign(static_cast<size_t>(hi) / 32 + 1, 0u);
    r = n;
    for (int i = hi; i >= 0; i--) {
        bigint term = shl_copy(dv, static_cast<size_t>(i));
        if (cmp(term, r) <= 0) {
            sub_assign(r, term);
            set_bit(q, static_cast<size_t>(i));
        }
    }
    q.trim();
}

// The correctly rounded bits of negative * m * 10^scale, m nonzero and
// trimmed of trailing zero digits. The magnitude short-circuits have run,
// so a nonnegative scale implies at most 309 mantissa digits and a product
// below 10^310.
uint64_t to_bits(const bigint &m, int64_t scale, bool negative) {
    const uint64_t sign_bit = negative ? (uint64_t(1) << 63) : 0;
    const uint64_t inf_bits = sign_bit | (uint64_t(0x7FF) << 52);
    if (scale >= 0) {
        bigint p = m;
        for (int64_t i = 0; i < scale; i++) {
            mul_add(p, 10u, 0u);
        }
        int64_t e = static_cast<int64_t>(bitlen(p)) - 1;
        if (e >= 1024) {
            return inf_bits;
        }
        int64_t shift = e - 52;
        uint64_t s;
        if (shift >= 0) {
            bigint q = shr_copy(p, static_cast<size_t>(shift));
            uint64_t qv = to_u64(q);
            bool up = false;
            if (shift > 0) {
                // R vs half: the bit at shift-1 is the rounding bit, any
                // bit below it is the sticky, and the tie breaks to even.
                bool half_bit = bit_at(p, static_cast<size_t>(shift - 1));
                bool sticky = any_below(p, static_cast<size_t>(shift - 1));
                up = half_bit && (sticky || (qv & 1u) != 0);
            }
            s = qv + (up ? 1 : 0);
        } else {
            // The value is an integer below 2^53: exact, no rounding.
            bigint q = shl_copy(p, static_cast<size_t>(-shift));
            s = to_u64(q);
        }
        if (s == (uint64_t(1) << 53)) {
            s >>= 1;
            e += 1;
        }
        if (e >= 1024) {
            return inf_bits;
        }
        return sign_bit | (static_cast<uint64_t>(e + 1023) << 52) | (s - (uint64_t(1) << 52));
    }
    int64_t d = -scale;
    bigint b = pow10(static_cast<size_t>(d));
    // e = floor(log2(m / b)). The bit lengths put e within one of
    // bitlen(m) - bitlen(b) - 1 (log2(m) and log2(b) each live in a
    // one-bit window), and the exact comparisons correct it; m / b is
    // compared against 2^t by shifting whichever side is an integer.
    int64_t e = static_cast<int64_t>(bitlen(m)) - static_cast<int64_t>(bitlen(b)) - 1;
    auto cmp_v_pow2 = [&](int64_t t) -> int {
        if (t >= 0) {
            return cmp(m, shl_copy(b, static_cast<size_t>(t)));
        }
        return cmp(shl_copy(m, static_cast<size_t>(-t)), b);
    };
    while (cmp_v_pow2(e) < 0) {
        e -= 1;
    }
    while (cmp_v_pow2(e + 1) >= 0) {
        e += 1;
    }
    if (e >= 1024) {
        return inf_bits;
    }
    if (e <= -1023) {
        // Subnormal or zero: the fixed scale 2^1074, the same rounding on
        // the exact remainder. A mantissa that rounds to 2^52 units is the
        // smallest normal; one that rounds to zero keeps the sign.
        bigint n = shl_copy(m, 1074);
        bigint q, r;
        divmod(n, b, q, r);
        uint64_t qv = to_u64(q);
        int c = cmp(shl_copy(r, 1), b);
        bool up = c > 0 || (c == 0 && (qv & 1u) != 0);
        uint64_t s = qv + (up ? 1 : 0);
        if (s == 0) {
            return sign_bit;
        }
        if (s < (uint64_t(1) << 52)) {
            return sign_bit | s;
        }
        return sign_bit | (uint64_t(1) << 52);
    }
    int64_t k = 52 - e;
    bigint n, dv;
    if (k >= 0) {
        n = shl_copy(m, static_cast<size_t>(k));
        dv = b;
    } else {
        n = m;
        dv = shl_copy(b, static_cast<size_t>(-k));
    }
    bigint q, r;
    divmod(n, dv, q, r);
    uint64_t qv = to_u64(q);
    int c = cmp(shl_copy(r, 1), dv);
    bool up = c > 0 || (c == 0 && (qv & 1u) != 0);
    uint64_t s = qv + (up ? 1 : 0);
    if (s == (uint64_t(1) << 53)) {
        s >>= 1;
        e += 1;
    }
    if (e >= 1024) {
        return inf_bits;
    }
    return sign_bit | (static_cast<uint64_t>(e + 1023) << 52) | (s - (uint64_t(1) << 52));
}

double bits_to_double(uint64_t bits) {
    double v;
    std::memcpy(&v, &bits, sizeof(v));
    return v;
}

}  // namespace stat_exact

// The digit budget of one string element (script.stat-digits,
// docs/LIMITS.md). The exact conversion is quadratic in the digit count, so
// the count is bounded before the work starts: an element that would collect
// more digits than this is refused and reported, not converted. The number is
// Ferroan's own and not a compiler limit: the SLua engine's compiler carries
// no string-literal refusal (its 4,096 is ConstantFolding.cpp's
// kConstantFoldStringLimit, which skips folding a concatenation past it and
// refuses nothing), so a source literal past the budget reaches this refusal
// and script.chunk-bytes is the bound on a literal's length.
// `yengine.string-chars` is the YEngine token stream's (tokenize.rs), a
// different compiler and not the path this function runs under.
constexpr size_t kStatDigitBudget = 4096;

// Convert.ToDouble of one string element. The grammar is the .NET 10 probe
// under the culture the oracle harness runs, recorded in docs/found/Q358.md:
// surrounding ASCII whitespace is trimmed — the pin's number path trims the
// same U+0009-U+000D and U+0020 set, and only its keyword path trims Unicode
// whitespace through Trim(), so the closeness question 5 of the plan leaves
// open is keyword-only — an optional sign, then
// NaN or Infinity case-insensitively, or a decimal number in which a comma
// may follow a digit in the integer part — .NET accepted "1,000", "1,2,3",
// "1,,2", "1," and "3," and refused ",5", "1a000", "1 000", "1,2.3,4",
// "1..2", "1e" and "1.5e3.5". After a number, whitespace and then NUL bytes,
// in that order, is the whole remainder: the probe's "3\0" and "3 \0" are the
// number, its "3\0x" and "0x10\0" are not, and a whitespace after a NUL
// throws — "3\0 ", "3\0\t", "3 \0 ", " 3\0 " and "3\0\0 " are all refused,
// because the pin consumes the trailing whitespace and then requires
// everything left to be NUL, never the other way round. The keyword path
// above refuses every NUL form the probe lists. A string that
// does not parse returns false, and the caller drops it the way the pin's
// catch drops it — which is also what an element past kStatDigitBudget
// digits gets, after script.stat-digits reports it. The digit run accumulates
// exactly into a big integer and the conversion rounds it the way the pin's
// runtime rounds the full digit string (the stat_exact block above; the
// 2026-12-08 probe in docs/found/Q358.md).
bool parse_stat_double(const char *text, size_t len, double *out) {
    size_t begin = 0;
    while (begin < len && is_stat_space(text[begin])) {
        begin += 1;
    }
    // No trailing trim here: the decimal path walks the string's own end and
    // takes its trailing whitespace and NULs in that order (below), and the
    // keyword path trims its own end, because the pin's Trim() runs before
    // the word compare and not before the number.
    const char *s = text + begin;
    size_t n = len - begin;
    if (n == 0) {
        return false;
    }
    size_t p = 0;
    bool negative = false;
    if (s[p] == '+' || s[p] == '-') {
        negative = s[p] == '-';
        p += 1;
    }
    size_t kend = n;
    while (kend > p && is_stat_space(s[kend - 1])) {
        kend -= 1;
    }
    size_t rest = kend - p;
    if (rest >= 3 && stat_word(s + p, rest, "nan")) {
        *out = std::nan("");
        return true;
    }
    if (rest >= 8 && stat_word(s + p, rest, "infinity")) {
        *out = negative ? -INFINITY : INFINITY;
        return true;
    }
    std::vector<char> digits;
    bool saw_digit = false;
    int64_t scale = 0;
    // Digits past the budget: counted, never collected. The walk still runs
    // to the end so the report can name the element's full digit count, and
    // the refusal happens after the grammar checks below, so a string that
    // would not parse anyway is refused without a report.
    size_t past_budget = 0;
    if (p < n && is_stat_digit(s[p])) {
        while (p < n) {
            if (is_stat_digit(s[p])) {
                if (digits.size() < kStatDigitBudget) {
                    digits.push_back(s[p]);
                } else {
                    past_budget += 1;
                }
                saw_digit = true;
                p += 1;
            } else if (s[p] == ',') {
                // A comma after a digit: between digits, in a run, or last.
                p += 1;
            } else {
                break;
            }
        }
    }
    if (p < n && s[p] == '.') {
        p += 1;
        bool fraction_digit = false;
        while (p < n && is_stat_digit(s[p])) {
            if (digits.size() < kStatDigitBudget) {
                digits.push_back(s[p]);
            } else {
                past_budget += 1;
            }
            scale -= 1;
            saw_digit = true;
            fraction_digit = true;
            p += 1;
        }
        if (!fraction_digit && !saw_digit) {
            // "." alone, and ".e5", are not numbers.
            return false;
        }
    }
    if (p < n && (s[p] == 'e' || s[p] == 'E')) {
        p += 1;
        int exponent_sign = 1;
        if (p < n && (s[p] == '+' || s[p] == '-')) {
            exponent_sign = s[p] == '-' ? -1 : 1;
            p += 1;
        }
        if (p >= n || !is_stat_digit(s[p])) {
            // "1e" and "1e+" are not numbers.
            return false;
        }
        int exponent = 0;
        while (p < n && is_stat_digit(s[p])) {
            // Clamped: an exponent past the double range scales to the
            // infinity or zero .NET gives, and the clamp keeps the count
            // itself from overflowing.
            if (exponent < 10000) {
                exponent = exponent * 10 + (s[p] - '0');
            }
            p += 1;
        }
        scale += exponent_sign * exponent;
    }
    // The pin's trailing grammar: after the number, whitespace, then NUL
    // bytes, in that order, and nothing else ("3\0" is 3, "3 \0" is 3,
    // "3\0\0" is 3). A whitespace after a NUL is not ("3\0 " and "3 \0 "
    // throw: the pin consumes the trailing whitespace, then requires
    // everything left to be NUL). A digit after the run still fails the
    // length check below ("1 000", "3\0x"), and a string without a digit
    // was already refused by the saw_digit check.
    while (p < n && is_stat_space(s[p])) {
        p += 1;
    }
    while (p < n && s[p] == '\0') {
        p += 1;
    }
    if (p != n || !saw_digit) {
        // Trailing junk ("1 000", "1;000", "0x10") or no digit at all.
        return false;
    }
    if (past_budget != 0) {
        // The element's digit count crossed kStatDigitBudget, so the exact
        // conversion's quadratic work would run on a script-built string.
        // Refuse it here — before any bigint work — the way an unparsable
        // string is refused, and report the hit (script.stat-digits). The
        // observed value is the full digit count the element collected.
        report_native_limit(kStatDigitBudget,
                            static_cast<uint64_t>(kStatDigitBudget) +
                                static_cast<uint64_t>(past_budget));
        return false;
    }
    // The exact conversion. Leading zero digits do not change the value;
    // trailing ones leave it to the exponent, and taking them off first
    // keeps the mantissa (and the work) minimal. A mantissa of all zeros is
    // plus or minus zero whatever the exponent does, which is where the old
    // code turned "0e999999" into 0 * infinity = NaN.
    size_t first = 0;
    while (first < digits.size() && digits[first] == '0') {
        first += 1;
    }
    if (first == digits.size()) {
        *out = negative ? -0.0 : 0.0;
        return true;
    }
    size_t last = digits.size();
    while (last > first && digits[last - 1] == '0') {
        last -= 1;
    }
    scale += static_cast<int64_t>(digits.size() - last);
    size_t ndigits = last - first;
    if (static_cast<int64_t>(ndigits) - 1 + scale >= 309) {
        // At least 10^309: past the overflow midpoint (about 1.7977e308)
        // with a factor of five to spare, so the pin's infinity is certain.
        *out = negative ? -INFINITY : INFINITY;
        return true;
    }
    if (static_cast<int64_t>(ndigits) + scale <= -325) {
        // Below 10^-325, under the half-subnormal 2^-1075 (about 2.47e-324)
        // with a factor of twenty to spare: the pin's zero is certain.
        *out = negative ? -0.0 : 0.0;
        return true;
    }
    stat_exact::bigint m;
    static const uint64_t kPow9[10] = {1u,
                                       10u,
                                       100u,
                                       1000u,
                                       10000u,
                                       100000u,
                                       1000000u,
                                       10000000u,
                                       100000000u,
                                       1000000000u};
    for (size_t i = first; i < last;) {
        size_t chunk = (last - i < 9) ? (last - i) : 9;
        uint64_t v = 0;
        for (size_t j = 0; j < chunk; j++) {
            v = v * 10u + static_cast<uint64_t>(digits[i + j] - '0');
        }
        stat_exact::mul_add(m, kPow9[chunk], v);
        i += chunk;
    }
    *out = stat_exact::bits_to_double(stat_exact::to_bits(m, scale, negative));
    return true;
}

// The pin's sort order (LSLSystemAPI.cs 16408, nums.Sort()). List<double>.
// Sort() reaches the runtime's own ArraySortHelper<double> with the default
// comparer: SortUtils.MoveNansToFront swaps every NaN to the front — the
// swaps also permute the numbers behind it — and IntroSort then runs over
// the rest with the raw double comparisons, which hold no NaN there. The
// order is deterministic, not left to an unstable sort: the 2- and
// 3-element swap networks, the insertion sort to 16 elements, the
// median-of-three partition and the heapsort fallback decide every
// arrangement, so ["0","-0"] sorts as [+0,-0] and ["0","-0",-1] as
// [-1,-0,+0]. -0.0 and +0.0 compare equal to the raw < and >, and the
// algorithm's own moves, not a tie-break, order the two zeros — the review
// of 2026-12-08 showed the old "-0 first" comparator and the "the six-digit
// text cannot show it" claim both wrong: llAtan2 prints a zero's sign as
// 3.141593 / -3.141593, and the recording anchors the orders with it.
// This block ports the algorithm from
// src/libraries/System.Private.CoreLib/src/System/Collections/Generic/
// ArraySortHelper.cs at dotnet/runtime tag v10.0.14 (the file is identical
// at v10.0.15 and on the release/10.0 branch; MIT, Copyright (c) .NET
// Foundation and Contributors, licenses/dotnet-runtime-MIT.txt). The C#
// source is not copied; the port was compared bit for bit against
// List<double>.Sort() on the installed runtime over 3,025 lists of 0 to 40
// doubles — NaN payloads, both zeros, both infinities and heavy duplicates
// included — and docs/found/Q358.md carries the battery.
namespace stat_sort {

// Array.IntrosortSizeThreshold (Array.cs 25): a partition of 16 or fewer
// elements takes the small-case networks and the insertion sort instead of
// partitioning.
constexpr size_t kThreshold = 16;

// SwapIfGreater, the strict-greater swap the networks use. The region holds
// no NaN after the pre-pass, so the raw > is the runtime's own comparison
// (LessThan and GreaterThan, ArraySortHelper.cs 571-606).
void swap_if_greater(double *nums, size_t i, size_t j) {
    if (nums[i] > nums[j]) {
        double t = nums[i];
        nums[i] = nums[j];
        nums[j] = t;
    }
}

// SortUtils.MoveNansToFront (ArraySortHelper.cs 1111-1139), keys only:
// each NaN swaps to the front in order and the swaps also permute the
// numbers behind it; the count of NaNs returns. The port keeps the
// permutations because the pin's order keeps them.
size_t move_nans_to_front(double *nums, size_t len) {
    size_t left = 0;
    for (size_t i = 0; i < len; i++) {
        if (std::isnan(nums[i])) {
            double t = nums[left];
            nums[left] = nums[i];
            nums[i] = t;
            left += 1;
        }
    }
    return left;
}

// InsertionSort (ArraySortHelper.cs 545-560): each element walks left while
// it is strictly less than what it passes, the raw LessThan.
void insertion_sort(double *nums, size_t len) {
    for (size_t i = 0; i + 1 < len; i++) {
        double t = nums[i + 1];
        int64_t j = static_cast<int64_t>(i);
        while (j >= 0 && t < nums[static_cast<size_t>(j)]) {
            nums[static_cast<size_t>(j) + 1] = nums[static_cast<size_t>(j)];
            j -= 1;
        }
        nums[static_cast<size_t>(j) + 1] = t;
    }
}

// DownHeap and HeapSort (ArraySortHelper.cs 507-543), the depth-limit
// fallback, the same heap the runtime's with the raw LessThan.
void down_heap(double *nums, size_t i, size_t n) {
    double d = nums[i - 1];
    while (i <= n / 2) {
        size_t child = 2 * i;
        if (child < n && nums[child - 1] < nums[child]) {
            child += 1;
        }
        if (!(d < nums[child - 1])) {
            break;
        }
        nums[i - 1] = nums[child - 1];
        i = child;
    }
    nums[i - 1] = d;
}

void heap_sort(double *nums, size_t n) {
    for (size_t i = n / 2; i >= 1; i--) {
        down_heap(nums, i, n);
    }
    for (size_t i = n; i > 1; i--) {
        double t = nums[0];
        nums[0] = nums[i - 1];
        nums[i - 1] = t;
        down_heap(nums, 1, i - 1);
    }
}

// PickPivotAndPartition (ArraySortHelper.cs 458-505): the median of the
// first, middle and last element becomes the pivot value, moved to hi-1,
// and the two scans run under the runtime's own guards — the left below
// hi-1, the right above 0 — so neither scan needs a sentinel. len is above
// kThreshold when this runs.
size_t pick_pivot_and_partition(double *nums, size_t len) {
    size_t hi = len - 1;
    size_t middle = hi / 2;
    swap_if_greater(nums, 0, middle);
    swap_if_greater(nums, 0, hi);
    swap_if_greater(nums, middle, hi);
    double pivot = nums[middle];
    double t = nums[middle];
    nums[middle] = nums[hi - 1];
    nums[hi - 1] = t;
    size_t left = 0;
    size_t right = hi - 1;
    while (left < right) {
        // The runtime's pre-increment scan: the guard first, then the step,
        // then the comparison, and the step stays when the comparison ends
        // the scan.
        while (left < hi - 1) {
            left += 1;
            if (!(pivot > nums[left])) {
                break;
            }
        }
        while (right > 0) {
            right -= 1;
            if (!(pivot < nums[right])) {
                break;
            }
        }
        if (left >= right) {
            break;
        }
        t = nums[left];
        nums[left] = nums[right];
        nums[right] = t;
    }
    if (left != hi - 1) {
        t = nums[left];
        nums[left] = nums[hi - 1];
        nums[hi - 1] = t;
    }
    return left;
}

// IntroSort (ArraySortHelper.cs 411-456): the threshold partitions take the
// 2- and 3-element networks and the insertion sort, a spent depth limit
// takes the heap sort, and above that the median-of-three partition runs —
// the right side recursing with the decremented limit, the left side
// looping. The depth limit bounds the recursion, so no stack grows past it.
void intro_sort(double *nums, size_t len, int depth_limit) {
    size_t partition_size = len;
    while (partition_size > 1) {
        if (partition_size <= kThreshold) {
            if (partition_size == 2) {
                swap_if_greater(nums, 0, 1);
                return;
            }
            if (partition_size == 3) {
                swap_if_greater(nums, 0, 1);
                swap_if_greater(nums, 0, 2);
                swap_if_greater(nums, 1, 2);
                return;
            }
            insertion_sort(nums, partition_size);
            return;
        }
        if (depth_limit == 0) {
            heap_sort(nums, partition_size);
            return;
        }
        depth_limit -= 1;
        size_t p = pick_pivot_and_partition(nums, partition_size);
        intro_sort(nums + p + 1, partition_size - p - 1, depth_limit);
        partition_size = p;
    }
}

// BitOperations.Log2, the floor of the binary logarithm.
int log2_floor(uint64_t v) {
    int r = 0;
    while (v > 1) {
        v >>= 1;
        r += 1;
    }
    return r;
}

// GenericArraySortHelper<double>.Sort (ArraySortHelper.cs 283-313) with the
// default comparer, the path List<double>.Sort() reaches: the NaN pre-pass
// first, then IntroSort over the numbers behind it with the depth limit
// 2 * (Log2(length) + 1) over the pre-passed length.
void sort(double *nums, size_t len) {
    if (len <= 1) {
        return;
    }
    size_t nan_left = move_nans_to_front(nums, len);
    if (nan_left == len) {
        return;
    }
    size_t rest = len - nan_left;
    intro_sort(nums + nan_left, rest, 2 * (log2_floor(rest) + 1));
}

}  // namespace stat_sort

// The length of an LSL list, or -1 when the argument is not one. Phlox's
// parameter is an LSLList; an SLua script that passes anything else stops the
// script here the way a bad argument stops one on the pin.
int stat_list_length(lua_State *L, int index) {
    if (lua_isnil(L, index)) {
        return -1;
    }
    luaL_checktype(L, index, LUA_TTABLE);
    return lua_objlen(L, index);
}

// One collection pass of llListStatistics: every element of the list, read
// and converted the way the pin's Convert.ToDouble does (LSLSystemAPI.cs
// 16405-16406), written to out[0..] in element order, and the count
// returned. The element order is preserved because the pin sorts before the
// operations (16408) and the ported sort reads equal values' order from the
// input. out holds len slots and the pass writes at most one per element.
// A key element goes through the engine's own list-element cast, which
// allocates on the Lua heap: a closure and its debug name for the call
// (lapi.cpp 843-862), and a string for a compressed key's text (llsl.cpp
// 480-495). Under the script's memory limit an allocation raises "not enough
// memory" by longjmp (LUA_USE_LONGJMP), so the caller must keep `out` in
// memory the raise cannot strand: the Lua-owned buffer of the key path, or
// — when the scan in ll_list_statistics found no key element and the cast
// never runs — the shim's own vector, where nothing below allocates.
static size_t collect_stats(lua_State *L, int len, double *out) {
    size_t count = 0;
    for (int i = 0; i < len; i++) {
        lua_rawgeti(L, 2, i + 1);
        uint8_t type = luaSL_lsl_type(L, -1);
        if (type == static_cast<uint8_t>(LSLIType::LST_INTEGER)) {
            int is_number = 0;
            int value = lua_tointegerx(L, -1, &is_number);
            if (is_number != 0) {
                out[count++] = static_cast<double>(value);
            }
        } else if (type == static_cast<uint8_t>(LSLIType::LST_FLOATINGPOINT)) {
            int is_number = 0;
            double value = lua_tonumberx(L, -1, &is_number);
            if (is_number != 0) {
                out[count++] = value;
            }
        } else if (type == static_cast<uint8_t>(LSLIType::LST_STRING)) {
            size_t text_len = 0;
            const char *text = lua_tolstring(L, -1, &text_len);
            double value = 0.0;
            if (text != nullptr && parse_stat_double(text, text_len, &value)) {
                out[count++] = value;
            }
        } else if (type == static_cast<uint8_t>(LSLIType::LST_KEY)) {
            // Phlox stores a key in a list as its string (LSLSystemAPI.cs
            // 16126-16129, and PhloxExecutionScheduler.cs 3419's default key
            // is UUID.Zero.ToString()), so Convert.ToDouble parses a key's
            // text like any string. The engine's own list accessors cast an
            // element through lsl_cast_list_elem (lll.cpp 167-186) and the
            // shim does the same: a compressed key's text is the 36-character
            // hyphenated UUID, which does not parse and drops as the pin
            // drops it, and an uncompressed key — (key)"3" — parses like the
            // string it is.
            lua_pushcfunction(L, lsl_cast_list_elem, "lsl_cast_list_elem");
            lua_pushvalue(L, -2);
            luaSL_pushinteger(L, static_cast<int>(LSLIType::LST_STRING));
            lua_call(L, 2, 1);
            size_t text_len = 0;
            const char *text = lua_tolstring(L, -1, &text_len);
            double value = 0.0;
            if (text != nullptr && parse_stat_double(text, text_len, &value)) {
                out[count++] = value;
            }
            lua_pop(L, 1);
        } else if (type == static_cast<uint8_t>(LSLIType::LST_NULL)) {
            // Convert.ToDouble(null) is 0, so a null element counts as zero.
            out[count++] = 0.0;
        }
        // A vector, a rotation or anything else throws inside
        // Convert.ToDouble, and the catch drops it.
        lua_pop(L, 1);
    }
    return count;
}

// The result of one operation over the sorted numbers, Phlox 16408-16436:
// the ends and the ranges read the sorted array, the means walk it, an empty
// list or a list with no numbers is 0 (16403 and 16407), and an unknown
// operation is 0 (16436).
static double stat_result(int32_t operation, const double *nums, size_t count) {
    if (count == 0) {
        return 0.0;
    }
    double result = 0.0;
    switch (operation) {
        case kListStatRange:
            result = nums[count - 1] - nums[0];
            break;
        case kListStatMin:
            result = nums[0];
            break;
        case kListStatMax:
            result = nums[count - 1];
            break;
        case kListStatMean: {
            double sum = 0.0;
            for (size_t j = 0; j < count; j++) {
                sum += nums[j];
            }
            result = sum / static_cast<double>(count);
            break;
        }
        case kListStatMedian: {
            size_t m = count / 2;
            result = (count % 2 == 0) ? (nums[m - 1] + nums[m]) / 2.0 : nums[m];
            break;
        }
        case kListStatStdDev: {
            // Phlox 16416-16422: the sample deviation, and 0 for fewer than
            // two numbers, where the formula would divide 0 by 0.
            if (count >= 2) {
                double sum = 0.0;
                for (size_t j = 0; j < count; j++) {
                    sum += nums[j];
                }
                double mean = sum / static_cast<double>(count);
                double variance = 0.0;
                for (size_t j = 0; j < count; j++) {
                    double n = nums[j];
                    variance += (n - mean) * (n - mean);
                }
                result = std::sqrt(variance / static_cast<double>(count - 1));
            }
            break;
        }
        case kListStatSum: {
            double sum = 0.0;
            for (size_t j = 0; j < count; j++) {
                sum += nums[j];
            }
            result = sum;
            break;
        }
        case kListStatSumSquares: {
            double squares = 0.0;
            for (size_t j = 0; j < count; j++) {
                squares += nums[j] * nums[j];
            }
            result = squares;
            break;
        }
        case kListStatNumCount:
            result = static_cast<double>(count);
            break;
        case kListStatGeometricMean: {
            // Phlox 16426-16430: exp(log(product) / n). Math.Log of a
            // negative product is NaN, and NaN stays NaN through the exp.
            double product = 1.0;
            for (size_t j = 0; j < count; j++) {
                product *= nums[j];
            }
            result = std::exp(std::log(product) / static_cast<double>(count));
            break;
        }
        case kListStatHarmonicMean: {
            // Phlox 16431-16435: n / sum(1/x). A zero element makes the sum
            // infinite and the mean 0; a sum of zero gives the infinity a
            // double division gives.
            double reciprocals = 0.0;
            for (size_t j = 0; j < count; j++) {
                reciprocals += 1.0 / nums[j];
            }
            result = static_cast<double>(count) / reciprocals;
            break;
        }
        default:
            // An unknown operation is 0.
            break;
    }
    return result;
}

// Phlox 16401-16437. Every element goes through Convert.ToDouble (16405-
// 16406): an int or a float is counted, a string that parses is counted, a
// string that does not throws and the catch drops it, a null is 0, a key is
// its text and parses like a string (16126-16129), and a vector or a rotation
// throws and is dropped. An empty list or a list with
// no numbers is 0 (16403 and 16407). The list is sorted before the operations
// (16408), and the sums walk it in that order. An unknown operation is 0
// (16436). The result casts to float once, at the push.
//
// The collected numbers live in memory chosen by the list's keys, because
// the key cast allocates and an allocation under the script's memory limit
// raises by longjmp: a list holding a key collects into a Lua-owned buffer,
// which the engine's GC frees when the raise unwinds the call and across
// which no C++ object with a destructor is alive; a list without one
// collects into the shim's vector exactly as before, because that pass
// allocates nothing on the Lua heap. The 9 December 2026 review measured
// the single-storage shape this replaces: the key cast raised over the live
// vector on every refused call, the longjmp skipped its destructor, and a
// script grew the region process's native heap without bound by looping a
// pcall.
int ll_list_statistics(lua_State *L) {
    int32_t operation = check_int(L, 1, "llListStatistics");
    int len = stat_list_length(L, 2);
    if (len <= 0) {
        // A null list is 0, and so is a zero-length one.
        luaSL_pushfloat(L, 0.0f);
        return 1;
    }
    // The scan reads the element types and allocates nothing, so it runs
    // before any storage exists and no raise can strand any. It stops at the
    // first key. The list cannot change under the call: nothing below runs
    // script code, the raw gets bypass metamethods, and the script thread is
    // the only thread on the state.
    bool has_keys = false;
    for (int i = 0; i < len; i++) {
        lua_rawgeti(L, 2, i + 1);
        has_keys = luaSL_lsl_type(L, -1) == static_cast<uint8_t>(LSLIType::LST_KEY);
        lua_pop(L, 1);
        if (has_keys) {
            break;
        }
    }
    if (has_keys) {
        // The buffer is the call's own memory, owned by the engine's GC and
        // rooted on the stack for the pass: a raise inside the cast unwinds
        // cleanly and the buffer goes with it. lua_newbuffer raises rather
        // than returning null, its data is 8-byte aligned (Buffer's
        // alignas(8), lobject.h 358-365) and the engine's GC does not move
        // objects, so the pointer stays valid across the pass's calls. The
        // size is the list's own, and the list's own memory already paid for
        // it at construction; over the limit the buffer refuses the call the
        // way the cast refused it before, without the leak.
        double *nums =
            static_cast<double *>(lua_newbuffer(L, static_cast<size_t>(len) * sizeof(double)));
        size_t count = collect_stats(L, len, nums);
        stat_sort::sort(nums, count);
        double result = stat_result(operation, nums, count);
        lua_pop(L, 1);
        luaSL_pushfloat(L, static_cast<float>(result));
        return 1;
    }
    // The vector is constructed at the list's own length so collect_stats
    // writes into elements that exist: a reserve-only vector has size 0, and
    // writing through data() past size() is out of bounds by the standard
    // though the allocation is there (the pre-fix push_back loop grew the
    // size inside the reserved capacity; the mechanical conversion to
    // `out[count++]` has to construct the elements itself). The elements
    // past `count` are never read — the sort and the operations take the
    // count alone. Nothing in this branch raises (the scan excluded the key),
    // so no destructor crosses a longjmp here, and the vector's memory is
    // native, not charged against the script's limit.
    std::vector<double> nums(static_cast<size_t>(len));
    size_t count = collect_stats(L, len, nums.data());
    stat_sort::sort(nums.data(), count);
    double result = stat_result(operation, nums.data(), count);
    luaSL_pushfloat(L, static_cast<float>(result));
    return 1;
}

// A new table with the same elements in the same order. Phlox 16193-16194
// copies the data into a new list; the engine's own list functions clone for
// the same reason (lll.cpp 349-353).
void copy_list_elements(lua_State *L, int src, int len) {
    lua_createtable(L, len, 0);
    for (int i = 0; i < len; i++) {
        lua_rawgeti(L, src, i + 1);
        lua_rawseti(L, -2, i + 1);
    }
}

// Phlox 16189-16208. A null source is an empty list and a zero-length source
// is returned as it is (16191). A stride of 0 or less becomes 1 (16192). A
// length that equals the stride, or that the stride does not divide, is a
// copy in the same order (16193-16194). Otherwise the stride chunks take a
// Fisher-Yates shuffle on a fresh Random (16198-16203) and the result is
// rebuilt chunk by chunk (16204-16208); the stream is Q340's thread-local
// splitmix64, because the row compares the type and the length, not the
// permutation.
int ll_list_randomize(lua_State *L) {
    int32_t stride = check_int(L, 2, "llListRandomize");
    int len = stat_list_length(L, 1);
    if (len < 0) {
        lua_newtable(L);
        return 1;
    }
    if (len == 0) {
        lua_pushvalue(L, 1);
        return 1;
    }
    if (stride <= 0) {
        stride = 1;
    }
    if (len == stride || len % stride != 0) {
        copy_list_elements(L, 1, len);
        return 1;
    }
    int chunks = len / stride;
    // The permutation lives in a Lua-owned buffer for the reason the
    // statistics key path gives: lua_createtable below allocates on the Lua
    // heap and the script's memory limit refuses it by longjmp, and a
    // std::vector alive across that raise strands its buffer with its
    // destructor skipped ([csetjmp.syn]). The buffer is the call's own
    // memory, rooted on the stack, 8-byte aligned and unmoving for the pass;
    // lua_newbuffer raises before anything else exists, and the shuffle and
    // the rebuild below allocate nothing on the Lua heap beyond the table,
    // so no raise strands anything.
    int32_t *order =
        static_cast<int32_t *>(lua_newbuffer(L, static_cast<size_t>(chunks) * sizeof(int32_t)));
    for (int32_t i = 0; i < chunks; i++) {
        order[static_cast<size_t>(i)] = i;
    }
    for (int32_t i = chunks - 1; i >= 1; i--) {
        int32_t idx = static_cast<int32_t>(random_below(static_cast<uint32_t>(i + 1)));
        int32_t swap = order[static_cast<size_t>(i)];
        order[static_cast<size_t>(i)] = order[static_cast<size_t>(idx)];
        order[static_cast<size_t>(idx)] = swap;
    }
    lua_createtable(L, len, 0);
    for (int32_t i = 0; i < chunks; i++) {
        for (int32_t j = 0; j < stride; j++) {
            lua_rawgeti(L, 1, order[static_cast<size_t>(i)] * stride + j + 1);
            lua_rawseti(L, -2, i * stride + j + 1);
        }
    }
    return 1;
}

void register_list_stats(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_list_statistics, "ListStatistics");
        lua_rawsetfield(L, -2, "ListStatistics");
        lua_pushcfunction(L, ll_list_randomize, "ListRandomize");
        lua_rawsetfield(L, -2, "ListRandomize");
    }
    lua_pop(L, 1);
}

// ── P4.F2.5 (Q359): list text ──────────────────────────────────────────────
// The bodies follow Phlox's LSLSystemAPI.cs at the OpenSim-Tranquillity pin
// in REFERENCES.md (7dbaf74dd6d4c520d31875b7e37a31fade29323a): llList2CSV at
// 16136-16143, llCSV2List at 16151-16157, llDumpList2String at 16439-16447,
// llParseString2List at 16449-16451, llParseStringKeepNulls at 16613-16615
// and the shared ParseString2List at 19490-19515. The element string form is
// LSLList.cs's GetLSLStringItem (437-463) over Encoding.cs's Fixed (128-138).
// The C# sources are not copied.
//
// A list is read the way the engine's own list functions read one (lll.cpp):
// lua_objlen is the public form of the luaH_getn that GetListLength uses, and
// lua_rawgeti moves array elements without touching the rest of the table.
// One element's string form is the engine's own element cast,
// lsl_cast_list_elem_poszero (llsl.h), the same call the engine's
// DumpList2String makes per element through lsl_list_to_string (llsl.cpp
// 535-553, lll.cpp 391-402): in_list=true and without the negative-zero
// sign, which is the pin's Fixed rule — a value that rounds to all zeros has
// no sign (Encoding.cs 124-131), and the engine's own DumpList2String drops
// the sign the same way. lsl_list_to_string itself takes the engine's
// internal LuaTable handle, so it stays out of the shim and the joins below
// run here over per-element casts; the engine's internal headers (ltable.h,
// lapi.h, lgc.h) stay out, the rule Q358 recorded. Nothing here starts a
// thread, keeps a handle, or reads anything outside the script's own data.
//
// The five functions hold no native object carrying a destructor across a
// call that can raise: the element texts, the separator and spacer strings
// and the parse tokens are Lua-owned (stack strings, a GC buffer, table
// entries), so the script memory limit's longjmp refusal unwinds with the
// engine's GC owning everything and nothing is stranded — the Q358 rule the
// crate's README records for the statistics and randomize paths, and
// `tests/listtext_memcap.rs` replays the cap-refusal shape for this row. A
// null or error-typed element still stops the script in the first pass,
// before any result exists, the way the pin's `NullReferenceException`
// stops it (`GetLSLStringItem` calls `ToString` on the member and a null
// member throws), and the join and the parse are charged against the
// script's own memory limit instead of accumulating in native memory the
// limit never saw.

bool is_list_space(char c) {
    return c == ' ' || c == '\t' || c == '\n' || c == '\v' || c == '\f' || c == '\r';
}

// True when every element of the list has a string form: not null and not an
// error-typed value. Phlox's GetLSLStringItem throws on a null member; an
// error-typed value cannot come from an LSL script, and an SLua one that
// smuggles in a lightuserdata stops here the way a bad value stops it.
bool list_elements_stringable(lua_State *L, int list_index, int len) {
    for (int i = 0; i < len; i++) {
        lua_rawgeti(L, list_index, i + 1);
        uint8_t type = luaSL_lsl_type(L, -1);
        lua_pop(L, 1);
        if (type == static_cast<uint8_t>(LSLIType::LST_NULL) ||
            type == static_cast<uint8_t>(LSLIType::LST_ERROR)) {
            return false;
        }
    }
    return true;
}

// Push element i's string form: the result stays on the stack for the
// caller to measure or copy and pop. The caller has checked every element
// and reserved the stack; the cast is the engine's own, so the text a
// script sees is the text the engine's (string) cast of a list element
// writes, minus the negative-zero sign the pin does not keep either. The
// cast allocates on the Lua heap — the closure and its debug name and the
// result string — and the memory limit refuses it by longjmp, so nothing
// native is alive here (the Q358 rule). `lua_tolstring` sets the length to
// zero when it answers null (lapi.cpp 548-566), which the callers read as
// the empty text.
void push_list_element_string(lua_State *L, int list_index, int i) {
    lua_pushcfunction(L, lsl_cast_list_elem_poszero, "lsl_cast_list_elem_poszero");
    lua_rawgeti(L, list_index, i + 1);
    luaSL_pushinteger(L, static_cast<int>(LSLIType::LST_STRING));
    lua_call(L, 2, 1);
}

// Phlox 16136-16143: every element as GetLSLStringItem writes it — the
// engine's element cast, the six-digit float and vector form the pin's
// Fixed and Vector3ToStringWith6FractionalDigits write — joined with SL's
// ", ". A null or empty list is "". The join runs in two passes over the
// casts: the first measures the total in Lua strings the limit already
// counts, the second fills a Lua-owned buffer of that total, and the one
// allocation that returns the text — the push of the buffer's bytes — is
// charged against the script's own memory limit, where the pre-fix shape
// accumulated the text in a native std::string the limit never saw and
// stranded it on a refused push (the Q358 rule). The list cannot change
// under the two passes: nothing runs script code, the raw gets bypass
// metamethods, the casts are pure functions of their element, and the
// script thread is the only thread on the state.
int ll_list2csv(lua_State *L) {
    if (lua_isnil(L, 1)) {
        lua_pushstring(L, "");
        return 1;
    }
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    if (len == 0) {
        lua_pushstring(L, "");
        return 1;
    }
    if (!list_elements_stringable(L, 1, len)) {
        luaL_error(L, "llList2CSV: a list element has no string form");
    }
    luaL_checkstack(L, 8, "llList2CSV");
    // Pass one: measure. Every cast's text is read and popped, so the only
    // values ever live are Lua ones.
    size_t total = 0;
    for (int i = 0; i < len; i++) {
        push_list_element_string(L, 1, i);
        size_t text_len = 0;
        const char *text = lua_tolstring(L, -1, &text_len);
        total += text != nullptr ? text_len : 0;
        lua_pop(L, 1);
        if (i != 0) {
            total += 2; // the ", " between elements
        }
    }
    if (total == 0) {
        lua_pushstring(L, "");
        return 1;
    }
    // Pass two: fill the Lua-owned buffer. The buffer is the call's own
    // memory, rooted on the stack: a raise inside a cast or inside the
    // final push unwinds cleanly and the buffer goes with it (the shape
    // the statistics key path and the randomize rebuild use).
    char *buf = static_cast<char *>(lua_newbuffer(L, total));
    size_t at = 0;
    for (int i = 0; i < len; i++) {
        if (i != 0) {
            std::memcpy(buf + at, ", ", 2);
            at += 2;
        }
        push_list_element_string(L, 1, i);
        size_t text_len = 0;
        const char *text = lua_tolstring(L, -1, &text_len);
        if (text != nullptr && text_len != 0) {
            std::memcpy(buf + at, text, text_len);
        }
        at += text != nullptr ? text_len : 0;
        lua_pop(L, 1);
    }
    lua_pushlstring(L, buf, total);
    lua_remove(L, -2); // the buffer, below the result
    return 1;
}

// Phlox 16439-16447: the same strings joined with the separator; a null
// separator is "" (separator ?? string.Empty). A null or empty list is "".
// The two-pass join is the llList2CSV one's: measure in Lua strings, fill a
// Lua-owned buffer, one charged push for the result — no native text is
// ever alive across a call the memory limit can refuse by longjmp (the
// Q358 rule). The separator is the script's own string, rooted for the
// whole call, and the strings do not move (lobject.h 358-365). The
// engine's own DumpList2String (lll.cpp 391-402) refuses the nil separator
// this replacement answers with "", so the registration is what makes the
// pin's rule hold, and the nil-separator test in `tests/listtext_oracle.rs`
// is the one call shape that proves the registration wins.
int ll_dump_list2string(lua_State *L) {
    if (lua_isnil(L, 1)) {
        lua_pushstring(L, "");
        return 1;
    }
    luaL_checktype(L, 1, LUA_TTABLE);
    int len = lua_objlen(L, 1);
    if (len == 0) {
        lua_pushstring(L, "");
        return 1;
    }
    const char *sep = nullptr;
    size_t sep_len = 0;
    if (!lua_isnil(L, 2)) {
        if (lua_type(L, 2) != LUA_TSTRING) {
            luaL_error(L, "llDumpList2String: expected a string separator");
        }
        sep = lua_tolstring(L, 2, &sep_len);
    }
    if (!list_elements_stringable(L, 1, len)) {
        luaL_error(L, "llDumpList2String: a list element has no string form");
    }
    luaL_checkstack(L, 8, "llDumpList2String");
    // Pass one: measure. A null separator contributes nothing.
    size_t total = 0;
    for (int i = 0; i < len; i++) {
        push_list_element_string(L, 1, i);
        size_t text_len = 0;
        const char *text = lua_tolstring(L, -1, &text_len);
        total += text != nullptr ? text_len : 0;
        lua_pop(L, 1);
        if (i != 0) {
            total += sep_len;
        }
    }
    if (total == 0) {
        lua_pushstring(L, "");
        return 1;
    }
    // Pass two: fill the Lua-owned buffer.
    char *buf = static_cast<char *>(lua_newbuffer(L, total));
    size_t at = 0;
    for (int i = 0; i < len; i++) {
        if (i != 0) {
            if (sep_len != 0 && sep != nullptr) {
                std::memcpy(buf + at, sep, sep_len);
            }
            at += sep_len;
        }
        push_list_element_string(L, 1, i);
        size_t text_len = 0;
        const char *text = lua_tolstring(L, -1, &text_len);
        if (text != nullptr && text_len != 0) {
            std::memcpy(buf + at, text, text_len);
        }
        at += text != nullptr ? text_len : 0;
        lua_pop(L, 1);
    }
    lua_pushlstring(L, buf, total);
    lua_remove(L, -2); // the buffer, below the result
    return 1;
}

// Phlox 16151-16157: an empty or null source is an empty list; otherwise the
// source splits on "," and every piece is trimmed. The pieces are strings.
// The trim is the pin's string.Trim(), which trims Unicode whitespace; the
// shim trims the ASCII whitespace set, the same closeness question 5 of the
// plan leaves open (docs/found/Q359.md).
int ll_csv2list(lua_State *L) {
    if (lua_isnil(L, 1)) {
        lua_newtable(L);
        return 1;
    }
    if (lua_type(L, 1) != LUA_TSTRING) {
        luaL_error(L, "llCSV2List: expected a string");
    }
    size_t len = 0;
    const char *src = lua_tolstring(L, 1, &len);
    if (len == 0) {
        lua_newtable(L);
        return 1;
    }
    // One part per piece between commas: one more than the commas.
    int parts = 1;
    for (size_t i = 0; i < len; i++) {
        if (src[i] == ',') {
            parts += 1;
        }
    }
    lua_createtable(L, parts, 0);
    int index = 1;
    size_t begin = 0;
    for (size_t i = 0; i <= len; i++) {
        if (i != len && src[i] != ',') {
            continue;
        }
        size_t begin_trim = begin;
        size_t end_trim = i;
        while (begin_trim < end_trim && is_list_space(src[begin_trim])) {
            begin_trim += 1;
        }
        while (end_trim > begin_trim && is_list_space(src[end_trim - 1])) {
            end_trim -= 1;
        }
        lua_pushlstring(L, src + begin_trim, end_trim - begin_trim);
        lua_rawseti(L, -2, index);
        index += 1;
        begin = i + 1;
    }
    return 1;
}

// The separator and spacer lists of ParseString2List (19496-19499): nil is
// no list at all, and every element goes through o?.ToString(), so a null
// element is skipped and an element whose string form is empty is skipped
// (string.IsNullOrEmpty). The caller has checked both lists are tables.
// The string forms stay on the stack as Lua strings and the count comes
// back: no native object with a destructor is created here, because the
// cast allocates on the Lua heap and the memory limit refuses it by
// longjmp (the Q358 rule) — a refusal unwinds with the engine's GC owning
// everything. The engine's element cast writes a string element as itself
// and an integer as the decimal text .NET's ToString writes. A float or a
// vector element would take the six-digit cast form where .NET's ToString
// writes its own shortest form; no recorded case is one of those
// (docs/found/Q359.md). Returns the number of strings kept.
int collect_list_strings(lua_State *L, int index, const char *name) {
    int len = lua_objlen(L, index);
    luaL_checkstack(L, len + 8, name);
    int count = 0;
    for (int i = 0; i < len; i++) {
        lua_rawgeti(L, index, i + 1);
        uint8_t type = luaSL_lsl_type(L, -1);
        if (type == static_cast<uint8_t>(LSLIType::LST_NULL) ||
            type == static_cast<uint8_t>(LSLIType::LST_ERROR)) {
            lua_pop(L, 1);
            continue;
        }
        lua_pushcfunction(L, lsl_cast_list_elem_poszero, "lsl_cast_list_elem_poszero");
        // The element is under the function now; move it above so the call
        // frame reads (function, element, type).
        lua_insert(L, -2);
        luaSL_pushinteger(L, static_cast<int>(LSLIType::LST_STRING));
        lua_call(L, 2, 1);
        size_t text_len = 0;
        const char *text = lua_tolstring(L, -1, &text_len);
        if (text != nullptr && text_len != 0) {
            count += 1; // kept on the stack for the walk
        } else {
            lua_pop(L, 1); // a null form or an empty one: the pin skips it
        }
    }
    return count;
}

// The walk answers the pin's per-needle IndexOf with one monotone cursor
// per needle instead of a rescan. UTF-8 bytes stand in for .NET's UTF-16
// code units: an ASCII needle finds the same occurrences, and a multi-byte
// needle finds the same occurrences too, because no UTF-8 continuation byte
// equals an ASCII byte, and every position comparison stays in one unit, so
// the walk answers as the pin does for any needle. A cursor only moves
// forward: an occurrence before the walk position is consumed once and never
// rescanned, so each source position is examined at most twice per needle
// across the whole walk, where a rescan at every token boundary examined
// every remaining position once per token — quadratic in the source for an
// often-matching needle (the shape the review named: 60000 commas against a
// "," needle beside a never-matching one). Each needle stays a pointer and a
// length read from the stack and the cursors live in one Lua-owned buffer,
// so the walk holds no native object with a destructor across a call that
// can raise.
//
// Phlox 19490-19515, the shared body of llParseString2List (16449-16451,
// keepNulls false) and llParseStringKeepNulls (16613-16615, true). A null
// source is an empty list. The earliest separator or spacer match from pos
// wins; at one index a separator beats a spacer (the strict <), and within
// one list the first entry wins. The token before the match is added when
// keepNulls is true or the token is not empty; a spacer found at the match
// is then added as an element of its own; the position moves past the
// match. A separator is consumed; when nothing is found the last token is
// added and the walk ends. The result table is created before the walk and
// every token is a Lua string the moment it is known, so the whole parse is
// charged against the script's memory limit and no native object with a
// destructor is alive across a call that can raise (the Q358 rule): the
// separators and spacers are Lua strings on the stack, the cursors are the
// buffer's, and a refusal unwinds with the engine's GC owning everything.
// The table's index comes from `lua_gettop`, not a literal 4: an SLua call
// may pass more than three arguments, every one of them below the pushed
// values, and the walk must neither read them as needles nor write the
// tokens into them. The pin's method takes three parameters and the LSL
// compiler admits no more, so this is the shim's own tolerance, not a
// recorded case.
void parse_string2list(lua_State *L, const char *name, bool keep_nulls) {
    if (lua_isnil(L, 1)) {
        lua_newtable(L);
        return;
    }
    if (lua_type(L, 1) != LUA_TSTRING) {
        luaL_error(L, "%s: expected a string", name);
    }
    if (!lua_isnil(L, 2)) {
        luaL_checktype(L, 2, LUA_TTABLE);
    }
    if (!lua_isnil(L, 3)) {
        luaL_checktype(L, 3, LUA_TTABLE);
    }
    size_t src_len = 0;
    const char *src = lua_tolstring(L, 1, &src_len);
    lua_createtable(L, 0, 0);
    int table = lua_gettop(L);
    int nseps = lua_isnil(L, 2) ? 0 : collect_list_strings(L, 2, name);
    int nspacs = lua_isnil(L, 3) ? 0 : collect_list_strings(L, 3, name);
    // Stack layout: the caller's arguments — however many it passed — the
    // result table, the separators above it, then the spacers, then the
    // cursors. Both lists together fit the memory limit far below the
    // engine's 8000-slot ceiling for a C function's stack (luaconf.h 83),
    // so the walk needs no chunking; the strings do not move (lobject.h
    // 358-365), so the walk's pointers into them stay valid across the
    // token pushes.
    int sep_base = table + 1;
    int spc_base = sep_base + nseps;
    int nneedles = nseps + nspacs;
    // One int32 cursor per needle, in the call's own Lua-owned buffer (the
    // shape the randomize shuffle's chunk list uses). The source is a Lua
    // string under the script's memory limit, so every position fits an
    // int32; the buffer is rooted on the stack for the walk and the engine's
    // GC reclaims it when the frame pops.
    int32_t *cursor = nullptr;
    if (nneedles > 0) {
        cursor = static_cast<int32_t *>(
            lua_newbuffer(L, static_cast<size_t>(nneedles) * sizeof(int32_t)));
        for (int j = 0; j < nneedles; j++) {
            cursor[j] = 0;
        }
    }
    luaL_checkstack(L, 8, name);
    size_t pos = 0;
    int index = 0;
    for (;;) {
        size_t earliest = src_len;
        int found = -1;
        bool is_spacer = false;
        for (int j = 0; j < nneedles; j++) {
            int idx = j < nseps ? sep_base + j : spc_base + (j - nseps);
            bool spacer = j >= nseps;
            size_t needle_len = 0;
            const char *needle = lua_tolstring(L, idx, &needle_len);
            if (needle == nullptr || needle_len == 0) {
                continue; // the collection keeps no empty form; nothing matches
            }
            // The first occurrence at or after pos, from this needle's
            // cursor. Occurrences before pos are consumed and skipped; the
            // cursor never moves back, so each position is examined at most
            // twice across the whole walk.
            size_t c = cursor[j];
            size_t hit = src_len;
            while (c + needle_len <= src_len) {
                if (src[c] == needle[0] &&
                    std::memcmp(src + c, needle, needle_len) == 0) {
                    if (c >= pos) {
                        hit = c;
                        break;
                    }
                }
                c += 1;
            }
            // The loop exits at c <= src_len — the condition failed (c +
            // needle_len > src_len with needle_len >= 1) or it broke at a
            // hit — and src_len fits an int32 under the memory limit, so the
            // narrowing cast is in range.
            cursor[j] = static_cast<int32_t>(c);
            if (hit < earliest) {
                earliest = hit;
                found = idx;
                is_spacer = spacer;
            }
        }
        size_t token_len = earliest - pos;
        if (keep_nulls || token_len != 0) {
            lua_pushlstring(L, src + pos, token_len);
            index += 1;
            lua_rawseti(L, table, index);
        }
        if (found < 0) {
            break;
        }
        if (is_spacer) {
            lua_pushvalue(L, found);
            index += 1;
            lua_rawseti(L, table, index);
        }
        size_t found_len = 0;
        lua_tolstring(L, found, &found_len);
        pos = earliest + found_len;
    }
    if (nneedles > 0) {
        lua_pop(L, 1); // the cursor buffer, below the result
    }
    lua_pushvalue(L, table); // the table, on top for the caller
}

// Phlox 16449-16451: the shared body with keepNulls false — the empty
// tokens are dropped.
int ll_parse_string2list(lua_State *L) {
    parse_string2list(L, "llParseString2List", false);
    return 1;
}

// Phlox 16613-16615: the shared body with keepNulls true — the empty
// tokens stay.
int ll_parse_string_keep_nulls(lua_State *L) {
    parse_string2list(L, "llParseStringKeepNulls", true);
    return 1;
}

void register_list_text(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_list2csv, "List2CSV");
        lua_rawsetfield(L, -2, "List2CSV");
        lua_pushcfunction(L, ll_csv2list, "CSV2List");
        lua_rawsetfield(L, -2, "CSV2List");
        lua_pushcfunction(L, ll_dump_list2string, "DumpList2String");
        lua_rawsetfield(L, -2, "DumpList2String");
        lua_pushcfunction(L, ll_parse_string2list, "ParseString2List");
        lua_rawsetfield(L, -2, "ParseString2List");
        lua_pushcfunction(L, ll_parse_string_keep_nulls, "ParseStringKeepNulls");
        lua_rawsetfield(L, -2, "ParseStringKeepNulls");
    }
    lua_pop(L, 1);
}

// A script run here sees the memory functions, the pure string functions of
// P4.F1.7, the F1.2, F1.3, F1.5, F1.6, F1.9, F1.11 and structural list and
// search families, the five JSON functions of P4.F2.6 and P4.F2.7 (Q360,
// Q361), the list statistics and randomize of P4.F2.4b (Q358), the three
// list sorts of P4.F2.4 (Q357), the list text of P4.F2.5 (Q359), the list
// accessors of P4.F2.1 (Q354) and the hashes, so LSL `llGetMemoryLimit` and SLua
// `ll.GetMemoryLimit` work beside `Say`, `GetRegionFPS` and
// `GetRegionTimeDilation`, and every JSON function, every list sort and the
// hashes work beside them all. `DumpList2String` replaces the engine's own,
// which the pin's body and the row's recording govern. The pure string
// functions join on `ll` for the LSL scripts and on `iw` for the SLua ones.
// The scene-call bindings join on `ll` in all three environments (Q432c): a
// script the region did not start on a part is refused by the Rust entry with
// its own text, so the registration is the same everywhere and the refusal is
// where the difference reads.
void populate_say(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    register_say(L, "ll");
    register_say(L, "llcompat");
    register_pure(L, "ll");
    register_scene(L, "ll");
    register_iw(L);
    register_scene(L, "iw");
    populate_intconv(environment, L);
    populate_vector(environment, L);
    populate_numeric(environment, L);
    populate_game_control(environment, L);
    populate_json(L);
    populate_listaccess(environment, L);
    populate_listedit(environment, L);
    populate_listsearch(environment, L);
    populate_hashes(environment, L);
    populate_colour(environment, L);
    register_formatstrings(L);
    populate_random(environment, L);
    register_list_stats(L, "ll");
    register_list_stats(L, "llcompat");
    populate_list_sort(L);
    register_list_text(L, "ll");
    register_list_text(L, "llcompat");
    register_ossl(L);
    register_regex(L);
    // Replaces the four `osAES` placeholders `register_ossl` wrote (Q353).
    register_pure(L, "ossl");
    // The scene-call entries the patched compiler imports from `ossl` under
    // their full names (D167): Q530's six inertia calls, Q531's four
    // engine-identity and volume detect calls (P4.G18.2), Q546's three
    // creation stamps and `osGetPSTWallclock`, and Q535's six inventory-name
    // getters (P4.G19.1). They replace the placeholders `register_ossl`
    // wrote the way the pure ones do, and a script the region did not start
    // on a part is refused by the Rust entry with its own text, so the
    // registration is the same here as it is on `ll` (D181). The frame
    // thread answers them (D39), like the `ll` scene calls registered above.
    register_scene(L, "ossl");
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

// The runtime fault's message, for the entries that report one: a runtime
// fault keeps the engine's short string at the generic "runtime error"
// (Script.cpp 515-519); the Lua error message is the first line of the
// extended one (Script.cpp 521-527). The message is what the pin's kill
// shout carries (PhloxExecutionScheduler.cs 3475-3476), so it is what the
// run entries report. An out-of-memory or timeout fault already keeps its
// message in the short string, and a marked fault (the ModPow kill, Q336)
// keeps its message there too; those leave false and the caller reads the
// short string.
bool runtime_fault_message(Script *script, std::string *message) {
    if (script->getFaultKind() != Luau::Executor::FaultKind::Runtime) {
        return false;
    }
    const std::string &extended = script->getExtendedFaultString();
    const std::string::size_type newline = extended.find('\n');
    *message = newline == std::string::npos ? extended : extended.substr(0, newline);
    return !message->empty();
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
        // The runtime fault's message is what this reports (the helper above
        // carries the pin's reason); the short string answers the faults
        // that keep their message there.
        const std::string &short_text = script->getFaultString();
        const std::string *text = &short_text;
        std::string message;
        if (runtime_fault_message(script.get(), &message)) {
            text = &message;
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
    // The pin's ShoutError speaks through the same chat path llSay does, so
    // this run captures a shout as its first say when one comes first
    // (LSLSystemAPI.cs 658-662). The say-list entry installs no sink of its
    // own, so a shout there is dropped the way a quanta session's is.
    record.chat_sink = ChatSink::FirstSay;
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

// One dataserver event a lane call's body posted: the query key, then the
// answer text (LSLBuiltins.h 83 and builtins.txt 1639: event dataserver(
// key queryid, string data )). The session record queues these in answer
// order; see the `lane_events` field below.
struct LaneEventData {
    std::vector<uint8_t> key;
    std::vector<uint8_t> data;
};

// ── The URL calls' host state (P4.F3.9, Q373) ─────────────────────────────

// The pin's UrlModule posts its http_request event through the engine's
// PostScriptEvent, and the scheduler's per-script queue holds the post
// (UrlModule.cs 227-230, 279, 308-310). The region session keeps its own
// queue for the posts a URL call made: the engine's pending-event set is a
// bitmask and carries no arguments, so the payloads live here and the drive
// loop dispatches one at a time. The depth is the pin's EventQueue depth
// for an ordinary event (RuntimeState.cs QueueEvent, the 64 the flood
// recording shows); a post past it is dropped and counted for the caller's
// readout, as the pin drops it.
constexpr size_t kUrlEvents = 64;

// One posted http_request: the key, the status word and the event body,
// the three arguments the pin's PostScriptEvent carries (UrlModule.cs
// 227-230: urlcode, URL_REQUEST_GRANTED/DENIED, the URL with the legacy
// ending slash or the denial reason).
struct PendingUrlEvent {
    std::string code;
    std::string status;
    std::string body;
};

// The key the pin's no-module returns carry: UUID.Zero.ToString()
// (LSLSystemAPI.cs 15397-15399, 15405-15407), the NULL_KEY text.
const char kUrlNullKey[] = "00000000-0000-0000-0000-000000000000";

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
    // The region-start context keeps the XOR binding's sleep write out
    // (P4.F1.8, Q342): the trampoline checks this tag before it writes.
    StartRecord() { kind = HostRecordKind::Start; }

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
    // The rez's start parameter (Q450b): the integer the load request
    // carried, which the instance keeps for its whole life — the pin's
    // `ScriptState.StartParameter` (`PhloxExecutionScheduler.cs` 368 at
    // Pin10 `7dbaf74dd6`), set from `req.StartParam` when the start is fresh
    // or posts on_rez, and read back by `llGetStartParameter`
    // (`LSLSystemAPI.cs` 3128-3131), the Q508 row's getter. The pin does not
    // persist it: a restored script's is 0 again ("does not survive region
    // restarts (SVC-2251) or region change", the comment at 365-367), and
    // neither does this one. The drive pushes it as the on_rez handler's one
    // integer argument (542-549); a region start carries 0.
    int32_t start_parameter = 0;
    int count = 0;
    size_t bytes = 0;
    std::vector<uint8_t> packed;
    // The llSetTimerEvent request this drive recorded (P4.6): the raw LSL
    // seconds of its last request, and whether the drive made one. SetTimer
    // is a full reset per call (PhloxExecutionScheduler.cs 1231-1256: it
    // stores the interval, removes the timer handle and the queued timer
    // event, and arms only above zero), so the drive's last request leaves
    // the same observable state as applying every call in order, and the
    // host applies this one after the drive.
    bool timer_requested = false;
    double timer_seconds = 0.0;
    // The handles llListen has handed out in this session. The pin's listen
    // manager hands the lowest handle the script does not hold, counting from
    // 1 (PhloxListenManager.cs 272-276), and a reset or a state change
    // releases every listen the script holds — OnScriptReset and OnStateChange
    // both run ReleaseScriptResources, whose Remove(itemID) drops the item's
    // whole dictionary (LSLSystemAPI.cs 691-704, 807-811,
    // PhloxListenManager.cs 371-373) — so the next handle is again 1 and this
    // counter goes back to 0 with active_listens at both of those points
    // (Q245's review fix). With no per-handle registry in this seam the
    // counter is that lowest free handle while nothing is removed on its own;
    // llListenRemove and the duplicate-filter reuse are the later listen
    // row's. The filters, caps and rate are the listen row's (P4.7's manager,
    // P4.F3.3's builtins); this binding records the registration only, so the
    // recording's script runs.
    int32_t listen_handles = 0;
    // The events this drive ran to completion, as ran-event codes, in order:
    // the recording's event trace. At most one per slice, so at most
    // FERROAN_EXECUTOR_RAN_EVENTS.
    std::vector<int> ran;
    // The minimum event delay the script's last `llMinEventDelay` set, in
    // milliseconds (P4.10). This is the session's floor and outlives one
    // drive; `begin_drive` keeps it. The host function answers the script's
    // number the way the pin's `SetMinEventDelay` does
    // (`PhloxExecutionScheduler.cs` 3179-3186 at Pin10 `7dbaf74dd6`): a
    // duration at or below zero or NaN sets no floor, and a millisecond
    // product at or above 2^31 or +infinity saturates to 2147483647, as
    // the pin's net10.0 `(int)` cast does (`LslConvert.cs` 17-18).
    int32_t min_delay_ms = 0;
    // The handler starts this drive began, as [event code, floor ms at the
    // start] pairs in start order: the pin arms the minimum event delay at
    // every handler start but the wake delivery's (TB258), and the scheduler
    // decides the arming from this record. The codes are the ran-event
    // codes above; an event outside the vocabulary the codes name reads as
    // 0, which still arms (the floor is the pin's, not the code's). One
    // start per slice bounds the list by FERROAN_EXECUTOR_RAN_EVENTS entries.
    // `state_changed` is 1 when a handler requested a state change in this
    // drive: the pin's `StateChangePrep` clears the event queue there
    // (`RuntimeState.cs` 520-537), so the scheduler takes a held event with
    // it. All are this drive's: `begin_drive` empties them.
    std::vector<std::pair<int32_t, int32_t>> starts;
    int32_t state_changed = 0;

    // The reset and state-change observations (Q245, P4.11). `reset_requested`
    // is llResetScript's request, recorded by the binding inside the call; the
    // drive loop consumes it and runs the engine half of the pin's ResetNow
    // there (the handler is destroyed with its event, the script reloads to
    // its default state). `reset` reports the drive ran one, and the
    // scheduler runs ResetNow's other half on it. `timer_carried` reports the
    // drive committed a state change into a state that has `timer()`: the
    // pin's FindEventHandler re-arms the carried timer at that state's
    // state_entry delivery (CheckAndResetTimer), and the host arms it from
    // this flag. `state_exit_dropped` marks the departing state's posted
    // STATE_EXIT the pin drops at its delivery for want of a handler
    // (FindEventHandler's null); it joins the ran list right after the
    // handler that requested the change completed, as a negative ran code.
    // `active_listens` is the session's live llListen registrations: a state
    // change and a reset release them (OnStateChange and OnScriptReset), and
    // the report copies it out. Per-session, so `begin_drive` keeps it.
    bool reset_requested = false;
    bool reset = false;
    bool timer_carried = false;
    int32_t state_exit_dropped = 0;
    int32_t active_listens = 0;

    // The item's permission grant (P4.13d, Q250): `PermsMask` and
    // `PermsGranter` as the pin's reader leaves them on the document read
    // (XMRInstCtor.cs 814-815, 1058-1080, 1107-1110). A fresh start keeps
    // the zero key and 0 the pin's item holds before any grant; a document
    // start takes the grant the plan holds. `llGetPermissions` and
    // `llGetPermissionsKey` read these (LSLSystemAPI.cs 3406-3419, YEngine
    // LSL_Api.cs 4880-4895), and `llTakeControls`'s mask check reads the
    // mask (LSLSystemAPI.cs 3420-3429). Per-session: the grant outlives one
    // drive, as the pin's item fields do.
    std::string perms_granter = kZeroKeyText;
    int32_t perms_mask = 0;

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

    // The region's URL module (P4.F3.9), copied from the open's bridge. A
    // null `user` is the missing module: the four URL calls answer the
    // pin's no-module returns and post nothing (LSLSystemAPI.cs
    // 15393-15422). The struct is copied at the open; `user` stays alive
    // for the session, and only the script thread calls through it.
    FerroanUrlBridge bridge = {};
    // The http_request events the URL calls posted, in post order, and the
    // posts the depth dropped. The caller reads the count after every
    // drive; the record drains it with the read, as the say truncation
    // flags drain.
    std::vector<PendingUrlEvent> url_events;
    uint64_t url_dropped = 0;

    // Empty the outbox for the next drive. The caller took the last one.
    void begin_drive() {
        truncated = false;
        trunc_says = false;
        trunc_bytes = false;
        trunc_observed = 0;
        count = 0;
        bytes = 0;
        packed.clear();
        timer_requested = false;
        ran.clear();
        starts.clear();
        state_changed = 0;
        // The reset and state-change observations are this drive's (Q245):
        // a request left unconsumed by a faulted drive dies with it, and the
        // session closes on a fault.
        reset_requested = false;
        reset = false;
        timer_carried = false;
        state_exit_dropped = 0;
    }
};

// The ran-event codes of ferroan_executor.h, from the engine's event index.
int ran_code(int event) {
    switch (event) {
    case Luau::LSLEvent::StateEntry: return FERROAN_RAN_STATE_ENTRY;
    case Luau::LSLEvent::StateExit: return FERROAN_RAN_STATE_EXIT;
    case Luau::LSLEvent::Changed: return FERROAN_RAN_CHANGED;
    case Luau::LSLEvent::Timer: return FERROAN_RAN_TIMER;
    case Luau::LSLEvent::Listen: return FERROAN_RAN_LISTEN;
    case Luau::LSLEvent::RemoteData: return FERROAN_RAN_REMOTE_DATA;
    case Luau::LSLEvent::TouchStart: return FERROAN_RAN_TOUCH_START;
    case Luau::LSLEvent::Control: return FERROAN_RAN_CONTROL;
    case Luau::LSLEvent::Touch: return FERROAN_RAN_TOUCH;
    case Luau::LSLEvent::TouchEnd: return FERROAN_RAN_TOUCH_END;
    case Luau::LSLEvent::CollisionStart: return FERROAN_RAN_COLLISION_START;
    case Luau::LSLEvent::Collision: return FERROAN_RAN_COLLISION;
    case Luau::LSLEvent::CollisionEnd: return FERROAN_RAN_COLLISION_END;
    case Luau::LSLEvent::LandCollisionStart: return FERROAN_RAN_LAND_COLLISION_START;
    case Luau::LSLEvent::LandCollision: return FERROAN_RAN_LAND_COLLISION;
    case Luau::LSLEvent::LandCollisionEnd: return FERROAN_RAN_LAND_COLLISION_END;
    // Q375: the lane's own dataserver events report this code too — the
    // code having been 0, unreported, until the row.
    case Luau::LSLEvent::Dataserver: return FERROAN_RAN_DATASERVER;
    case Luau::LSLEvent::Email: return FERROAN_RAN_EMAIL;
    // Q450b: the rez's own on_rez post (PhloxExecutionScheduler.cs
    // 542-549 at Pin10), delivered by the start sequence between the
    // state_entry and the arrival changed.
    case Luau::LSLEvent::OnRez: return FERROAN_RAN_ON_REZ;
    case Luau::LSLEvent::LinkMessage: return FERROAN_RAN_LINK_MESSAGE;
    // Q450c: the object_rez post the region delivers to the scripts of the
    // prim a rez named (`LSLSystemAPI.cs` 6418-6423 at Pin10), through the
    // same posted-event path as every other kind.
    case Luau::LSLEvent::ObjectRez: return FERROAN_RAN_OBJECT_REZ;
    default: return 0;
    }
}

// The engine event a posted kind names (P4.10), or 0 for a kind the post
// entry does not carry. The two stimuli the region posts are the touch and
// the changed; the ran codes of every other event are refused here rather
// than run.
int region_event_for_code(int32_t code) {
    switch (code) {
    case FERROAN_RAN_TOUCH_START:
        return Luau::LSLEvent::TouchStart;
    case FERROAN_RAN_CHANGED:
        return Luau::LSLEvent::Changed;
    default:
        return 0;
    }
}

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
        // The sleep is the script's own (Q630a).
        mark_host_sleep(script);
    }
    return 0;
}

// llMinEventDelay (P4.10): the floor between handler starts, as the pin's
// `SetMinEventDelay` sets it (`PhloxExecutionScheduler.cs` 3179-3186 at
// Pin10 `7dbaf74dd6`; the LSL entry forwards at `LSLSystemAPI.cs`
// 2825-2832). The pin computes `seconds <= 0f ? 0 : (int)(seconds * 1000f)`
// in float arithmetic and stores the milliseconds on the script state; the
// host scheduler reads that value for its hold check and arms it at handler
// starts. The pin runs on net10.0 (`Directory.Build.props` 3, `global.json`
// SDK 10.0.113), and from .NET 9 on x64 its `(int)` cast saturates: a
// millisecond product at or above 2^31 and +infinity give 2147483647, NaN
// gives 0 — the pin's own note of the conversion is `LslConvert.cs`
// 17-18, and the probe recorded in `docs/found/Q244.md` measured the pin's
// expression on .NET 10.0.15 linux-x64. A duration at or below zero takes
// the pin's first branch and sets no floor. A double past the float range
// converts to ±infinity on that runtime, so the shim clamps it to the float
// range before narrowing — a `static_cast<float>` of such a double is
// undefined in C++ — and the clamped product overflows to the same
// infinity, giving the same saturated floor. The cast of a finite in-range
// product truncates toward zero as the pin's does. The call never faults a
// script over its argument.
int ll_start_min_event_delay(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0;
    }
    auto *record = static_cast<StartRecord *>(script->getHostContext());
    if (record == nullptr) {
        return 0;
    }
    if (std::this_thread::get_id() != record->owner) {
        // A handler runs on the thread that drives the session; an
        // off-thread call is the host's bug, and the floor is left as it
        // was rather than faulting the script.
        return 0;
    }
    double seconds_arg = lua_tonumberx(L, 1, nullptr);
    float seconds;
    if (std::isnan(seconds_arg)) {
        seconds = std::numeric_limits<float>::quiet_NaN();
    } else if (seconds_arg > std::numeric_limits<float>::max()) {
        seconds = std::numeric_limits<float>::infinity();
    } else if (seconds_arg < -std::numeric_limits<float>::max()) {
        seconds = -std::numeric_limits<float>::infinity();
    } else {
        seconds = static_cast<float>(seconds_arg);
    }
    int32_t ms = 0;
    if (!(seconds <= 0.0f)) {
        // The pin's cast only runs for a seconds above zero; NaN reaches it
        // and the saturating cast answers 0 for NaN.
        float millis = seconds * 1000.0f;
        if (std::isnan(millis)) {
            ms = 0;
        } else if (millis >= 2147483648.0f) {
            // +infinity and every finite product at or above 2^31 saturate
            // to int.MaxValue, as the pin's net10.0 cast does (measured).
            ms = 2147483647;
        } else {
            ms = static_cast<int32_t>(millis);
        }
    }
    record->min_delay_ms = ms;
    return 0;
}

// llSetTimerEvent (P4.6): the request is recorded here and the host applies
// it after the drive, as the pin's llSetTimerEvent hands the applied value to
// the scheduler's SetTimer (LSLSystemAPI.cs 2802-2819,
// PhloxExecutionScheduler.cs 1231-1256). The floor clamp at the API entry is
// the host's, with the engine's floor constant; the raw request is never read
// back, so the read-back interval is the applied value either way. A duration
// the LSL type system did not hand over reads as 0.0 and stops the timer, the
// same leniency as the sleep binding above.
int ll_set_timer_event(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0;
    }
    auto *record = static_cast<StartRecord *>(script->getHostContext());
    if (record == nullptr) {
        return 0;
    }
    if (std::this_thread::get_id() != record->owner) {
        record->off_thread = true;
        return 0;
    }
    record->timer_seconds = lua_tonumberx(L, 1, nullptr);
    record->timer_requested = true;
    return 0;
}

// The per-script listen cap this seam's count stops at: the pin's
// `PhloxListenManager.DefaultMaxListensPerScript` — 65 with no
// `[LL-Functions] max_listens_per_script` (the shipped ini sets 64) — which
// src/listens.rs carries as DEFAULT_MAX_LISTENS_PER_SCRIPT. Keep this equal
// to it. The configured ini value reaches the ListenManager with the config
// read; until then the manager and this seam both run the code default, and
// the seam's count stops at the cap the way the manager's registrations do,
// so a looping script cannot grow it past the cap (Q245's review fix).
constexpr int32_t LISTEN_PER_SCRIPT_CAP = 65;

// llListen (P4.6's seam for the recording's script): the registration, the
// handle and the cap. The pin's llListen hands the registration to the listen
// manager and returns the lowest free handle, or -1 once the script already
// holds the per-script cap (LSLSystemAPI.cs 5324-5353 returns what
// PhloxListenManager Add answers, and Add refuses the one past
// MaxListensPerScript with -1 and no script error, PhloxListenManager.cs
// 255-261); the filters, the rate and the self-mute are P4.7's (Q241's
// manager, Q366's builtins). This binding exists so `timers.lsl` runs: the
// recording's drives are posted to the session the way the region's chat
// delivery would post them once the wiring rows land.
int ll_listen(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0;
    }
    auto *record = static_cast<StartRecord *>(script->getHostContext());
    if (record == nullptr) {
        return 0;
    }
    if (std::this_thread::get_id() != record->owner) {
        record->off_thread = true;
        return 0;
    }
    if (record->active_listens >= LISTEN_PER_SCRIPT_CAP) {
        // The pin refuses the listen past the cap with -1 and no script
        // error, and consumes no handle (the cap check precedes the handle
        // scan, PhloxListenManager.cs 255-261); the count stays where it is,
        // and the refusal reports under the manager's own limit id with the
        // count the listen would have made.
        ferroan_limit_refuse("script.listen-per-script",
                             static_cast<unsigned long long>(LISTEN_PER_SCRIPT_CAP),
                             static_cast<unsigned long long>(record->active_listens) + 1,
                             "script listen");
        luaSL_pushnativeinteger(L, -1);
        return 1;
    }
    int32_t handle = record->listen_handles;
    if (handle < std::numeric_limits<int32_t>::max()) {
        record->listen_handles = handle + 1;
        handle += 1;
    }
    // The registration is live until a state change or a reset releases it
    // (OnStateChange and OnScriptReset, Q245): the drive loop zeroes the
    // count there and the report copies it out, so the recording's
    // "listens armed" and "listens after" read the live count.
    record->active_listens += 1;
    luaSL_pushnativeinteger(L, handle);
    return 1;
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
        lua_pushcfunction(L, ll_start_min_event_delay, "MinEventDelay");
        lua_rawsetfield(L, -2, "MinEventDelay");
    }
    lua_pop(L, 1);
}

// ── The four URL calls (P4.F3.9, Q373) ────────────────────────────────────
//
// The pin's shims are inline (SyscallShim.cs 4397-4428: the table ids 341
// to 344), each calling LSLSystemAPI's body (LSLSystemAPI.cs
// 15393-15422): the missing module answers llRequestURL and
// llRequestSecureURL the zero key, llGetFreeURLs 0 and llReleaseURL
// returns; with the module the call runs inline and the module's
// http_request post rides the engine's event queue, not the service lane
// (the row says so, and P4.21 is not a dependency). The bodies below are
// that shape: the bridge is the module, and the post is queued here for
// the drive loop to dispatch when the script is idle, as the pin's
// scheduler delivers a post between handlers.

// The record a URL call may run on: the region session's, on its owning
// thread. Null off the session or off the thread - a path a real session
// never takes, the bindings existing only in the region-start environment -
// where the caller answers no value and the flags make a faulted drive's
// copy-out skip the record, as the say callback's do.
StartRecord *url_record(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return nullptr;
    }
    auto *record = static_cast<StartRecord *>(script->getHostContext());
    if (record == nullptr || std::this_thread::get_id() != record->owner) {
        if (record != nullptr) {
            record->off_thread = true;
            record->bad = true;
        }
        return nullptr;
    }
    return record;
}

// Posts one http_request the module answered (UrlModule.cs 227-230, 279,
// 308-310). False when the queue is at the pin's depth: the post is
// dropped and counted, and the caller reports the count through the
// drive's readout.
bool url_event_push(StartRecord &record, const char *code, const char *status, const char *body,
                    size_t body_len) {
    if (record.url_events.size() >= kUrlEvents) {
        record.url_dropped += 1;
        return false;
    }
    record.url_events.push_back(
        PendingUrlEvent{code, status, std::string(body, body_len)});
    return true;
}

// llRequestURL and llRequestSecureURL (LSLSystemAPI.cs 15396-15413): the
// inline call, the zero key without the module, and with it the answer the
// module gives — the key the call returns, and the post the module made.
int url_request(lua_State *L, int secure) {
    StartRecord *record = url_record(L);
    if (record == nullptr) {
        return 0;
    }
    if (record->bridge.user == nullptr) {
        // The missing module: UUID.Zero.ToString(), and no post — the pin
        // returns before the module could post (15397-15399). The key
        // crosses as the engine's uuid value, the declared type (builtins
        // `key llRequestURL()`): a plain string would fault the compiler's
        // key-in-condition rule — `lsl.is_key_truthy` typeerrors for
        // anything that is not uuid userdata — and carry a string into a
        // key global's state snapshot.
        luaSL_pushuuidstring(L, kUrlNullKey);
        return 1;
    }
    char code[FERROAN_URL_CODE_BYTES];
    char status[FERROAN_URL_STATUS_BYTES];
    char body[FERROAN_URL_BODY_BYTES];
    size_t body_len = 0;
    char err[256];
    err[0] = '\0';
    if (record->bridge.request(record->bridge.user, secure, code, sizeof(code), status,
                               sizeof(status), body, sizeof(body), &body_len, err,
                               sizeof(err)) != 0) {
        // The bridge refused: an internal bound the pin has no path for.
        // The refusal reported its readout on the Rust side; the script
        // faults here, as any engine refusal faults a run.
        luaL_error(L, "url module refused the request: %s", err);
    }
    url_event_push(*record, code, status, body, body_len);
    // The granted key crosses as the engine's uuid value, as the no-module
    // answer above does: the call's declared type is `key`, and the value
    // the script holds must be one for the condition, list and snapshot
    // rules that read a key.
    luaSL_pushuuidstring(L, code);
    return 1;
}

int ll_request_url(lua_State *L) {
    return url_request(L, 0);
}

int ll_request_secure_url(lua_State *L) {
    return url_request(L, 1);
}

// llGetFreeURLs (LSLSystemAPI.cs 15420-15425): the module's free count,
// the total minus the map count (UrlModule.cs 453-456), and 0 without the
// module.
int ll_get_free_urls(lua_State *L) {
    StartRecord *record = url_record(L);
    if (record == nullptr) {
        return 0;
    }
    if (record->bridge.user == nullptr) {
        luaSL_pushnativeinteger(L, 0);
        return 1;
    }
    int32_t free_count = 0;
    char err[256];
    err[0] = '\0';
    if (record->bridge.free_urls(record->bridge.user, &free_count, err, sizeof(err)) != 0) {
        luaL_error(L, "url module refused the free count: %s", err);
    }
    luaSL_pushnativeinteger(L, free_count);
    return 1;
}

// llReleaseURL (LSLSystemAPI.cs 15411-15415): the shim pops one string
// (SyscallShim.cs 4421-4428) and the missing module returns (the pin's
// `urlMod?.ReleaseURL`). The argument is bounded before the bridge sees
// it; over the bound it is the pin's lookup-miss no-op, never a fault:
// the module's own URL bound is orders of magnitude smaller than the
// executor's, so its map can never hold a URL over either. The module
// bounds the URL itself before it copies or looks it up.
int ll_release_url(lua_State *L) {
    StartRecord *record = url_record(L);
    if (record == nullptr) {
        return 0;
    }
    if (lua_type(L, 1) != LUA_TSTRING) {
        luaL_error(L, "llReleaseURL: argument is not a string");
    }
    size_t url_len = 0;
    const char *url = lua_tolstring(L, 1, &url_len);
    if (url == nullptr) {
        luaL_error(L, "llReleaseURL: argument is not a usable string");
    }
    if (url_len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        // The pin's ReleaseURL has no failure path at all: it trims the
        // argument, misses and returns (UrlModule.cs 354-377), and a URL
        // over the executor's bound is far over the module's own 8 KiB URL
        // bound, so the map can never hold it - the pin's answer is the
        // lookup-miss no-op, and url_host.rs's release says the same. The
        // bridge is not reached: the chunk bound is the FFI's own argument
        // bound. No running script can hand over such an argument - the
        // VM's own memory stop (the pin's MemoryInfo.MAX_MEMORY, the same
        // 131,072 bytes as MEMORY_LIMIT_BYTES) faults the growth first -
        // so this branch guards the boundary against a restored payload,
        // which the 8 MiB state cap admits, and answers it the way the pin
        // answers every length: a miss no-op, the script surviving.
        return 0;
    }
    if (record->bridge.user == nullptr) {
        return 0;
    }
    char err[256];
    err[0] = '\0';
    if (record->bridge.release(record->bridge.user, url, url_len, err, sizeof(err)) != 0) {
        luaL_error(L, "url module refused the release: %s", err);
    }
    return 0;
}

// The http_request arguments the module's post carries, in the pin's order
// (UrlModule.cs 227-230): the key, the status word and the URL or the
// denial reason. The handler's three parameters read them off the stack.
void push_url_event(lua_State *handler, void *ctx) {
    const PendingUrlEvent *event = static_cast<const PendingUrlEvent *>(ctx);
    // The id crosses as the engine's uuid value, as the two requests'
    // returns do: the handler's declared parameter is `key request_id`
    // (builtins 1646), and `if (id)` reads it through the compiler's
    // key-in-condition rule. The status and the body are strings.
    luaSL_pushuuidlstring(handler, event->code.c_str(), event->code.size());
    lua_pushlstring(handler, event->status.c_str(), event->status.size());
    lua_pushlstring(handler, event->body.c_str(), event->body.size());
}

void register_url(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_get_free_urls, "GetFreeURLs");
        lua_rawsetfield(L, -2, "GetFreeURLs");
        lua_pushcfunction(L, ll_request_url, "RequestURL");
        lua_rawsetfield(L, -2, "RequestURL");
        lua_pushcfunction(L, ll_request_secure_url, "RequestSecureURL");
        lua_rawsetfield(L, -2, "RequestSecureURL");
        lua_pushcfunction(L, ll_release_url, "ReleaseURL");
        lua_rawsetfield(L, -2, "ReleaseURL");
    }
    lua_pop(L, 1);
}

// The timer row's two bindings, in the region-start environment: the
// llSetTimerEvent request the host applies after the drive, and the llListen
// registration seam (P4.6, Q240).
void register_start_timer(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_set_timer_event, "SetTimerEvent");
        lua_rawsetfield(L, -2, "SetTimerEvent");
        lua_pushcfunction(L, ll_listen, "Listen");
        lua_rawsetfield(L, -2, "Listen");
    }
    lua_pop(L, 1);
}

// llResetScript (Q245, P4.11). The pin's entry runs the reset inside the
// call: `llResetScript()` reaches `ApiResetScript`, and `ResetNow` runs on
// the scheduler thread the script runs on
// (`LSLSystemAPI.cs` 2836, `PhloxExecutionScheduler.cs` 841-902), so
// `script.Reset()` destroys the handler with its event — the statements
// after the call never run, and the event's completion never fires. The
// binding records the request and force-yields: the window ends at the
// next safepoint exactly as a sleep's does (`Script.cpp` interruptHandler,
// setForceYield), and the drive loop runs the engine half of the reset once
// the call returned — `Script::reset()` drops the instance and reloads the
// image's default state (fresh globals, the default state's state_entry
// pending, the sleep and the memory limit back to their defaults), which
// its contract allows at any time but inside an execution. The scheduler
// half — the queue clear with its drops, the reset throttle's sleep and
// warning — runs on the drive's report, as ResetNow's scheduler half runs
// on the pin's scheduler state.
int ll_reset_script(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return 0;
    }
    auto *record = static_cast<StartRecord *>(script->getHostContext());
    if (record == nullptr) {
        return 0;
    }
    if (std::this_thread::get_id() != record->owner) {
        record->off_thread = true;
        return 0;
    }
    record->reset_requested = true;
    script->setForceYield(true);
    return 0;
}

// The reset row's binding, in the region-start environment (Q245, P4.11).
void register_start_reset(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_reset_script, "ResetScript");
        lua_rawsetfield(L, -2, "ResetScript");
    }
    lua_pop(L, 1);
}

// A region-start script sees the say pair, the sleep binding, the minimum
// event delay binding, the memory functions, the region clock pair, the
// P4.F1.7 string bindings, the F1.2,
// F1.3, F1.5, F1.6, F1.9, F1.11 and structural list and search families, the five JSON functions of P4.F2.6 and
// P4.F2.7, the list accessors of P4.F2.1 (Q354), the scene-call
// bindings of Q432c and the four URL calls (P4.F3.9,
// Q373) — the same bindings the
// default-script run installs beside the sleep — plus the timer row's two
// bindings the region-start environment adds and the service-call lane's
// host functions. The sleep and the minimum event delay bindings are the
// region start's own, and the default-script and quanta environments do not
// carry `llMinEventDelay` until a row that needs it there says so
// (docs/found/Q244.md). The scene calls are the only ones this environment
// answers from the region frame: the start's session carries its part
// (D39), so a `state_entry` that reads or writes scene state is answered
// here. The URL calls answer the pin's no-module returns until the region's
// URL module is opened with the session.
// The region start is the production path for a loaded prim's
// scripts (ferroan_executor_region_open), and a script there calls the
// same functions the default run does: the review's fault was a region
// start calling llStringLength or iwReverseString faulting with "runtime
// error" where the default run returned the pin's values, because this
// environment omitted the registrations the other two carry.
//
// The lane functions (P4.21) are the calls the pin's shim defers off the
// interpreter or runs async: `llReadKeyValue` stands in for the
// OpenSim-specific `iwGetAgentData` the recording's parked sections call
// (the pin's compiler declares neither here; the stand-in defers under the
// pin's default advisor and carries the same failure value, SyscallShim.cs
// 6916), `llRequestUsername` is the recording's async call
// (builtins.txt 371, RunAsync), and `llRequestSimulatorData` (Q460) is the
// pin's `Defer` call whose advisor always answers yes
// (`SyscallShim.cs` 3939, shim 290; `LSLSystemAPI.cs` 16844-16904 at Pin10),
// carrying the same all-zeros key failure value the shim defers with. All
// are registered in the `ll` and `llcompat` tables, as Q246's permission
// functions and Q360's JSON getters are. A region session whose thread has
// no body registered for the call faults with the lane's own message. The
// `llRequestSimulatorData` body is the region frame's: the frame registers
// it on the script thread at startup (Q460, the frame's
// `simulator_data` module), the first production body on the seam. The
// other two still fault until the service wiring arrives, the same seam the
// pin's shim bodies sit behind.
//
// `llGetNextEmail` is the fourth of them and the second with a production
// body (Q273a), and it is not a stand-in: the engine declares it
// (`builtins.txt` 158,
// `void llGetNextEmail( string address, string subject )`) and the pin's shim
// routes it through `RunAsync` (`SyscallShim.cs` 2345-2357), so it is the real
// call, registered in the `ll` and `llcompat` tables like the others. Its body
// is registered per session under the item whose script parked, because the
// door it reaches is built from that session's host facts.
void populate_start(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    register_start_say(L, "ll");
    register_start_say(L, "llcompat");
    // The permission grant the session holds (P4.13d, Q250): the two getters
    // and the take-controls check the restored and fresh scripts run.
    register_start_perms(L, "ll");
    register_start_perms(L, "llcompat");
    register_url(L, "ll");
    register_url(L, "llcompat");
    register_pure(L, "ll");
    register_scene(L, "ll");
    register_iw(L);
    register_scene(L, "iw");
    register_start_timer(L, "ll");
    register_start_timer(L, "llcompat");
    register_start_reset(L, "ll");
    register_start_reset(L, "llcompat");
    populate_intconv(environment, L);
    populate_vector(environment, L);
    populate_numeric(environment, L);
    populate_game_control(environment, L);
    populate_json(L);
    populate_listaccess(environment, L);
    populate_listedit(environment, L);
    populate_listsearch(environment, L);
    populate_hashes(environment, L);
    populate_colour(environment, L);
    register_formatstrings(L);
    populate_random(environment, L);
    register_list_stats(L, "ll");
    register_list_stats(L, "llcompat");
    populate_list_sort(L);
    register_list_text(L, "ll");
    register_list_text(L, "llcompat");
    register_ossl(L);
    register_regex(L);
    // Replaces the four `osAES` placeholders `register_ossl` wrote (Q353).
    register_pure(L, "ossl");
    // The scene-call entries the patched compiler imports from `ossl` under
    // their full names (D167): Q530's six inertia calls, Q531's four
    // engine-identity and volume detect calls (P4.G18.2), Q546's three
    // creation stamps and `osGetPSTWallclock`, and Q535's six inventory-name
    // getters (P4.G19.1). They replace the placeholders `register_ossl`
    // wrote the way the pure ones do, and a script the region did not start
    // on a part is refused by the Rust entry with its own text, so the
    // registration is the same here as it is on `ll` (D181). The frame
    // thread answers them (D39), like the `ll` scene calls registered above.
    register_scene(L, "ossl");

    register_lane(L, "ll", "llReadKeyValue", "ReadKeyValue");
    register_lane(L, "llcompat", "llReadKeyValue", "ReadKeyValue");
    register_lane(L, "ll", "llRequestUsername", "RequestUsername");
    register_lane(L, "llcompat", "llRequestUsername", "RequestUsername");
    register_lane(L, "ll", "llRequestSimulatorData", "RequestSimulatorData");
    register_lane(L, "llcompat", "llRequestSimulatorData", "RequestSimulatorData");
    register_lane(L, "ll", "llGetNextEmail", "GetNextEmail");
    register_lane(L, "llcompat", "llGetNextEmail", "GetNextEmail");
}

// `changed(integer)` takes an LSL integer, the same push the memory
// functions use (llsl.cpp 1374-1385). The context is the mask's address —
// `session.change` for the start's own post, `head.change` for a changed
// head (Q507); both are `int32_t`, and the drive picks the source.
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
    // The default state handles `changed()` and the start brings an arrival
    // change (`change != 0`): the start posted it. The pin posts the arrival
    // changed only when `ArrivalChange(req)` is non-zero and the state has
    // the handler (`PhloxExecutionScheduler.cs` 562-566, 619-638 at Pin10);
    // a rez's arrival change is 0, so a rez posts none.
    bool has_changed = false;
    // The posted `changed` has not run and no state change dropped it.
    // `OnStateChange` clears the pending queue (PhloxExecutionScheduler.cs
    // 3082-3113), so a state change takes the post with it.
    bool changed_owed = false;
    // The load posted `on_rez` (Q450b): the request's `PostOnRez`, which the
    // pin posts unconditionally — whether or not the state handles it
    // (`PhloxExecutionScheduler.cs` 542-549 at Pin10) — and the delivery
    // drops a post no handler takes (ProcessEventQueue's FindEventHandler
    // null, 1810-1812). Never re-set once delivered or dropped.
    bool post_on_rez = false;
    // The posted `on_rez` has not run and no state change dropped it. It
    // sits between `state_entry` and the posted `changed`, the pin's post
    // order (the comment at 536-541: state_entry, then on_rez, then attach,
    // then the arrival changed).
    bool on_rez_owed = false;
    // `on_rez` ran to completion, as `ran_changed` does for the changed:
    // the session-cumulative start-sequence readout.
    bool ran_on_rez = false;
    // A posted event of the region (P4.10): the engine event and its one
    // integer argument (the touch's detected count, the changed mask), and
    // whether the delivery has not run and no state change dropped it. The
    // scheduler owns the queue these come from; the shim runs one at a
    // time, as the pin's delivery runs one PostedEvent per start.
    int posted_event = Luau::LSLEvent::None;
    int32_t posted_arg = 0;
    bool posted_owed = false;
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
    // The document's globals, waiting to be placed once more after the
    // staged main (Q247). The document entry places them at load, as the
    // pin's LoadInitialState does whatever `m_Running` is — that write
    // stands for a start nothing drives and for a stopped session's save
    // payload. The staged main's initializers reset every declared global
    // to its typed default when the drive resumes it (the compiled code
    // names each `_g<name>`; LSLCompiler.cpp visit(LSLGlobalVariable)
    // 509-535), so the drive places them again the moment main finishes,
    // before any handler reads — the arm in drive_region_start. One-shot:
    // the flag clears at the placement. The session owns the copy: a held
    // session outlives the open call that parsed the blob, and every later
    // drive takes the same arm — `region_continue` shares
    // `drive_region_start` — where it is a no-op once the flag has
    // cleared. A stopped session is never driven at all (the parcel-paused
    // session stays paused for its lifetime), so its load-time placement
    // is never clobbered.
    std::vector<ParsedGlobal> document_globals;
    bool document_globals_pending = false;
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

// The posted event one drive is handed to deliver: the front of the session's
// posted queue (P4.6), as the ferroan_executor.h codes. The payload pointers
// stay valid for the call only; the pusher reads them while the engine sets
// up the handler's arguments, and the engine does not keep them.
struct HeadEvent {
    int kind = FERROAN_HEAD_NONE;
    int32_t channel = 0;
    const uint8_t *name = nullptr;
    size_t name_len = 0;
    const uint8_t *key = nullptr; // 16 bytes
    const uint8_t *message = nullptr;
    size_t message_len = 0;
    // The touch and collision event's values (Q272): the engine's event
    // index (touch_start through land_collision_end), the integer argument
    // every touch and collision handler reads, and the vector argument the
    // three land handlers read. The detect records stay on the Rust side;
    // the engine's `llDetected*` getters are a later stage and the handler's
    // own arguments are these.
    int event = 0;
    int32_t count = 0;
    float pos[3] = {0.0f, 0.0f, 0.0f};
    // The `remote_data` event's values (Q443): the type, the channel and
    // message-id texts, the data's integer and text. The sender argument the
    // pin passes on all three kinds is the empty string, which the pusher
    // pushes itself (XmlRequest.cs 81, 103; LSLSystemAPI.cs 15497).
    int32_t rd_type = 0;
    const uint8_t *rd_channel = nullptr;
    size_t rd_channel_len = 0;
    const uint8_t *rd_message = nullptr;
    size_t rd_message_len = 0;
    int32_t rd_idata = 0;
    const uint8_t *rd_sdata = nullptr;
    size_t rd_sdata_len = 0;
    // The `dataserver` event's values (Q375): the query key's 16 bytes and
    // the answer's text, as the region's notecard fan-out posts them once a
    // fetch answer lands (PhloxEngine.cs 2137-2163 at Pin10).
    const uint8_t *ds_key = nullptr; // 16 bytes
    const uint8_t *ds_data = nullptr;
    size_t ds_data_len = 0;
    // The `changed` event's mask (Q507): the part's `Changed` flag word the
    // frame posted, the one integer the handler reads. The start-posted
    // changed rides `session.change`; this one rides the head, and the
    // delivery arm pushes whichever the event came from.
    int32_t change = 0;
    // The `control` event's values (Q475): the agent's 16 key bytes and the
    // two flag words the pin's `SendControlsToScripts` posts per registered
    // script (`ScenePresence.cs` 6679-6740 at Pin10) — the held word and the
    // edge word, which the handler reads as `level` and `edge`
    // (`builtins.txt` 1629). The entry refuses a head without the full 16
    // bytes, so the pusher reads them whole.
    const uint8_t *ctrl_agent = nullptr; // 16 bytes
    int32_t ctrl_held = 0;
    int32_t ctrl_change = 0;
    // The `email` event's packed mail (Q273a): four [u32 little-endian
    // length][bytes] runs in the event's own order — time, sender, subject,
    // message — then one i32 little-endian `numLeft`. The Rust side packs it
    // (`crate::service`), bounds the four texts at EMAIL_POST_BYTES and
    // reports script.email-post-bytes before the post; the runs are validated
    // here once, at the boundary, so the pusher below reads a buffer it knows
    // fits. The pointer stays valid for the call only, as the others do.
    const uint8_t *email = nullptr;
    size_t email_len = 0;
    // The `link_message` event's four arguments (Q243): the sender prim's
    // link number, `num`, `str` and `id`. The pin builds them in this order
    // (LSLSystemAPI.cs 3081-3082 at Pin10 — `m_host.LinkNum`, `num`,
    // `str ?? string.Empty`, `id ?? UUID.Zero.ToString()`) and the handler's
    // own parameters are the same four in the same order
    // (SupportedEventList.cs 181-186's `{Integer, Integer, String, Key}`, the
    // engine's declaration the same, builtins.txt 1640 at SLua a02d459a). The
    // event's detect array is the empty one the call builds
    // (`new DetectParams[0]`, 3083), so the head carries no array.
    int32_t lm_sender = 0;
    int32_t lm_num = 0;
    const uint8_t *lm_text = nullptr;
    size_t lm_text_len = 0;
    const uint8_t *lm_key = nullptr; // 16 bytes
    // The `object_rez` event's one argument (Q450c): the rezzed object's root
    // key. The pin's `PostObjectRez` posts it as the text of the root's uuid
    // (`LSLSystemAPI.cs` 6420 at Pin10, `new object[] { rootKey }`), the engine
    // interns that text as a key and the handler's own declaration is
    // `object_rez( key id )` (builtins.txt 1643 at SLua a02d459a,
    // SupportedEventList.cs 237-242's `{VarType.Key}`), so the Rust side sends
    // the same 16 bytes the pin's text parses to — `Uuid::as_bytes()`, the
    // order `parse_uuid_str` assembles — and the pusher below pushes them the
    // way the listen head's speaker key and the control head's agent ride. The
    // event's detect array is the empty one the call builds
    // (`new DetectParams[0]`, 6420), so the head carries no array. The entry
    // refuses a head without the full 16 bytes, so the pusher reads them whole.
    const uint8_t *oz_key = nullptr; // 16 bytes
};

// The `listen()` handler's four arguments (integer channel, string name, key
// id, string message), pushed from the head the drive was handed. The bounds
// are the caps ferroan_executor_region_continue refuses a longer event at.
void push_listen_args(lua_State *handler, void *ctx) {
    const HeadEvent *head = static_cast<const HeadEvent *>(ctx);
    luaSL_pushnativeinteger(handler, head->channel);
    lua_pushlstring(handler, reinterpret_cast<const char *>(head->name), head->name_len);
    luaSL_pushuuidbytes(handler, head->key);
    lua_pushlstring(handler, reinterpret_cast<const char *>(head->message), head->message_len);
}

// The `remote_data()` handler's six arguments (integer type, key channel,
// key message id, string sender, integer data, string data), pushed from the
// head the drive was handed (Q443). The order and the types are the pin's:
// `XmlRequest.cs` 76-84 and 98-106 build the three kinds' arguments in this
// order, the engine's event table declares the handler
// `remote_data(integer event_type, key channel, key message_id, string
// sender, integer idata, string sdata)` (`builtins.txt` 1644 at SLua
// a02d459a), and the pin's Phlox table declares the same
// (`SupportedEventList.cs` 251-256 at Pin10,
// `{Integer, Key, Key, String, Integer, String}`). The pin's posts carry the
// channel and the message id as text (`channelID.ToString()`,
// `UUID.Zero.ToString()`; the module's own texts, `XMLRPCModule.cs` 236
// and 537), and the engine converts each to its declared key: the
// string-to-key cast is `luaSL_pushuuidlstring` (llsl.cpp 410-412), which
// interns a valid UUID's text as the engine's compact key — the same push
// the scene key answers ride. The handler's own code then behaves as the
// pin's: `key == key` compares the interned userdata (llsl.cpp
// `push_uuid_common` 1142-1188), `if (key)` is `lsl.is_key_truthy`, which
// raises a type error on anything that is not a UUID userdata (llsl.cpp
// 909-925), and `(string)key` formats the compact bytes back to the
// hyphenated text (llsl.cpp 480-499). A plain Lua string in these two slots
// answers 0 to the standard `message_id == gSent` pattern — a key against
// userdata is never equal — and stops the script on `if (message_id)`. The
// sender is the empty string on every kind, as all three posts pass it
// (`XmlRequest.cs` 81, 103; `LSLSystemAPI.cs` 15502). The bounds are the caps
// ferroan_executor_region_continue refuses a longer event at.
void push_remote_data_args(lua_State *handler, void *ctx) {
    const HeadEvent *head = static_cast<const HeadEvent *>(ctx);
    luaSL_pushnativeinteger(handler, head->rd_type);
    luaSL_pushuuidlstring(handler, reinterpret_cast<const char *>(head->rd_channel),
                          head->rd_channel_len);
    luaSL_pushuuidlstring(handler, reinterpret_cast<const char *>(head->rd_message),
                          head->rd_message_len);
    lua_pushliteral(handler, "");
    luaSL_pushnativeinteger(handler, head->rd_idata);
    lua_pushlstring(handler, reinterpret_cast<const char *>(head->rd_sdata), head->rd_sdata_len);
}

// The touch and collision handler's argument (Q272): the count. The pin
// posts `touch_start` and `touch_end` with the one detect record's count
// (`PostTouchEvent`'s `new object[] { 1 }`, PhloxEngine.cs 1189-1190), a
// grab update with the same one (GrabUpdateParams, 1193-1196), and the three
// collision kinds with the filtered collider count (`OnScriptColliderStart`
// and its neighbours, the posts at 1233, 1240 and 1247:
// `new object[] { det.Length }`). The engine's
// event table declares the handler `touch_start(integer num_detected)` and
// the rest (builtins.txt 1615-1620 at the pinned slua).
void push_object_count_args(lua_State *handler, void *ctx) {
    const HeadEvent *head = static_cast<const HeadEvent *>(ctx);
    luaSL_pushnativeinteger(handler, head->count);
}

// The land collision handler's argument (Q272): the ground position. The pin
// posts each of the three land kinds with the collider's position as its only
// argument (`OnScriptLandColliderStart`, `OnScriptLandColliding` and
// `OnScriptLandColliderEnd`, PhloxEngine.cs 1292-1310: `new object[] {
// detobj.posVector }`), and the engine's event table declares the handler
// `land_collision_start(vector pos)` and the rest (builtins.txt 1621-1623 at
// the pinned slua). `lua_pushvector` is the VM's own vector push (lua.h 274).
void push_object_pos_args(lua_State *handler, void *ctx) {
    const HeadEvent *head = static_cast<const HeadEvent *>(ctx);
    lua_pushvector(handler, head->pos[0], head->pos[1], head->pos[2]);
}

// The `dataserver()` handler's two arguments — the query key, then the
// answer's text (LSLBuiltins.h 83 and builtins.txt 1639: event dataserver(
// key queryid, string data )) — pushed from the head the drive was handed
// (Q375). The key crosses as the engine holds a key: its 16 bytes pushed
// compactly, the same push the listen head's speaker key rides
// (llsl.cpp luaSL_pushuuidbytes), and the same representation the pin's
// fan-out lands — it passes the queryId's text and the engine's
// string-to-key cast interns it (luaSL_pushuuidlstring parses the text to
// these same 16 bytes), which is also what the scene's KEY answer rides:
// the frame answers the reader's key as its canonical text, and the push
// interns it. The script's `query_id == gQuery` therefore compares one
// representation on both sides of the exchange. The bound is the cap
// ferroan_executor_region_continue refuses a longer event at.
void push_dataserver_args(lua_State *handler, void *ctx) {
    const HeadEvent *head = static_cast<const HeadEvent *>(ctx);
    luaSL_pushuuidbytes(handler, head->ds_key);
    lua_pushlstring(handler, reinterpret_cast<const char *>(head->ds_data), head->ds_data_len);
}

// The `control()` handler's three arguments (key agent, integer held,
// integer changed), pushed from the head the drive was handed (Q475): the
// pin's `SendControlsToScripts` posts the agent's key and the two flag words
// per registered script (`ScenePresence.cs` 6679-6740 at Pin10), and both
// the engine's event table (`builtins.txt` 1629, `control(key id, integer
// level, integer edge)`) and the pin's (`SupportedEventList.cs` 124-131)
// declare the handler in this order. The key rides the same interned push
// the listen event's does (`luaSL_pushuuidbytes`, llsl.cpp 1244-1247) — the
// 16 bytes are the engine's compact form, and the entry refuses a head whose
// agent is not the full 16, so the push reads them whole.
void push_control_args(lua_State *handler, void *ctx) {
    const HeadEvent *head = static_cast<const HeadEvent *>(ctx);
    luaSL_pushuuidbytes(handler, head->ctrl_agent);
    luaSL_pushnativeinteger(handler, head->ctrl_held);
    luaSL_pushnativeinteger(handler, head->ctrl_change);
}

// The `email` event's packed mail (Q273a): four [u32 little-endian
// length][bytes] runs in the event's own order, then one i32 little-endian
// `numLeft`. The four texts together are bounded at
// FERROAN_EXECUTOR_EMAIL_POST_BYTES on the Rust side, so the buffer carries at
// most that plus the four length headers and the integer.
constexpr size_t kEmailWireOverhead = 20;

// Reads a little-endian uint32 at `at`. The caller has checked the bytes.
uint32_t email_wire_u32(const uint8_t *buffer, size_t at) {
    return static_cast<uint32_t>(buffer[at]) |
           (static_cast<uint32_t>(buffer[at + 1]) << 8) |
           (static_cast<uint32_t>(buffer[at + 2]) << 16) |
           (static_cast<uint32_t>(buffer[at + 3]) << 24);
}

// Whether `buffer` of `length` bytes is exactly the shape `push_email_args`
// reads: four length-prefixed runs whose lengths leave room for the fourth's
// own bytes and for the trailing integer, and nothing after it. Checked once at
// the boundary, so the pusher walks a buffer that fits.
bool email_wire_fits(const uint8_t *buffer, size_t length) {
    if (buffer == nullptr || length > FERROAN_EXECUTOR_EMAIL_POST_BYTES + kEmailWireOverhead) {
        return false;
    }
    size_t at = 0;
    for (size_t run = 0; run < 4; run++) {
        if (length - at < 4) {
            return false;
        }
        uint32_t span = email_wire_u32(buffer, at);
        if (span > FERROAN_EXECUTOR_EMAIL_POST_BYTES) {
            return false;
        }
        at += 4;
        if (length - at < span) {
            return false;
        }
        at += span;
    }
    return length - at == 4;
}

// The `email()` handler's five arguments (string time, string address, string
// subject, string msg, integer num_left), pushed from the packed mail the head
// carries (Q273a). The order and the types are the pin's: `LSLSystemAPI.cs`
// 15462-15469 builds `new object[] { email.time, email.sender, email.subject,
// email.message, email.numLeft }`, and the engine's event table declares the
// handler `email( string time, string address, string subject, string msg,
// integer num_left )` (`builtins.txt` 1631). The four texts are pushed on as
// the queue holds them — the pin's null-coalescing at 15476-15477 belongs to
// the offer to the other engines, not to this post — and the integer pushes as
// a native integer, as the remote_data pusher does for its own.
void push_email_args(lua_State *handler, void *ctx) {
    const HeadEvent *head = static_cast<const HeadEvent *>(ctx);
    const uint8_t *buffer = head->email;
    size_t at = 0;
    for (int run = 0; run < 4; run++) {
        uint32_t span = email_wire_u32(buffer, at);
        at += 4;
        lua_pushlstring(handler, reinterpret_cast<const char *>(buffer + at), span);
        at += span;
    }
    int32_t num_left = static_cast<int32_t>(email_wire_u32(buffer, at));
    luaSL_pushnativeinteger(handler, num_left);
}

// The `link_message()` handler's four arguments (integer sender_num, integer
// num, string str, key id), pushed from the head the drive was handed (Q243).
// The order and the types are the pin's: `LSLSystemAPI.cs` 3081-3082 builds
// them as `m_host.LinkNum`, `num`, `str ?? string.Empty` and
// `id ?? UUID.Zero.ToString()`, the pin's Phlox event table declares the
// handler `link_message(integer sender_num, integer num, string str, key id)`
// (`SupportedEventList.cs` 181-186 at Pin10,
// `{Integer, Integer, String, Key}`), and the engine's own declaration is the
// same (`builtins.txt` 1640 at SLua a02d459a). The sender is the sender prim's
// link number, not the link number the call targeted, and Phlox sends it as it
// is; YEngine sends 0 for a single-prim object (`LSL_Api.cs` 5815-5817), a
// divergence from the Phlox reference this row does not reproduce (D124). The
// key is the caller's 16 bytes, pushed the way the listen handler's key is
// (`luaSL_pushuuidbytes`), so the handler's own `(string)id` and `==` behave as
// the pin's: the text formats back to the hyphenated UUID and the comparison
// compares the interned userdata. The bounds are the caps
// ferroan_executor_region_continue refuses a longer event at.
void push_link_message_args(lua_State *handler, void *ctx) {
    const HeadEvent *head = static_cast<const HeadEvent *>(ctx);
    luaSL_pushnativeinteger(handler, head->lm_sender);
    luaSL_pushnativeinteger(handler, head->lm_num);
    lua_pushlstring(handler, reinterpret_cast<const char *>(head->lm_text), head->lm_text_len);
    luaSL_pushuuidbytes(handler, head->lm_key);
}

// The `object_rez()` handler's one argument — the rezzed root's key
// (LSLSystemAPI.cs 6418-6423 at Pin10 7dbaf74dd6, the post at 6420), pushed
// from the head the drive was handed (Q450c). The key crosses as the engine
// holds a key: its 16 bytes pushed compactly, the same push the listen head's
// speaker key, the dataserver head's query key and the control head's agent
// ride (`luaSL_pushuuidbytes`, llsl.cpp 1244-1247), and the same
// representation the pin's own post lands — it passes the root uuid's text and
// the engine's string-to-key cast interns it to these same 16 bytes. The
// script's `(string)id` therefore prints what the post carried, which is what
// the recording reads back. The entry refuses a head whose key is null, so the
// push reads the full 16.
void push_object_rez_args(lua_State *handler, void *ctx) {
    const HeadEvent *head = static_cast<const HeadEvent *>(ctx);
    luaSL_pushuuidbytes(handler, head->oz_key);
}

// The work clock of a drive (Q630a). The engine reads its quanta clock at
// the window's start (Script.cpp beginRunWindow) and at every safepoint
// interrupt (Script.cpp interruptHandler — the VM's interrupt points are the
// calls, back-edges, concatenations and the table and closure allocations),
// so a clock that advances by `step` on every read bounds a run window by
// interpreter work instead of by charged wall time: the pin's own bound is
// a count of interpreter ticks a pass (PhloxExecutionScheduler.cs 66-69 at
// Pin10, INSTRUCTION_FREQUENCY = 48 ticks per DoWork pass and
// SCRIPT_TIMESLICE = 8 per script), not charged time. The region drive
// installs one per slice with ClockUse; the quanta runner installs its own
// per resume.
//
// The last clock installed on a thread wins for that thread's run: the
// engine reads the quanta clock on the thread executing the VM — the region
// sessions and the quanta runner both take the Resident policy, whose
// handler stays resident and checks the clock itself, and the deadline
// installers' own scheduling reads the wall clock, not this one — so a
// region drive on the script thread and a quanta call on its caller never
// step one another's clock: the thread-local `current` is what separates
// them, and the quanta mutex beside the runner keeps two quanta calls from
// interleaving inside one environment. This is not a watchdog thread.
struct StepClock {
    double clock = 0.0;
    double step = 0.0;
    static thread_local StepClock *current;

    static double read() {
        if (current == nullptr) {
            return 0.0;
        }
        current->clock += current->step;
        return current->clock;
    }
};

thread_local StepClock *StepClock::current = nullptr;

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
    // What the drive did with the posted head (FERROAN_HEAD_*): it stays
    // queued, it was delivered, the state has no handler and it dropped, or
    // a timer request recorded during this drive removed it.
    int head_outcome = FERROAN_HEAD_STAYS;
};

// The slices one drive runs. A drive is one scheduler pass's work for this
// script; the run queue and the sleep heap own what is left. The script
// thread reports a drive that stops here as the script.region-start-slices
// delay (docs/LIMITS.md).
constexpr int kRegionStartSlices = FERROAN_EXECUTOR_REGION_START_SLICES;

// One slice's window, in the work clock's units (Q630a). The region clock
// advances one unit on every read (StepClock above), and the engine reads
// it at the window's start and at every safepoint interrupt, so a window of
// this many units ends after about this many safepoints of interpreter work
// however slow the host is: the bound is interpreter work, as the pin's is
// (PhloxExecutionScheduler.cs 66-69 at Pin10: INSTRUCTION_FREQUENCY = 48
// ticks a DoWork pass, SCRIPT_TIMESLICE = 8 ticks per script), not charged
// time. One drive is at most kRegionStartSlices windows of it, and a long
// start goes back to the run queue rather than holding the script thread.
// The engine bills allocations as time beside the reads (getAllocationCharge,
// 50 ns each); the allocation opcodes are safepoints themselves, so
// garbage-producing code still spends the window. The engine adds a
// punishment sleep to a window that overruns three times its quanta
// (Script.cpp tryYield); a deschedule no longer overruns a work window, and
// a punishment the drive meets is dropped, never served as the script's
// park (the slice-top check below).
// The value is sized from the recorded runs, not from the pin's tick count:
// the heaviest start a first-drive readout needs whole measures 1,092 reads
// per drive — the colour replay's sections, the animation replay's 780 — and
// 8 windows of 8,192 units leave that start about 60 times of headroom, so
// a start this heavy still answers one drive on any host. The cap's work
// stays the cap's: the 2,000,000-iteration URL handler loop of
// `url_bounds.rs` measures 2,000,003 reads in a window and so outruns the
// drive's 65,536-unit budget, and the delay the limit reports keeps firing
// for the runs it exists for.
constexpr double kRegionStartWorkStep = 1.0;
constexpr double kRegionStartWorkQuanta = 8192.0;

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
int drive_region_start(RegionSession &session, const HeadEvent &head_in, DriveOutcome &out,
                       char *err, size_t err_cap) {
    // The drive is an execute call: the session refuses a save until it
    // returns (P4.27a, the shim's half of "not inside an execute call").
    ExecutingGuard guard(session);
    Script *script = session.script.get();
    out.finished = false;
    out.sleep = 0.0f;
    out.more = false;
    out.lane_parked = false;
    out.head_outcome = FERROAN_HEAD_STAYS;
    // The head this drive still may deliver. Clearing it after the delivery
    // point takes it keeps a later slice from delivering it twice; the host
    // pops or removes it from its queue on the reported outcome.
    HeadEvent head = head_in;
    // Whether a head delivered a CHANGED this drive (Q507): the Changed arm
    // then pushes the head's mask, where a start-posted changed pushes
    // `session.change`. Set once at the delivery and read once by the arm —
    // a resumed handler does not re-run the arm, and a start-posted changed
    // always runs before any head, so the flag cannot misattribute.
    bool head_changed = false;
    // A kill marker from an earlier drive does not carry over: this drive's
    // `handler_killed` reads only a kill this drive raised (Q353).
    t_host_kill.clear();
    for (int slice = 0; slice < kRegionStartSlices; slice += 1) {
        // A sleep the host has not served parks the script: beginRunWindow
        // requires the sleep to have been served, so resuming here would be
        // the host's bug, not the script's. The park is the script's own
        // only when the host glue wrote the sleep (Q630a): the engine's
        // slowness punishment lands in the same getSleep(), and a drive
        // never reports or serves it as the script's — it drops it, and
        // the next slice resumes the handler that safepoint broke under a
        // fresh window. The pin has no punishment at all: its slices are
        // counted interpreter work (PhloxExecutionScheduler.cs DoTimeslices),
        // and a slow pass costs the script nothing but the wall time it took.
        if (script->getSleep() > 0.0f) {
            if (session.record.host_sleep) {
                out.sleep = script->getSleep();
                return 0;
            }
            script->setSleep(0.0f);
        }
        // A lane call parks the script (P4.21): the drive neither resumes the
        // parked handler nor runs the session's remaining events. The lane
        // owns the session until the scheduler answers the call.
        if (session.record.lane_parked) {
            out.lane_parked = true;
            return 0;
        }
        int event = Luau::LSLEvent::None;
        // Whether this slice's pick is the posted event of the region
        // (P4.10): the dispatch runs it with its own one-integer argument,
        // not the start's changed mask.
        bool posted_pick = false;
        // This slice's dataserver event comes from the posted head (Q375),
        // not from the lane's answer queue: the dispatch below tells the two
        // apart by this flag alone, reset every slice.
        bool head_dataserver = false;
        if (!script->isHandlerActive()) {
            // The engine only pends state_exit when the departing state
            // handles it. The commit runs the change into the new state's
            // handlers, with state_entry as the only pending event when the
            // state handles it (Script.h nextState).
            if (script->isStateChangePending() &&
                (script->getCurrentEvents() & Luau::LSLEventBit::StateExit) == 0) {
                script->nextState();
                // The pin's FindEventHandler re-arms the carried timer when
                // the new state's state_entry is delivered and the state has
                // timer() (CheckAndResetTimer: the interval survives the
                // change, the handle does not — OnStateChange took it off
                // the heap with the rest). The host arms it from this flag
                // with the interval the timer row keeps (Q245).
                if ((script->getEventHandlers() & Luau::LSLEventBit::Timer) != 0) {
                    session.record.timer_carried = true;
                }
                // A new state without state_entry takes the pin's posted
                // STATE_ENTRY dropped at its delivery (FindEventHandler's
                // null): the engine pends nothing for it, so the drop joins
                // the trace here, after the STATE_EXIT drop the change's
                // handler completion recorded.
                if ((script->getEventHandlers() & Luau::LSLEventBit::StateEntry) == 0) {
                    session.record.ran.push_back(-ran_code(Luau::LSLEvent::StateEntry));
                }
            }
            const uint64_t current = script->getCurrentEvents();
            if ((current & Luau::LSLEventBit::StateExit) != 0) {
                event = Luau::LSLEvent::StateExit;
            } else if ((current & Luau::LSLEventBit::StateEntry) != 0) {
                event = Luau::LSLEvent::StateEntry;
            } else if (session.on_rez_owed) {
                // The rez's own on_rez post (Q450b), in the pin's post order:
                // after `state_entry`, before the arrival changed
                // (`PhloxExecutionScheduler.cs` 536-549 at Pin10). The pin
                // posted it with the load whether or not the state handles
                // it; the delivery drops a post no handler takes
                // (ProcessEventQueue's FindEventHandler null, 1810-1812),
                // and this drive drops it the same way — the post leaves
                // the session without a ran entry, as the pin's trace never
                // runs a dropped event.
                if ((script->getEventHandlers() & Luau::LSLEventBit::OnRez) == 0) {
                    session.on_rez_owed = false;
                    continue;
                }
                event = Luau::LSLEvent::OnRez;
            } else if (session.changed_owed && session.has_changed) {
                event = Luau::LSLEvent::Changed;
            } else if (session.posted_owed) {
                // The scheduler resolved the posted event's handler before
                // it posted (`region_handles`, the pin's FindEventHandler
                // drop at ProcessEventQueue 1810-1812, which the scheduler
                // owns at both the post and the drain), so a posted event
                // here always has one in the current state: the pin's
                // delivery layer trusts the queue's lookup as it runs.
                event = session.posted_event;
                posted_pick = true;
            } else if (head.kind != FERROAN_HEAD_NONE) {
                // The posted event: the fired timer's TIMER, the region's
                // LISTEN (P4.6), the module's REMOTE_DATA (Q443) — the
                // drained inbound request and send answer, and the open's
                // own channel — or a touch or collision OBJECT_EVENT
                // (Q272), whose event index names one of the nine — or the
                // fetch answer's DATASERVER (Q375), the query key and the
                // answer's text the region's notecard fan-out posted — or
                // the part's CHANGED (Q507), the viewer's CONTROL (Q475), the
                // prim's EMAIL (Q273a), the mail one script took off the queue
                // every script of the prim shares, or the region's
                // LINK_MESSAGE (Q243), which every script of the targeted prim
                // is posted. A timer request recorded during this drive
                // already removed a TIMER — SetTimer's RemovePendingTimerEvent
                // (PhloxExecutionScheduler.cs 1248) runs while the handler is
                // in flight, before this delivery point — and a state without
                // the handler drops it, as the pin's delivery does
                // (ProcessEventQueue's FindEventHandler null, 1811): the plain
                // script of P4.19e's recording, which has no link_message
                // handler, is dropped that way.
                if (head.kind == FERROAN_HEAD_TIMER && session.record.timer_requested) {
                    out.head_outcome = FERROAN_HEAD_REPLACED;
                    // The drive ends only when nothing is left: a dataserver
                    // event a lane answer queued still waits (P4.21).
                    out.finished = session.record.lane_events.empty();
                    return 0;
                }
                // The kind's bit and event in one switch: a kind outside the
                // eight carries no bit, and the check below drops it there as
                // a state without the handler does — the entry's whitelist
                // refuses such a head before the drive, so this is the second
                // line, not the first.
                uint64_t bit = 0;
                int kind_event = Luau::LSLEvent::None;
                switch (head.kind) {
                case FERROAN_HEAD_TIMER:
                    bit = Luau::LSLEventBit::Timer;
                    kind_event = Luau::LSLEvent::Timer;
                    break;
                case FERROAN_HEAD_LISTEN:
                    bit = Luau::LSLEventBit::Listen;
                    kind_event = Luau::LSLEvent::Listen;
                    break;
                case FERROAN_HEAD_REMOTE_DATA:
                    bit = Luau::LSLEventBit::RemoteData;
                    kind_event = Luau::LSLEvent::RemoteData;
                    break;
                case FERROAN_HEAD_OBJECT_EVENT:
                    // The entry validated the index (touch_start through
                    // land_collision_end) at the boundary; the mask bit is
                    // the engine's own (LSLBuiltins.h lslEventBit).
                    bit = Luau::lslEventBit(head.event);
                    kind_event = head.event;
                    break;
                case FERROAN_HEAD_DATASERVER:
                    // The fetch answer the region's notecard fan-out posted
                    // (Q375): the query key and the answer's text ride the
                    // head, as the dispatch below reads them.
                    bit = Luau::LSLEventBit::Dataserver;
                    kind_event = Luau::LSLEvent::Dataserver;
                    break;
                case FERROAN_HEAD_CHANGED:
                    bit = Luau::LSLEventBit::Changed;
                    kind_event = Luau::LSLEvent::Changed;
                    break;
                case FERROAN_HEAD_CONTROL:
                    bit = Luau::LSLEventBit::Control;
                    kind_event = Luau::LSLEvent::Control;
                    break;
                case FERROAN_HEAD_EMAIL:
                    // The prim's mail (Q273a): the packed runs the boundary
                    // validated above ride the head, as `push_email_args`
                    // below reads them. The entry's whitelist refused every
                    // other kind before the drive, so this is the last head
                    // the switch can take.
                    bit = Luau::LSLEventBit::Email;
                    kind_event = Luau::LSLEvent::Email;
                    break;
                case FERROAN_HEAD_LINK_MESSAGE:
                    // The link message's mask bit is the engine's own too
                    // (Q243), and the entry validated the kind at the
                    // boundary, as the object case's index is. Main's case
                    // assigns `event` itself, main's switch carrying one
                    // assignment per case; this row's switch carries the kind
                    // in `kind_event` and assigns `event` once, after the
                    // handler-mask check below. Main's line is therefore
                    // re-applied here as `kind_event`, which keeps its
                    // delivery; writing `event` in this case would be
                    // overwritten by that one assignment with the `None` the
                    // variable was initialised to, and the drive would hand
                    // the engine no event at all.
                    bit = Luau::LSLEventBit::LinkMessage;
                    kind_event = Luau::LSLEvent::LinkMessage;
                    break;
                case FERROAN_HEAD_OBJECT_REZ:
                    // The rezzed object's key (Q450c): the mask bit is the
                    // engine's own — `LSLEventBit::ObjectRez`, the bit of
                    // `LSLEvent::ObjectRez` 31 in `LSLBuiltins.h`'s
                    // `LUAU_LSL_EVENTS`, which `lslEventBit` holds for any
                    // index 1 to 64 — and the entry validated the kind and the
                    // key's presence at the boundary, as the control case's
                    // agent is. A state with no `object_rez` handler takes the
                    // drop below, which is the pin's `FindEventHandler` null
                    // (`PhloxExecutionScheduler.cs` 1811-1813).
                    bit = Luau::LSLEventBit::ObjectRez;
                    kind_event = Luau::LSLEvent::ObjectRez;
                    break;
                default:
                    break;
                }
                if ((script->getEventHandlers() & bit) == 0) {
                    out.head_outcome = FERROAN_HEAD_DROPPED;
                    out.finished = session.record.lane_events.empty();
                    return 0;
                }
                event = kind_event;
                if (head.kind == FERROAN_HEAD_CHANGED) {
                    // The delivery arm pushes the mask this head carries,
                    // not the start-posted one (Q507). A start-posted changed
                    // runs before any head — the chain above prefers it — and
                    // once it has run `changed_owed` is false for the rest of
                    // the drive, so the flag cannot misattribute a later arm;
                    // a resumed handler does not re-run the arm at all.
                    head_changed = true;
                }
                out.head_outcome = FERROAN_HEAD_DELIVERED;
                // This slice delivers the head's dataserver, not a lane
                // answer's: the dispatch below reads the head's payload for
                // it and the lane queue's for the other.
                head_dataserver = head.kind == FERROAN_HEAD_DATASERVER;
                head.kind = FERROAN_HEAD_NONE;
            } else if (!session.record.lane_events.empty()) {
                // A dataserver event the lane call's body posted (P4.21): the
                // oldest one. The pin queues every event its script posts
                // (PostDataserverEvent) and delivers them the next time the
                // script runs, after the queued events, in order.
                event = Luau::LSLEvent::Dataserver;
            } else if (!session.record.url_events.empty()) {
                // The URL posts wait behind the start's own events, in post
                // order, as the pin's queue holds them: the start posted
                // state_entry and changed first, and a URL call posts while
                // the handler runs.
                event = Luau::LSLEvent::HttpRequest;
            } else {
                out.finished = true;
                return 0;
            }
            if (event == Luau::LSLEvent::HttpRequest) {
                if ((script->getEventHandlers() & Luau::LSLEventBit::HttpRequest) == 0) {
                    // A post the state has no handler for is dropped, as
                    // the pin's delivery drops it (FindEventHandler null,
                    // PhloxExecutionScheduler.cs).
                    session.record.url_events.erase(session.record.url_events.begin());
                    continue;
                }
            } else if (event == Luau::LSLEvent::StateExit || event == Luau::LSLEvent::StateEntry ||
                event == Luau::LSLEvent::Dataserver) {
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
            // A handler start: the floor at this instant is what the pin's
            // ArmMinDelay would read, and the code is the ran-event code the
            // drive report and the post entry share (an event outside that
            // vocabulary reads as 0 and still arms — the floor is the pin's,
            // not the code's). One pick per slice bounds the list.
            session.record.starts.push_back(
                {ran_code(event), session.record.min_delay_ms});
        }
        // The slice runs under the work clock (Q630a): this slice's own
        // clock, installed before the window so the window's reads step it
        // and endRunWindow still runs under it.
        ClockUse clock(kRegionStartWorkStep);
        RunWindow window(*script, kRegionStartWorkQuanta);
        RunResult result;
        if (posted_pick) {
            // A posted event of the region (P4.10) takes its one integer
            // argument: the touch's detected count (the pin posts 1,
            // PostTouchEvent's `new object[] { 1 }`) or the changed mask.
            result = script->callEventHandler(event, push_start_change, &session.posted_arg);
        } else if (event == Luau::LSLEvent::Changed) {
            // The mask comes from whichever source posted this changed (Q507):
            // the head the drive was handed, or the start's own post.
            result = script->callEventHandler(event, push_start_change,
                                              head_changed ? static_cast<void *>(&head.change)
                                                           : static_cast<void *>(&session.change));
        } else if (event == Luau::LSLEvent::OnRez) {
            // The rez's on_rez (Q450b): the handler reads the one integer
            // the pin posts with it — the request's `StartParam`
            // (`PhloxExecutionScheduler.cs` 542-549 at Pin10, the same value
            // the instance keeps at 368 for `llGetStartParameter`, Q508's
            // read). The push is the changed's: one LSL integer.
            result =
                script->callEventHandler(event, push_start_change, &session.record.start_parameter);
        } else if (event == Luau::LSLEvent::HttpRequest) {
            // The delivered event's bit is raised as the pin's dispatch
            // raises it, and the push carries the post's three arguments
            // (UrlModule.cs 227-230). The handler start consumes them, so
            // the queue pops whatever the run returns: a resume continues
            // on the arguments already on the handler's stack. The push
            // reads the payload and does not write it; the engine's
            // context parameter is the non-const pointer its contract
            // states.
            PendingUrlEvent *payload = &session.record.url_events.front();
            script->setCurrentEvents(
                script->getCurrentEvents() | Luau::LSLEventBit::HttpRequest);
            result = script->callEventHandler(event, push_url_event, payload);
            session.record.url_events.erase(session.record.url_events.begin());
            script->setCurrentEvents(
                script->getCurrentEvents() & ~Luau::LSLEventBit::HttpRequest);
        } else if (event == Luau::LSLEvent::Listen) {
            result = script->callEventHandler(event, push_listen_args, &head);
        } else if (event == Luau::LSLEvent::RemoteData) {
            result = script->callEventHandler(event, push_remote_data_args, &head);
        } else if (event == Luau::LSLEvent::Email) {
            // The prim's email event (Q273a): the mail one script took off the
            // queue every script of the prim shares, posted by
            // `PostObjectEvent` to each of them. The five arguments come out of
            // the packed buffer the head carries, which stays valid for the
            // call.
            result = script->callEventHandler(event, push_email_args, &head);
        } else if (event >= Luau::LSLEvent::TouchStart && event <= Luau::LSLEvent::CollisionEnd) {
            // The touch and collision events (Q272): the handler reads the
            // one count argument the pin posts with them.
            result = script->callEventHandler(event, push_object_count_args, &head);
        } else if (event >= Luau::LSLEvent::LandCollisionStart &&
                   event <= Luau::LSLEvent::LandCollisionEnd) {
            // The three land events (Q272): the handler reads the ground
            // position the pin posts with them.
            result = script->callEventHandler(event, push_object_pos_args, &head);
        } else if (event == Luau::LSLEvent::LinkMessage) {
            result = script->callEventHandler(event, push_link_message_args, &head);
        } else if (event == Luau::LSLEvent::Control) {
            // The viewer's control event: the agent's key and the two flag
            // words the head carries (Q475), in the order the handler
            // declares them.
            result = script->callEventHandler(event, push_control_args, &head);
        } else if (event == Luau::LSLEvent::ObjectRez) {
            // The rezzed object's key (Q450c): the one argument the head
            // carries, posted by the region to every script of the prim the
            // rez named, as the pin's `PostObjectRez` posts it to the calling
            // prim's lane (`LSLSystemAPI.cs` 6418-6423 at Pin10).
            result = script->callEventHandler(event, push_object_rez_args, &head);
        } else if (event == Luau::LSLEvent::Dataserver) {
            if (head_dataserver) {
                // The fetch answer the region's notecard fan-out posted
                // (Q375): the head the drive was handed, its query key and
                // the answer's text read from the posted queue's payload,
                // which stays for the call's duration as the listen and
                // remote_data payloads do. The host pops the head on the
                // reported outcome, as it does every kind.
                result = script->callEventHandler(event, push_dataserver_args, &head);
            } else {
                // The lane's dataserver event: the query key and the data
                // the call's body posted (the pin's PostDataserverEvent
                // shape). The event is consumed here, as the pin's scheduler
                // pops it off the delivery queue when it dispatches: the push
                // closure reads the queue's front during the call, so the
                // entry is erased after.
                result = script->callEventHandler(event, push_lane_event, &session.record);
                session.record.lane_event_pop_front();
            }
        } else if (event != Luau::LSLEvent::None) {
            result = script->callEventHandler(event, nullptr);
        } else {
            result = script->resumeEventHandler();
        }
        // Q245 (P4.11): llResetScript ran. The pin's ResetNow executes
        // inside the call and destroys the handler with its event — its
        // completion never fires and the statements after the call never
        // run; the binding's force-yield stopped execution at the next
        // safepoint the same way a sleep's does. The engine half of the
        // reset runs here: Script::reset() drops the live instance and
        // reloads the image's default state — fresh globals, the default
        // state's state_entry pending, the sleep and the memory limit back
        // at their defaults — which its contract allows once the call
        // returned (it asserts no execution in flight). The scheduler half
        // — the queue clear with its drops, the throttle, the sleep heap —
        // runs on the host from this report.
        if (session.record.reset_requested) {
            session.record.reset_requested = false;
            if (!script->reset()) {
                write_cstr(err, err_cap, "the reset could not reload the default state");
                return 1;
            }
            // The reset takes the session's pending state with it, as
            // ResetNow's DropPendingEventsLocked and the fresh queue do.
            session.changed_owed = false;
            session.record.url_events.clear();
            session.posted_owed = false;
            session.posted_event = Luau::LSLEvent::None;
            session.last_event = Luau::LSLEvent::None;
            session.record.state_changed = 0;
            session.record.state_exit_dropped = 0;
            // OnScriptReset releases the script's listens
            // (LSLSystemAPI.cs 691-697, 807-811): the count starts again
            // with the fresh state's own registrations, and so does the
            // handle numbering — the manager dropped the item's whole
            // dictionary, so its next Add numbers from 1 again
            // (PhloxListenManager.cs 272-276, 371-373).
            session.record.active_listens = 0;
            session.record.listen_handles = 0;
            session.record.reset = true;
            // The reset reloaded the default state, which zeroes the sleep
            // (Script.cpp loadDefaultState): no host sleep stands, and the
            // marker that stood for it does not either (Q630a).
            session.record.host_sleep = false;
            out.sleep = 0.0f;
            out.finished = false;
            out.more = true;
            return 0;
        }
        if (result.status == HandlerRunStatus::Fault) {
            // The region start reports the fault the way the default
            // script's run does: a runtime fault's Lua message — the pin's
            // `e.Message`, the kill shout's payload (PhloxExecutionScheduler.cs
            // 3475-3476) — is the first line of the engine's extended fault
            // string, while the short string stays the generic "runtime
            // error" for those (Script.cpp 515-527). A marked fault (the
            // ModPow kill, Q336) keeps its message in the short string.
            const std::string &short_text = script->getFaultString();
            const std::string *text = &short_text;
            std::string message;
            if (runtime_fault_message(script, &message)) {
                text = &message;
            }
            const char *fault = text->c_str();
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
            // events were posted to, so the posted changed is gone with it
            // and so is the rez's posted on_rez (Q450b — the pin posts both
            // into that queue, `PhloxExecutionScheduler.cs` 542-549), the
            // URL posts waiting on it go with it (StateChangePrep
            // clears the pending queue, PhloxExecutionScheduler.cs), and so
            // is a posted event of the region (P4.10). The scheduler
            // clears the window's held events on the same signal
            // (`StateChangePrep`).
            session.changed_owed = false;
            session.on_rez_owed = false;
            session.record.url_events.clear();
            session.posted_owed = false;
            session.posted_event = Luau::LSLEvent::None;
            // The change releases the script's listens: Op_StateChg runs the
            // API's OnStateChange at the `state` statement, and the statement
            // ends the handler — nothing it registers survives, and the new
            // state's own state_entry registers anew (Q245). The handle
            // numbering goes back to 1 with them, as the manager's
            // Remove(itemID) and its next Add do (LSLSystemAPI.cs 704,
            // PhloxListenManager.cs 272-276, 371-373).
            session.record.active_listens = 0;
            session.record.listen_handles = 0;
            // The pin posts STATE_EXIT unconditionally and its delivery drops
            // it when the departing state has no handler (FindEventHandler's
            // null, the Completed firing). The engine pends StateExit only
            // when the departing state handles it, so the drop is recorded
            // here and joins the ran list right after the requesting
            // handler's completion, as the pin's completion order runs.
            if ((script->getCurrentEvents() & Luau::LSLEventBit::StateExit) == 0) {
                session.record.state_exit_dropped = 1;
            }
            session.record.state_changed = 1;
        }
        if (result.status == HandlerRunStatus::Ok || result.status == HandlerRunStatus::StateChange) {
            // The document's globals are placed here, after the staged
            // main's initializers have run and before the next handler
            // reads: main resets every declared global to its typed
            // default when the drive resumes it, exactly as the snapshot
            // path's loop knows — run_asset writes the globals after main
            // for the same reason. A resumed event handler keeps its
            // event, so only main's completion — a resume with no event
            // — takes this arm, and the placement is one-shot. The write
            // runs between handlers: main has finished and the next event
            // has not started, so no coroutine is mid-instruction.
            if (session.document_globals_pending && result.status == HandlerRunStatus::Ok &&
                session.last_event == Luau::LSLEvent::None) {
                if (write_globals(*script, session.document_globals, err, err_cap) != 0) {
                    return 1;
                }
                session.document_globals_pending = false;
                session.document_globals = std::vector<ParsedGlobal>();
            }
            if (session.last_event == Luau::LSLEvent::StateEntry) {
                session.ran_state_entry = true;
            } else if (session.last_event == Luau::LSLEvent::Changed) {
                session.ran_changed = true;
                session.changed_owed = false;
            } else if (session.last_event == Luau::LSLEvent::OnRez) {
                // The rez's on_rez ran (Q450b): the post leaves the session
                // exactly as the changed's does, and the instance keeps its
                // start parameter for llGetStartParameter to read (Q508).
                session.ran_on_rez = true;
                session.on_rez_owed = false;
            }
            // The completed event joins this drive's ran list, in order, as
            // the recording's event trace. A resumed handler keeps the event
            // it started, so its completion lands on the drive that finished
            // it (Phlox's completion callback, ProcessEventQueue).
            session.record.ran.push_back(ran_code(session.last_event));
            // The state change's dropped STATE_EXIT joins the trace right
            // after the handler that requested the change completed: the pin
            // runs the completion first, then delivers the posted STATE_EXIT
            // and drops it for want of a handler (Q245). A negative ran code
            // is the drop (ferroan_executor.h's ran-event codes).
            if (session.record.state_exit_dropped != 0) {
                session.record.state_exit_dropped = 0;
                session.record.ran.push_back(-ran_code(Luau::LSLEvent::StateExit));
            }
            // A posted event of the region that ran to completion leaves the
            // session (P4.10); a resumed handler's completion is the event
            // it started, so it clears here too.
            if (session.posted_owed && session.last_event == session.posted_event) {
                session.posted_owed = false;
                session.posted_event = Luau::LSLEvent::None;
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
    // would have parked it, but the cap ended the loop first. A sleep the
    // host glue did not write is the engine's punishment, not the script's
    // park (Q630a): the drive drops it, as the slice-top check does, and
    // answers no sleep.
    if (script->getSleep() > 0.0f && !session.record.host_sleep) {
        script->setSleep(0.0f);
    }
    out.sleep = script->getSleep();
    out.more = script->isHandlerActive() || script->isStateChangePending() ||
               (script->getCurrentEvents() &
                   (Luau::LSLEventBit::StateExit | Luau::LSLEventBit::StateEntry)) != 0 ||
               session.on_rez_owed || (session.changed_owed && session.has_changed) ||
               session.posted_owed || head.kind != FERROAN_HEAD_NONE ||
               !session.record.lane_events.empty() || !session.record.url_events.empty();
    out.finished = !out.more;
    return 0;
}

// Copies a drive's minimum event delay observations out (P4.10). The list
// is the drive's own: one handler start per slice. *start_count arrives as
// the caller's array length — the capacity crosses the boundary the way
// *ran_count does — and leaves as the number of entries written, clamped
// to it and to kRegionStartSlices. A drive completes at most one handler
// start per slice, so the list never passes kRegionStartSlices; the
// caller's cap keeps the write inside the array even if the two constants
// ever diverge.
void fill_region_delay_outs(const RegionSession &session, int *min_delay_ms, int *start_count,
                            int *start_events, int *start_floors, int *state_changed) {
    *min_delay_ms = session.record.min_delay_ms;
    *state_changed = session.record.state_changed;
    const int cap = *start_count;
    *start_count = 0;
    if (start_events == nullptr || start_floors == nullptr || cap <= 0) {
        return;
    }
    size_t limit = session.record.starts.size() < static_cast<size_t>(kRegionStartSlices)
                       ? session.record.starts.size()
                       : static_cast<size_t>(kRegionStartSlices);
    size_t count = static_cast<size_t>(cap) < limit ? static_cast<size_t>(cap) : limit;
    for (size_t i = 0; i < count; i += 1) {
        start_events[i] = session.record.starts[i].first;
        start_floors[i] = session.record.starts[i].second;
    }
    *start_count = static_cast<int>(count);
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

// Copies a drive's ran list into the caller's array, at the array's cap.
// *ran_count arrives as the caller's array length — the capacity crosses the
// boundary the way says_cap and err_cap do — and leaves as the number of
// entries written, clamped to it and to FERROAN_EXECUTOR_RAN_EVENTS. A
// drive completes at most one event per slice, so the list never passes
// FERROAN_EXECUTOR_RAN_EVENTS; the caller's cap keeps the write inside the
// array even if the two constants ever diverge.
void copy_ran(const std::vector<int> &ran, int *ran_count, int *ran_kinds) {
    const int cap = *ran_count;
    *ran_count = 0;
    if (ran_kinds == nullptr || cap <= 0) {
        return;
    }
    size_t limit = ran.size() < FERROAN_EXECUTOR_RAN_EVENTS
                       ? ran.size()
                       : FERROAN_EXECUTOR_RAN_EVENTS;
    size_t count = static_cast<size_t>(cap) < limit ? static_cast<size_t>(cap) : limit;
    for (size_t at = 0; at < count; at += 1) {
        ran_kinds[at] = ran[at];
    }
    *ran_count = static_cast<int>(count);
}

// ── The F1.9 hash family (Q343) ──
//
// Phlox at Pin10 7dbaf74dd6 declares the eight at ILSLSystemAPI.cs 525,
// 796-801, 1008 and 1019 and implements them at LSLSystemAPI.cs 12436-12439
// (osSHA256), 15923-15928 (llMD5String), 15931-15935 (llSHA1String),
// 15937-15941 (iwSHA256String), 15943-15984 (llComputeHash), 15985-15988
// (llSHA256String with a nonce), 15990-16023 (llHMAC), 21408-21419 (llHash)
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
// The pin UTF-8-encodes its .NET string before every digest and every chat
// byte, and a string can carry a lone unpaired unit: the pin's own
// `llGetSubString` (15588-15601, over UTF-16 units) slices one half out of
// a pair, and the engine's pure functions hold that unit as its three-byte
// encoding. Every entry below converts the engine's bytes with
// `strict_utf8_text` first, so a lone half digests as U+FFFD's EF BF BD and
// the shout carries the same, the way the pin's recording holds them
// (fixtures/script-oracle/hash-lone-surrogate.txt). Q590 closes the
// divergence Q343 filed under "cannot be closed here" as "the raw VM bytes
// versus a .NET string's re-encoding (identical for every string the pin
// can hold)": the parenthetical missed the sliced lone half, which both
// sides can hold.
//
// The two divergences that cannot be closed here are recorded in
// docs/found/Q343.md: the two-argument `llSHA256String` being unreachable
// from an LSL compile (builtins.txt 396 declares one argument, and a second
// equal declaration in the compiler's unordered symbol multimap would make
// the lookup order platform-dependent) while remaining reachable from an
// SLua-level script, and the ASCII-only algorithm lowercasing proven
// equivalent to `ToLowerInvariant` below.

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
// 16022) — into the caller's fixed buffer, and the length written back. The
// only caller HMACs a digest, at most SHA-512's 64 bytes, which encode to 88
// characters; a std::string here would be heap-owning at the push the entry
// makes, and the VM can refuse that push through its own longjmp (see
// digest_hex).
size_t base64_into(const uint8_t *data, size_t len, char *out) {
    static const char alphabet[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    size_t n = 0;
    size_t i = 0;
    for (; i + 3 <= len; i += 3) {
        uint32_t v = ((uint32_t)data[i] << 16) | ((uint32_t)data[i + 1] << 8) | (uint32_t)data[i + 2];
        out[n++] = alphabet[(v >> 18) & 63];
        out[n++] = alphabet[(v >> 12) & 63];
        out[n++] = alphabet[(v >> 6) & 63];
        out[n++] = alphabet[v & 63];
    }
    size_t rest = len - i;
    if (rest == 1) {
        uint32_t v = (uint32_t)data[i] << 16;
        out[n++] = alphabet[(v >> 18) & 63];
        out[n++] = alphabet[(v >> 12) & 63];
        out[n++] = '=';
        out[n++] = '=';
    } else if (rest == 2) {
        uint32_t v = ((uint32_t)data[i] << 16) | ((uint32_t)data[i + 1] << 8);
        out[n++] = alphabet[(v >> 18) & 63];
        out[n++] = alphabet[(v >> 12) & 63];
        out[n++] = alphabet[(v >> 6) & 63];
        out[n++] = '=';
    }
    return n;
}

// The UTF-16 code units `llHash` walks: the units a .NET string holds for
// these bytes, surrogate pairs for the supplementary ones, and the engine's
// own three-byte encoding of a lone unpaired unit (ED [A0-BF] [80-BF], what
// functions/strings.rs `bytes` writes and `surrogate_at` reads) as the one
// unit the pin's string holds for it (Q590). Invalid runs take one U+FFFD
// per maximal subpart, the rule .NET's UTF-8 decoder replaces with; the
// digests never see invalid bytes from the pin, which cannot hold them, but
// a VM string can, and this is the closest rule to it (found file).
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
            // The engine's own three-byte encoding of a lone unpaired unit
            // (ED [A0-BF] [80-BF], what functions/strings.rs `bytes` writes
            // and `surrogate_at` reads): the pin's .NET string holds that
            // one char, and llHash walks it as one unit (21408-21419), so
            // the walk takes the triple as the unit here (Q590). The
            // remaining 0xED forms stay invalid: .NET's decoder rejects
            // them, and the maximal-subpart rule below replaces each with
            // U+FFFD.
            if (b == 0xed && b1 >= 0xa0 && b1 <= 0xbf && pos + 2 < len) {
                uint8_t b2 = data[pos + 2];
                if ((b2 & 0xc0) == 0x80) {
                    pos += 3;
                    unit = static_cast<uint16_t>(
                        0xd000u | ((static_cast<uint32_t>(b1 & 0x3f)) << 6) | (b2 & 0x3f));
                    return true;
                }
            }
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

// The shout's channel is the `kDebugChannel` the routing section above defines
// from SlConst.cs 77, where Phlox's ShoutError speaks; this row and Q418 each
// added that constant at their own point of the file and one definition stands.

// The pin's MaxChatBytes (LSLSystemAPI.cs 1563): the one chat bound the
// shout text takes, and the clip the shout's own native copies respect
// below, so no full copy of a script-controlled string is ever made before
// the cap is applied.
constexpr size_t kChatBytesMax = 1024;

// LSLSystemAPI.cs 1563 and 1573-1582: CapChatBytes cuts to MaxChatBytes =
// 1024 UTF-8 bytes; a multibyte character the cut would split is dropped
// whole. The C# runs on a .NET string (a character-count fast path, then
// the encoded length); the bytes here are already the encoding for every
// string the pin can hold, so the length check subsumes the fast path and
// the cut walk reads the same bytes at the same indices.
std::string cap_chat_bytes(const std::string &text) {
    const size_t max = kChatBytesMax;
    if (text.size() <= max) {
        return text;
    }
    size_t cut = max;
    while (cut > 0 && (static_cast<unsigned char>(text[cut]) & 0xC0) == 0x80) {
        cut--;
    }
    return text.substr(0, cut);
}

// YEngineError's cut (LSLSystemAPI.cs 15215): the pin's Error text is
// "command: message" cut to 1023 characters — .NET's `string.Length` counts
// UTF-16 code units and `Substring(0, 1023)` cuts there, so the count walks
// the same units `Utf16Walk` counts (supplementary characters as their
// pair, invalid runs as the decoder's replacements — the same closest rule
// the llHash digests take). A cut inside a surrogate pair leaves the .NET
// string the pair's high half alone, and the wire's UTF-8 encoder writes
// U+FFFD for an unpaired surrogate (the bytes `strict_utf8_text` uses):
// those three bytes stand in for the half, and the text ends there. A text
// of 1023 units or fewer passes whole, as the pin's `> 1023` condition
// does. The bytes before the cut stay as the script wrote them — the sink
// carries the text the way every other chat text rides.
std::string cap_yengine_error(const std::string &text) {
    Utf16Walk walk{reinterpret_cast<const uint8_t *>(text.data()), text.size()};
    uint16_t unit = 0;
    size_t units = 0;
    size_t start = 0;
    size_t prev_start = 0;
    uint16_t prev_unit = 0;
    while (walk.next(unit)) {
        units++;
        if (units == 1023) {
            prev_start = start;
            prev_unit = unit;
        }
        if (units == 1024) {
            if (prev_unit >= 0xd800 && prev_unit <= 0xdbff) {
                // Unit 1023 is a high half: the cut leaves it unpaired and
                // the encoder writes U+FFFD for it.
                std::string out(text, 0, prev_start);
                out.append("\xef\xbf\xbd", 3);
                return out;
            }
            // The kept units end where unit 1024's bytes begin — a low half
            // kept whole with its high, or an ordinary unit kept to its end.
            return std::string(text, 0, start);
        }
        start = walk.pos;
    }
    return text;
}

// The chat path both error shouts ride: the record's sink takes the finished
// text. The default-script run captures it as its first say when it comes
// first; a region session appends it to the drive's outbox under the same
// guards and caps llSay's own run there; a quanta session and a
// context-less host drop it. The script keeps running either way.
void speak_debug_channel(HostRecord *record, const std::string &text) {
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

// The pin's ShoutError (LSLSystemAPI.cs 658-662) through this environment's
// chat path: "Script error: " plus the detail, capped as `cap_chat_bytes`
// above, spoken on DEBUG_CHANNEL as Say chat. The script keeps running
// either way — the pin sleeps nothing and kills nothing here.
void host_shout(lua_State *L, const std::string &detail) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return;
    }
    auto *record = static_cast<HostRecord *>(script->getHostContext());
    if (record == nullptr) {
        return;
    }
    // The pin shouts its .NET string's chat encoding: ShoutError's
    // CapChatBytes UTF-8-encodes the detail (1573-1582), so a lone half it
    // carries leaves as U+FFFD's EF BF BD here too, the way the say and
    // print records do (Q590). The conversion is length-preserving, so the
    // cap cuts the same bytes at the same place.
    speak_debug_channel(
        record, cap_chat_bytes("Script error: " + strict_utf8_text(detail.data(), detail.size())));
}

// The pin's llSay (LSLSystemAPI.cs 1539-1545) through this environment's
// chat path, for the trampoline-spoken say a frame answer decides: the text
// is capped as CapChatBytes caps it (1024 UTF-8 bytes, a split multibyte
// character dropped whole — the same cut `host_shout` runs), converted the
// way the say and print records convert it (Q590), and spoken on the channel
// the caller names. The sinks take it exactly as `speak_debug_channel` takes
// a shout: a default-script run captures it as its one say, a region session
// appends it to the drive's outbox in order under llSay's own guards and
// caps, a context-less run drops it. The script keeps running either way, as
// the pin's does — the pin's ChatSleep after the say is the trampoline's
// sleep write, not this helper's.
void host_say(lua_State *L, int32_t channel, const std::string &text) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return;
    }
    auto *record = static_cast<HostRecord *>(script->getHostContext());
    if (record == nullptr) {
        return;
    }
    std::string capped = cap_chat_bytes(strict_utf8_text(text.data(), text.size()));
    switch (record->chat_sink) {
    case ChatSink::FirstSay: {
        auto *say = static_cast<SayRecord *>(record);
        // The guards ll_say runs: one say per run, none after a bad one,
        // none off the owning thread.
        if (say->have || say->bad) {
            return;
        }
        if (std::this_thread::get_id() != say->owner) {
            say->off_thread = true;
            say->bad = true;
            return;
        }
        say->channel = channel;
        say->message = capped;
        say->have = true;
        return;
    }
    case ChatSink::Outbox: {
        auto *start = static_cast<StartRecord *>(record);
        // The guards and caps ll_start_say runs, the say counting as the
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
        if (start->bytes + capped.size() > FERROAN_EXECUTOR_START_SAY_BYTES) {
            start->truncated = true;
            start->trunc_bytes = true;
            start->trunc_observed = start->bytes + capped.size();
            return;
        }
        size_t at = start->packed.size();
        start->packed.resize(at + 8 + capped.size());
        put_i32(start->packed.data() + at, channel);
        put_u32(start->packed.data() + at + 4, static_cast<uint32_t>(capped.size()));
        memcpy(start->packed.data() + at + 8, capped.data(), capped.size());
        start->count += 1;
        start->bytes += capped.size();
        return;
    }
    case ChatSink::None:
        break;
    }
}

// The pin's YEngineError (LSLSystemAPI.cs 15212-15219) through the same
// path: "command: message" with no "Script error: " prefix, cut to 1023
// UTF-16 code units (`cap_yengine_error`), spoken on DEBUG_CHANNEL. The one
// caller is llSendRemoteData's outbound pre-check, which shouts the
// filter's refusal before the module runs (15199); the script keeps running
// either way, as the pin's does.
void host_yengine_error(lua_State *L, const std::string &text) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return;
    }
    auto *record = static_cast<HostRecord *>(script->getHostContext());
    if (record == nullptr) {
        return;
    }
    speak_debug_channel(record, cap_yengine_error(text));
}

// ── The region start's permission grant (P4.13d, Q250) ────────────────────
//
// The three calls a region session answers from the grant the pin's reader
// leaves on the item, from Source/Phlox.ScriptEngine/LSLSystemAPI.cs and
// Source/OpenSim.Region.ScriptEngine.Shared/Api/LSL_Api.cs at Pin10
// 7dbaf74dd6: llGetPermissionsKey reads `PermsGranter` as a key (LSLSystemAPI.cs
// 3406-3411; LSL_Api.cs 4880-4884), llGetPermissions reads `PermsMask`
// (3413-3419; LSL_Api.cs 4886-4895 — the pin's AutomaticLinkPermission term
// is the region's linked-prim state, and the session reads the mask the
// grant carries, as the P4.12 session does), and llTakeControls checks the
// mask first (3420-3442). The P4.12 permission session further down carries
// the grant flow P4.19h's recording runs; this is the read half the restored
// scripts run, and the empty-mask denial P4.13d names — the call P4.12
// defined, refused with the pin's text on DEBUG_CHANNEL (ShoutError
// 658-662) exactly as P4.19l's recording carries it.

// The region record's guard, as the start say runs it: the script, its
// record, a record not already bad, and the owning thread. A read is not
// stopped by the say outbox's caps, so `truncated` is not in the guard.
StartRecord *start_perms_record(lua_State *L) {
    Script *script = Script::fromLuaState(L);
    if (script == nullptr) {
        return nullptr;
    }
    auto *record = static_cast<StartRecord *>(script->getHostContext());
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

// llGetPermissions (LSLSystemAPI.cs 3413-3419; LSL_Api.cs 4886-4895): the
// item's PermsMask, the integer the memory functions push.
int ll_start_get_permissions(lua_State *L) {
    StartRecord *record = start_perms_record(L);
    if (record == nullptr) {
        return 0;
    }
    luaSL_pushnativeinteger(L, record->perms_mask);
    return 1;
}

// llGetPermissionsKey (LSLSystemAPI.cs 3406-3411; LSL_Api.cs 4880-4884):
// the item's PermsGranter as the engine's key. builtins.txt 182 declares
// `key llGetPermissionsKey()`, and the push parses the canonical text into
// the compact key form the engine interns, so a `(string)` cast renders the
// canonical text the recording carries and a key comparison compares the
// interned key (llsl.cpp `push_uuid_common` 1142-1188, the reading Q247's
// key gate rides). The zero key renders back to its own 36 characters, the
// text the empty and zerogranter sections say.
int ll_start_get_permissions_key(lua_State *L) {
    StartRecord *record = start_perms_record(L);
    if (record == nullptr) {
        return 0;
    }
    luaSL_pushuuidlstring(L, record->perms_granter.data(), record->perms_granter.size());
    return 1;
}

// llTakeControls (LSLSystemAPI.cs 3420-3442): the mask check first. With
// the take-controls bit missing the pin refuses and shouts its text on
// DEBUG_CHANNEL, and writes nothing. With the bit set the pin proceeds into
// the scene's half — the granter's presence and child-agent check (3430-
// 3431), the controls registration and the parcel check (3434-3441) — which
// is the region wiring's: the session holds no presence and registers no
// controls, and the pin's own answer when the granter is not in the scene
// is the same silence. The arguments are validated as the P4.12 session
// validates them, a call whose argument is not an integer marking the
// record bad.
int ll_start_take_controls(lua_State *L) {
    StartRecord *record = start_perms_record(L);
    if (record == nullptr) {
        return 0;
    }
    int ok_one = 0;
    int ok_two = 0;
    int ok_three = 0;
    lua_tointegerx(L, 1, &ok_one);
    lua_tointegerx(L, 2, &ok_two);
    lua_tointegerx(L, 3, &ok_three);
    if (ok_one == 0 || ok_two == 0 || ok_three == 0) {
        record->bad = true;
        return 0;
    }
    if ((record->perms_mask & kTakeControlsBit) == 0) {
        host_shout(L, "llTakeControls: PERMISSION_TAKE_CONTROLS not granted.");
    }
    return 0;
}

// The three on both tables, as the start say and the P4.12 session's
// registration do.
void register_start_perms(lua_State *L, const char *table) {
    lua_getglobal(L, table);
    if (lua_istable(L, -1)) {
        lua_pushcfunction(L, ll_start_get_permissions, "GetPermissions");
        lua_rawsetfield(L, -2, "GetPermissions");
        lua_pushcfunction(L, ll_start_get_permissions_key, "GetPermissionsKey");
        lua_rawsetfield(L, -2, "GetPermissionsKey");
        lua_pushcfunction(L, ll_start_take_controls, "TakeControls");
        lua_rawsetfield(L, -2, "TakeControls");
    }
    lua_pop(L, 1);
}

// Whether the algorithm argument `text` (len bytes) is `name` under the
// pin's matching, `(algorithm ?? "").ToLowerInvariant()` against the six
// names (LSLSystemAPI.cs 15949 and 16000), folded to ASCII lowercase on
// both sides — compared without materialising either copy. The review's fix
// asks for it: a lowercased std::string alive across the entry's push is
// skipped by the VM's longjmp when the script is at its memory limit, and
// the copy leaks (digest_hex's comment). The shout still carries the
// algorithm as written, the way the pin's concatenation does.
//
// ASCII-only folding answers the same names as the invariant one on every
// input: a sweep of every code point on the pin's runtime (.NET 10) found
// exactly one whose ToLowerInvariant result is pure ASCII, U+212A (KELVIN
// SIGN) to "k", and 'k' is in none of md5, sha1, sha256, sha384, sha512 or
// md5_sha1. The candidates a review raised are fixed points there: U+0130
// keeps its own case — the "i" plus a combining dot is SpecialCasing, which
// the invariant table does not apply — and U+2145 (DOUBLE-STRUCK ITALIC
// CAPITAL D) has no simple lowercase mapping in the Unicode data either, so
// a name carrying it never matches and the pin shouts the
// unsupported-algorithm line, which fixtures/script-oracle/hash.txt records
// (compute_struck_d). A name carrying a NUL keeps a length the six names
// never have, so it too matches nothing, as the pin's string equality does.
bool algo_is(const char *text, size_t len, const char *name) {
    size_t n = 0;
    while (name[n] != '\0') {
        ++n;
    }
    if (len != n) {
        return false;
    }
    for (size_t i = 0; i < n; ++i) {
        char c = text[i];
        if (c >= 'A' && c <= 'Z') {
            c = static_cast<char>(c - 'A' + 'a');
        }
        if (c != name[i]) {
            return false;
        }
    }
    return true;
}

// `src + ":" + nonce.ToString()` — the input both nonce forms hash
// (LSLSystemAPI.cs 15925 and 15988). std::to_string writes the decimal
// `int.ToString()` writes for every int32, the '-' included. The pin
// assembles the .NET string and UTF-8-encodes it (15925 and 15927), so a lone
// unpaired unit `src` carries leaves as U+FFFD's EF BF BD here too (Q590):
// the conversion is the say path's, length-preserving, and the appended
// ':' and decimal are ASCII it never touches.
std::string with_nonce(const char *src, size_t src_len, int32_t nonce) {
    std::string input = strict_utf8_text(src, src_len);
    input += ':';
    input += std::to_string(nonce);
    return input;
}

// The digest computation the string entries share, into the caller's fixed
// buffer: the longest hex is SHA-512's 128 characters, and hex_lower writes
// the NUL after them. The computation is kept apart from the push on
// purpose. The VM refuses a push past the script's memory limit through its
// own longjmp — `findstring` (lstring.cpp) refuses a script at its limit
// with LUA_ERRMEM even for a string the interning table already holds, the
// refusal pure_invoke guards against — and a longjmp past a frame never
// runs the destructors of the std::strings that frame holds: the copy
// leaks, which C++ also calls undefined. Every entry therefore ends its
// string scopes before it pushes, and the hex travels on stack buffers.
size_t digest_hex(Digest algo, const char *data, size_t len, char *hex) {
    uint8_t out[64];
    digest(algo, reinterpret_cast<const uint8_t *>(data), len, out);
    size_t bytes = digest_bytes(algo);
    hex_lower(out, bytes, hex);
    return 2 * bytes;
}

// The refused-push leak, made observable. A std::string alive at a push the
// VM refuses is skipped by the VM's longjmp and its copy leaks; the entries
// end every string scope before they push, and each such scope carries this
// guard. A guard a longjmp skips leaves the count above its baseline, which
// the refused-push test in executor.rs reads, the way the pure family's
// block count reads. The guard itself holds no heap. The counter is
// process-global: the test compares it over many refused pushes, where one
// skipped guard per push outweighs any transient scope of another test's
// script.
std::atomic<uint64_t> g_hash_string_scopes{0};

class HashStringScope {
public:
    HashStringScope() { g_hash_string_scopes.fetch_add(1, std::memory_order_relaxed); }
    HashStringScope(const HashStringScope &) = delete;
    HashStringScope &operator=(const HashStringScope &) = delete;
    ~HashStringScope() { g_hash_string_scopes.fetch_sub(1, std::memory_order_relaxed); }
};

extern "C" uint64_t ferroan_hash_scopes_in_flight(void) {
    return g_hash_string_scopes.load(std::memory_order_relaxed);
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
    char hex[2 * 64 + 1];
    size_t hex_len = 0;
    {
        // The nonce copy ends its scope before the push: a script at its
        // memory limit gets the push refused through the VM's longjmp, and
        // the copy must not be alive to be skipped and leak (the review's
        // finding; HashStringScope makes the property observable).
        HashStringScope scope;
        std::string input = with_nonce(src, src_len, nonce);
        hex_len = digest_hex(Digest::Md5, input.data(), input.size(), hex);
    }
    lua_pushlstring(L, hex, hex_len);
    return 1;
}

int ll_sha1_string(lua_State *L) {
    // LSLSystemAPI.cs 15931-15935: SHA-1 of the UTF-8 of `src ?? ""`. The
    // pin's encoder leaves a lone unpaired unit as U+FFFD, so the entry
    // digests the converted bytes (Q590).
    size_t src_len = 0;
    const char *src = luaL_checklstring(L, 1, &src_len);
    char hex[2 * 64 + 1];
    size_t hex_len = 0;
    {
        // The conversion copy ends its scope before the push, as
        // ll_md5_string's nonce copy does: a script at its memory limit
        // gets the push refused through the VM's longjmp, and the copy
        // must not be alive to be skipped and leak.
        HashStringScope scope;
        std::string input = strict_utf8_text(src, src_len);
        hex_len = digest_hex(Digest::Sha1, input.data(), input.size(), hex);
    }
    lua_pushlstring(L, hex, hex_len);
    return 1;
}

int ll_sha256_string(lua_State *L) {
    // LSLSystemAPI.cs 21560-21564 (one argument: SHA-256 of the UTF-8 of
    // `src ?? ""`, lowercase hex) and 15985-15988 (two: the same over
    // `src + ":" + nonce`, which is what llComputeHash(..., "sha256")
    // writes). builtins.txt 396 declares only the one-argument form, so the
    // two-argument call reaches this entry only from an SLua-level script;
    // the count dispatch covers both. iwSHA256String (15937-15941) is the
    // one-argument hex as well, and since Q418's patched compiler imports
    // every `iw*` call from `iw` under its full name it reaches this entry
    // through the `iw` table's `iwSHA256String` (register_hash_iw below)
    // rather than through ll.SHA256String.
    size_t src_len = 0;
    const char *src = luaL_checklstring(L, 1, &src_len);
    char hex[2 * 64 + 1];
    size_t hex_len = 0;
    if (lua_gettop(L) >= 2) {
        int32_t nonce = static_cast<int32_t>(luaL_checkinteger(L, 2));
        {
            // The nonce copy ends its scope before the push, as ll_md5_string's.
            HashStringScope scope;
            std::string input = with_nonce(src, src_len, nonce);
            hex_len = digest_hex(Digest::Sha256, input.data(), input.size(), hex);
        }
    } else {
        {
            // The converted copy ends its scope before the push, as the
            // nonce branch's does (Q590): the pin UTF-8-encodes the .NET
            // string, leaving a lone half as U+FFFD's EF BF BD.
            HashStringScope scope;
            std::string input = strict_utf8_text(src, src_len);
            hex_len = digest_hex(Digest::Sha256, input.data(), input.size(), hex);
        }
    }
    lua_pushlstring(L, hex, hex_len);
    return 1;
}

// The held osSHA256 body (Q343, review round of 9 December). LSLSystemAPI.cs
// 12436-12439: osSHA256, the ungated one-argument hex — the same value
// llSHA256String(src) writes. It is still not installed, and the reason moved:
// the manager's standing order of 8 December held the os* halves of mixed rows
// until the Q418 compiler patch merged, and that patch has merged — its
// builtins declare `osSHA256` (slua-patch/ossl-builtins.txt 134) and the
// routing's placeholder answers the call until a row binds the name. What the
// hold now rests on is D10, which puts the OSSL surface on `ossl`, and Q418's
// own rule that a function's threat level and Allow_ lines belong to that
// function's row; the pin calls this one ungated (LSLSystemAPI.cs 12435). The
// row that registers this body under `ossl.osSHA256` replays the recording's
// pending `os_sha256_abc` case against the same bytes (docs/found/Q343.md).
// Unused until then, so the attribute keeps every host's build warning-free.
[[maybe_unused]] int ll_sha256_plain(lua_State *L) {
    size_t src_len = 0;
    const char *src = luaL_checklstring(L, 1, &src_len);
    char hex[2 * 64 + 1];
    size_t hex_len = 0;
    {
        // The converted copy, scoped and guarded as the installed entries'
        // are (Q590): the body answers the pin's UTF-8 encoding (12439)
        // from the day the OSSL row binds it.
        HashStringScope scope;
        std::string input = strict_utf8_text(src, src_len);
        hex_len = digest_hex(Digest::Sha256, input.data(), input.size(), hex);
    }
    lua_pushlstring(L, hex, hex_len);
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
    // The name comparison materialises no copy (algo_is): the shout's
    // temporary is destroyed at its own statement's end, so nothing
    // heap-owning is alive at either push below.
    Digest algo_digest = Digest::Md5;
    bool md5_sha1 = false;
    if (algo_is(algo, algo_len, "md5")) {
        algo_digest = Digest::Md5;
    } else if (algo_is(algo, algo_len, "sha1")) {
        algo_digest = Digest::Sha1;
    } else if (algo_is(algo, algo_len, "sha256")) {
        algo_digest = Digest::Sha256;
    } else if (algo_is(algo, algo_len, "sha384")) {
        algo_digest = Digest::Sha384;
    } else if (algo_is(algo, algo_len, "sha512")) {
        algo_digest = Digest::Sha512;
    } else if (algo_is(algo, algo_len, "md5_sha1")) {
        md5_sha1 = true;
    } else {
        // The algorithm name is a script string the VM heap accounts, but
        // the shout text is native and the cap truncates it to 1024 bytes
        // anyway: the copy is clipped to the cap before it is made. Every
        // byte the truncated shout can carry sits below the clip point
        // (the prefix is tens of bytes and the clip is the cap), so the cut
        // cases and every shorter name answer exactly what the unclipped
        // text would — the recording's two over-long algorithm cases pin
        // that — and no full copy of an unbounded name is ever made.
        const size_t clip = algo_len < kChatBytesMax ? algo_len : kChatBytesMax;
        host_shout(L, "llComputeHash: unsupported algorithm '" + std::string(algo, clip) + "'");
        lua_pushlstring(L, "", 0);
        return 1;
    }
    char hex[2 * 64 + 1];
    size_t hex_len = 0;
    {
        // The pin UTF-8-encodes the .NET string before either digest step
        // (15946, 15970-15978), so the conversion runs once over the input
        // and the copy ends its scope before the push, as the nonce
        // entries' do (Q590). The md5_sha1 second step hashes the
        // 32-character lowercase hex the first step wrote — ASCII the
        // conversion never touches — and takes it directly.
        HashStringScope scope;
        std::string input = strict_utf8_text(src, src_len);
        if (md5_sha1) {
            uint8_t md5[16];
            digest(Digest::Md5, reinterpret_cast<const uint8_t *>(input.data()), input.size(), md5);
            char md5_hex[33];
            hex_lower(md5, 16, md5_hex);
            hex_len = digest_hex(Digest::Sha1, md5_hex, 32, hex);
        } else {
            hex_len = digest_hex(algo_digest, input.data(), input.size(), hex);
        }
    }
    lua_pushlstring(L, hex, hex_len);
    return 1;
}

int ll_hmac(lua_State *L) {
    // LSLSystemAPI.cs 15990-16023: RFC 2104 HMAC over the UTF-8 of the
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
    // As ll_compute_hash's: the comparison copies nothing, the shout's
    // temporary dies at its statement's end, and the base64 lands on a
    // stack buffer — at most SHA-512's 64 bytes' 88 characters — so nothing
    // heap-owning is alive at either push.
    Digest algo_digest;
    if (algo_is(algo, algo_len, "md5")) {
        algo_digest = Digest::Md5;
    } else if (algo_is(algo, algo_len, "sha1")) {
        algo_digest = Digest::Sha1;
    } else if (algo_is(algo, algo_len, "sha256")) {
        algo_digest = Digest::Sha256;
    } else if (algo_is(algo, algo_len, "sha384")) {
        algo_digest = Digest::Sha384;
    } else if (algo_is(algo, algo_len, "sha512")) {
        algo_digest = Digest::Sha512;
    } else {
        // As in llComputeHash: the name is clipped to the chat cap before
        // the native copy, so no unbounded copy precedes the truncation.
        const size_t clip = algo_len < kChatBytesMax ? algo_len : kChatBytesMax;
        host_shout(L, "llHMAC: unsupported algorithm '" + std::string(algo, clip) + "'");
        lua_pushlstring(L, "", 0);
        return 1;
    }
    uint8_t out[64];
    {
        // The pin UTF-8-encodes the message and the key before the RFC
        // 2104 construction (15993-15994), so each conversion copy ends
        // its scope before the base64 push below, as the nonce entries'
        // do (Q590).
        HashStringScope scope;
        std::string msg_in = strict_utf8_text(msg, msg_len);
        std::string key_in = strict_utf8_text(key, key_len);
        hmac(algo_digest, reinterpret_cast<const uint8_t *>(key_in.data()), key_in.size(),
             reinterpret_cast<const uint8_t *>(msg_in.data()), msg_in.size(), out);
    }
    char b64[88];
    size_t b64_len = base64_into(out, digest_bytes(algo_digest), b64);
    lua_pushlstring(L, b64, b64_len);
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
        lua_pushcfunction(L, ll_compute_hash, "ComputeHash");
        lua_rawsetfield(L, -2, "ComputeHash");
        lua_pushcfunction(L, ll_hmac, "HMAC");
        lua_rawsetfield(L, -2, "HMAC");
        lua_pushcfunction(L, ll_hash, "Hash");
        lua_rawsetfield(L, -2, "Hash");
    }
    lua_pop(L, 1);
}

// The family's one `iw*` name, bound where the patched compiler imports it
// from (Q418, D167). The LSL compiler strips the first two characters of an
// `ll*` name and imports the rest from the `ll` table, but the patched
// compiler imports every `iw*` call from `iw` under its full name, so
// `iwSHA256String` is an entry of the `iw` table and not of `ll`. The pin
// answers it with the one-argument hex of SHA-256 over the UTF-8 source
// (LSLSystemAPI.cs 15937-15941), the value `llSHA256String(src)` writes
// (21560-21564), so the entry is this family's own `ll_sha256_string`. The
// name used to be a declaration in the shim's appended builtins text, which
// the strip-two-characters rule resolved to `ll.SHA256String`; the patched
// text declares it itself (slua-patch/ossl-builtins.txt 19) and a second
// declaration would be a second form of the same name for the overload rule.
// `register_ossl` gives every declared name its placeholder unless a row has
// bound it, so this entry goes in before that call at all three sites.
void register_hash_iw(lua_State *L) {
    lua_getglobal(L, "iw");
    if (!lua_istable(L, -1)) {
        lua_pop(L, 1);
        lua_newtable(L);
    }
    // The table stays on the stack while the entries go in; `lua_setglobal`
    // pops it last, so both paths leave the stack where they found it.
    pure_set(L, "iwSHA256String", ll_sha256_string);
    lua_setglobal(L, "iw");
}

// The F1.9 family installs into both builtin tables and the `iw` table from
// this one setup (Q336's pattern), at the same three sites: the default-script
// run, the region start and the quanta sessions. The `ll` names are the LSL
// names minus their first two characters (LSLCompiler.cpp 2066-2071):
// MD5String, SHA1String, SHA256String, ComputeHash, HMAC and Hash. The
// seventh entry, SHA256 (osSHA256), is still held out; its body stays above,
// unused, for the row that binds it under `ossl.osSHA256` (docs/found/Q343.md).
void populate_hashes(IEnvironment &, lua_State *L) {
    register_hashes(L, "ll");
    register_hashes(L, "llcompat");
    register_hash_iw(L);
}

extern "C" FerroanRegion *ferroan_executor_region_open(const uint8_t *source, size_t len, int32_t change,
                                                       int32_t start_parameter, int post_on_rez,
                                                       int run, float sim_fps, float time_dilation,
                                                       uint8_t *says, size_t says_cap, size_t *says_len,
                                                       int *truncated, int *trunc_says, int *trunc_bytes,
                                                       size_t *trunc_observed, int *queued_state_entry,
                                                       int *queued_changed, int *queued_on_rez,
                                                       int *ran_state_entry, int *ran_changed,
                                                       int *ran_on_rez, float *sleep, int *finished,
                                                       int *killed, int *min_delay_ms,
                                                       int *start_count, int *start_events,
                                                       int *start_floors, int *state_changed,
                                                       int *timer_requested,
                                                       double *timer_seconds, int *ran_count,
                                                       int *ran_kinds, int *compile_refused,
                                                       int *lane_parked, int *reset,
                                                       int *timer_carried, int *listens,
                                                       char *err, size_t err_cap,
                                                       const FerroanUrlBridge *bridge,
                                                       uint64_t *url_dropped) {
    if (says_len == nullptr || truncated == nullptr || trunc_says == nullptr || trunc_bytes == nullptr ||
        trunc_observed == nullptr || queued_state_entry == nullptr || queued_changed == nullptr ||
        queued_on_rez == nullptr || ran_state_entry == nullptr || ran_changed == nullptr ||
        ran_on_rez == nullptr || sleep == nullptr || finished == nullptr ||
        killed == nullptr || min_delay_ms == nullptr || start_count == nullptr ||
        start_events == nullptr || start_floors == nullptr || state_changed == nullptr ||
        timer_requested == nullptr || timer_seconds == nullptr ||
        ran_count == nullptr || ran_kinds == nullptr || compile_refused == nullptr ||
        lane_parked == nullptr || reset == nullptr || timer_carried == nullptr ||
        listens == nullptr ||
        url_dropped == nullptr) {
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
    *queued_on_rez = 0;
    *ran_state_entry = 0;
    *ran_changed = 0;
    *ran_on_rez = 0;
    *sleep = 0.0f;
    *finished = 0;
    *killed = 0;
    *min_delay_ms = 0;
    *state_changed = 0;
    *timer_requested = 0;
    *timer_seconds = 0.0;
    *url_dropped = 0;
    *reset = 0;
    *timer_carried = 0;
    *listens = 0;
    // *ran_count is not zeroed here: it arrives as the caller's array
    // capacity, and copy_ran writes the count written back over it.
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
    if (post_on_rez != 0 && post_on_rez != 1) {
        write_cstr(err, err_cap, "unknown post-on-rez flag");
        return nullptr;
    }
    if (bridge != nullptr &&
        (bridge->user == nullptr || bridge->request == nullptr || bridge->free_urls == nullptr ||
         bridge->release == nullptr)) {
        // A bridge answers all four calls or it is the missing module.
        write_cstr(err, err_cap, "url bridge is incomplete");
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
        // A region session routes every say, shouts included, into the
        // drive's outbox in order (LSLSystemAPI.cs 658-662).
        session->record.chat_sink = ChatSink::Outbox;
        session->change = change;
        // The rez's two load facts (Q450b): the start parameter the instance
        // keeps for its whole life — the pin's `ScriptState.StartParameter`
        // (`PhloxExecutionScheduler.cs` 368 at Pin10), which the on_rez post
        // carries (542-549) and `llGetStartParameter` will read (Q508) — and
        // the flag that posted it. A region start passes both as the pin's
        // region start does: no parameter, no post.
        session->record.start_parameter = start_parameter;
        session->post_on_rez = post_on_rez != 0;
        session->on_rez_owed = post_on_rez != 0;
        if (bridge != nullptr) {
            // The struct is copied; `user` and the entries belong to the
            // bridge's owner, which keeps them alive for the session and
            // frees them after this handle closes (executor.rs).
            session->record.bridge = *bridge;
        }
        HostCallbacks callbacks;
        callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
        // The region drive's work clock (Q630a): the slice windows bound
        // interpreter work, not charged wall time, and the drive installs
        // this clock's step per slice (StepClock above).
        callbacks.quantaClockProvider = StepClock::read;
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
        // state_entry always, changed only when the start brings an arrival
        // change and the state handles it, and on_rez only when the load
        // posted one — as the pin's scheduler posts them
        // (`PhloxExecutionScheduler.cs` 407-412, 542-549, 562-566 at Pin10).
        // `ArrivalChange` is 0 for a rez (619-638), so a rez's load posts no
        // changed even when the state handles it; a region start's is
        // CHANGED_REGION_START.
        session->has_changed = change != 0 &&
            (session->script->getEventHandlers() & Luau::LSLEventBit::Changed) != 0;
        session->changed_owed = session->has_changed;
        *queued_state_entry = 1;
        *queued_changed = session->has_changed ? 1 : 0;
        // The pin posts on_rez with the rez's load whenever PostOnRez holds,
        // whether or not the state handles it (542-549); the delivery drops
        // a post no handler takes (ProcessEventQueue's FindEventHandler null,
        // 1810-1812), and the ran readout below says which of the two
        // happened. A region start never posts one.
        *queued_on_rez = session->post_on_rez ? 1 : 0;
        if (run != 0) {
            DriveOutcome out;
            session->record.begin_drive();
            // The open drive is handed no posted head: a fresh start's queue
            // is the engine's own pending bits.
            HeadEvent head;
            int code = drive_region_start(*session, head, out, err, err_cap);
            // The dropped posts leave with the drive, as the say truncation
            // flags do: the caller reports them and the record drains.
            *url_dropped = session->record.url_dropped;
            session->record.url_dropped = 0;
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
            *lane_parked = out.lane_parked ? 1 : 0;
        }
        *ran_state_entry = session->ran_state_entry ? 1 : 0;
        *ran_changed = session->ran_changed ? 1 : 0;
        *ran_on_rez = session->ran_on_rez ? 1 : 0;
        *timer_requested = session->record.timer_requested ? 1 : 0;
        *timer_seconds = session->record.timer_seconds;
        // The reset and state-change observations (Q245).
        *reset = session->record.reset ? 1 : 0;
        *timer_carried = session->record.timer_carried ? 1 : 0;
        *listens = session->record.active_listens;
        copy_ran(session->record.ran, ran_count, ran_kinds);
        fill_region_delay_outs(*session, min_delay_ms, start_count, start_events, start_floors,
                               state_changed);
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

// P4.13a (Q247): one fresh region start of an LSL script that carries an
// imported state. The document was read on the Rust side (src/xstate.rs);
// the globals it places arrive as the same snapshot blob
// ferroan_executor_run_snapshot_script parses, with the state index the
// name table resolved and the document's Running flag beside it. The entry
// compiles, builds and instantiates as ferroan_executor_region_open does,
// then between loadDefaultState and the drive: parses the blob, places its
// globals with write_globals, moves the script into the imported state with
// importState (slua-patch/state-import.patch), and takes the grant the
// document's `<Permissions>` case left holding (P4.13d, Q250) onto the
// session's record, where the start environment's permission calls read it.
// The import posts no state_entry — importState clears the event register —
// and changed posts only when the Running flag is set and the imported state
// handles it.
// *current_state is the engine's state register after the drive, *imported
// is 0 when the engine refused the import (the host-bug net: the index
// comes from the same name table the plan resolved it against), and
// *parse_fault reports how the blob parse failed — 1 malformed, 2 the
// element budget crossed with *parse_observed the charge it would have
// taken, 3 the depth bound crossed with *parse_observed the depth — which
// the Rust side maps to its own readouts and to the fresh default start
// every document failure takes. run == 0 or running == 0 leaves the script
// unrun, as region_open's run == 0 does for a parcel-paused start: the
// stopped document holds its session with nothing driven.
extern "C" FerroanRegion *ferroan_executor_region_open_document(const uint8_t *source, size_t len,
                                                                const uint8_t *blob,
                                                                size_t blob_len, int state,
                                                                int running,
                                                                const char *granter,
                                                                size_t granter_len,
                                                                int32_t perms_mask,
                                                                int32_t change,
                                                                int run, float sim_fps,
                                                                float time_dilation,
                                                                uint8_t *says, size_t says_cap,
                                                                size_t *says_len,
                                                                int *truncated, int *trunc_says,
                                                                int *trunc_bytes,
                                                                size_t *trunc_observed,
                                                                int *queued_state_entry,
                                                                int *queued_changed,
                                                                int *ran_state_entry,
                                                                int *ran_changed, float *sleep,
                                                                int *finished, int *killed,
                                                                int *min_delay_ms,
                                                                int *start_count,
                                                                int *start_events,
                                                                int *start_floors,
                                                                int *state_changed,
                                                                int *timer_requested,
                                                                double *timer_seconds,
                                                                int *ran_count, int *ran_kinds,
                                                                int *compile_refused,
                                                                int *lane_parked,
                                                                int *reset,
                                                                int *timer_carried,
                                                                int *listens,
                                                                int *current_state, int *imported,
                                                                int *parse_fault,
                                                                size_t *parse_observed, char *err,
                                                                size_t err_cap,
                                                                const FerroanUrlBridge *bridge,
                                                                uint64_t *url_dropped) {
    if (says_len == nullptr || truncated == nullptr || trunc_says == nullptr || trunc_bytes == nullptr ||
        trunc_observed == nullptr || queued_state_entry == nullptr || queued_changed == nullptr ||
        ran_state_entry == nullptr || ran_changed == nullptr || sleep == nullptr || finished == nullptr ||
        killed == nullptr || min_delay_ms == nullptr || start_count == nullptr ||
        start_events == nullptr || start_floors == nullptr || state_changed == nullptr ||
        timer_requested == nullptr || timer_seconds == nullptr ||
        ran_count == nullptr || ran_kinds == nullptr || compile_refused == nullptr ||
        lane_parked == nullptr || reset == nullptr || timer_carried == nullptr ||
        listens == nullptr || current_state == nullptr || imported == nullptr ||
        parse_fault == nullptr || parse_observed == nullptr || url_dropped == nullptr) {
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
    *min_delay_ms = 0;
    *state_changed = 0;
    *timer_requested = 0;
    *timer_seconds = 0.0;
    *url_dropped = 0;
    *reset = 0;
    *timer_carried = 0;
    *listens = 0;
    *current_state = 0;
    *imported = 0;
    *parse_fault = 0;
    *parse_observed = 0;
    // *ran_count is not zeroed here: it arrives as the caller's array
    // capacity, as it does in ferroan_executor_region_open. *start_count
    // arrives the same way, as the two event arrays' capacity.
    *lane_parked = 0;
    if (source == nullptr && len != 0) {
        write_cstr(err, err_cap, "missing source");
        return nullptr;
    }
    if (len > FERROAN_EXECUTOR_CHUNK_BYTES) {
        write_cstr(err, err_cap, "source exceeds the byte cap");
        return nullptr;
    }
    if (blob == nullptr && blob_len != 0) {
        write_cstr(err, err_cap, "missing globals blob");
        return nullptr;
    }
    if (blob_len > FERROAN_EXECUTOR_SNAPSHOT_BYTES) {
        write_cstr(err, err_cap, "snapshot globals exceed the byte cap");
        return nullptr;
    }
    if (run != 0 && run != 1) {
        write_cstr(err, err_cap, "unknown run flag");
        return nullptr;
    }
    if (running != 0 && running != 1) {
        write_cstr(err, err_cap, "unknown running flag");
        return nullptr;
    }
    if (granter == nullptr || granter_len == 0 || granter_len > FERROAN_PERMS_KEY_BYTES) {
        // The grant key crosses as the canonical 36-character text the plan
        // rendered (P4.13d). The session key bound is the cap applied here
        // as contract hygiene — the document the key was read from is
        // bounded by script.document-bytes, and a granter missing or past
        // this is a caller bug, not outside input, so it carries no limit
        // id of its own.
        write_cstr(err, err_cap, "granter text is missing or past the key bound");
        return nullptr;
    }
    if (bridge != nullptr &&
        (bridge->user == nullptr || bridge->request == nullptr || bridge->free_urls == nullptr ||
         bridge->release == nullptr)) {
        // A bridge answers all four calls or it is the missing module.
        write_cstr(err, err_cap, "url bridge is incomplete");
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
            // The compiler refused the source, as it does in
            // ferroan_executor_region_open: the compile phase, flagged so
            // the host tells it from a fault in the image build or the
            // first drive, which leave the flag 0.
            write_err(err, err_cap, asset.bytes, out_len);
            *compile_refused = 1;
            delete session;
            return nullptr;
        }
        session->record.owner = std::this_thread::get_id();
        session->record.sim_fps = sim_fps;
        session->record.time_dilation = time_dilation;
        // A region session routes every say, shouts included, into the
        // drive's outbox in order, as ferroan_executor_region_open does.
        session->record.chat_sink = ChatSink::Outbox;
        // The grant the document's reader left holding (P4.13d, Q250): what
        // the pin assigns to the item at the end of the read
        // (XMRInstCtor.cs 1107-1110), taken onto the session's record before
        // the drive, so the restored script's first read is the grant. The
        // text is the plan's canonical rendering; the engine's key push
        // parses it into the interned key form.
        session->record.perms_granter.assign(granter, granter_len);
        session->record.perms_mask = perms_mask;
        session->change = change;
        if (bridge != nullptr) {
            // The struct is copied; `user` and the entries belong to the
            // bridge's owner, which keeps them alive for the session and
            // frees them after this handle closes (executor.rs).
            session->record.bridge = *bridge;
        }
        HostCallbacks callbacks;
        callbacks.interruptInstallPolicy = InterruptInstallPolicy::Resident;
        // The region drive's work clock (Q630a): the slice windows bound
        // interpreter work, not charged wall time, and the drive installs
        // this clock's step per slice (StepClock above).
        callbacks.quantaClockProvider = StepClock::read;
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
        image_config.name = "state-import";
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
        // The document's globals, parsed and placed at load, as the pin's
        // reader places them before the run loop starts (XMRInstCtor.cs
        // LoadInitialState). This write stands for a start nothing drives —
        // a stopped document holds its session unrun — and for a stopped
        // session's save payload, which carries the placed values as the
        // pin's arrays do. The staged main's initializers reset every
        // declared global when the first drive resumes it, so the copy
        // rides on to the drive, which places them once more the moment
        // main finishes, before any handler reads (the session's
        // document_globals arm in drive_region_start). An unplaced slot
        // keeps the staged main's typed default, as the null kind does in
        // the snapshot path.
        std::vector<ParsedGlobal> globals;
        if (blob_len != 0) {
            SnapshotParse parse;
            if (!parse_globals(blob, blob_len, globals, parse)) {
                if (parse.crossed) {
                    *parse_fault = 2;
                    *parse_observed = parse.crossed_charge;
                    write_cstr(err, err_cap, "document globals exceed the element budget");
                } else if (parse.depth_crossed) {
                    *parse_fault = 3;
                    *parse_observed = parse.crossed_depth;
                    write_cstr(err, err_cap, "document globals nest deeper than 64 list levels");
                } else {
                    *parse_fault = 1;
                    write_cstr(err, err_cap, "document globals blob is malformed");
                }
                delete session;
                return nullptr;
            }
        }
        if (write_globals(*session->script, globals, err, err_cap) != 0) {
            delete session;
            return nullptr;
        }
        // The copy the drive re-places after the staged main's initializers
        // have reset them. The session owns it: a held session outlives
        // this call, and a later drive — a stopped script unpaused — takes
        // the same one-shot arm.
        session->document_globals = std::move(globals);
        session->document_globals_pending = true;
        // The import: both state registers move together, the handler set
        // follows the state, and the event register is cleared, so the
        // imported script gets no state_entry. The refusal is the
        // host-bug net — the index comes from the name table the plan
        // resolved — and faults the script, which nothing after this point
        // may run.
        *imported = session->script->importState(state) ? 1 : 0;
        if (*imported == 0) {
            write_cstr(err, err_cap, "the engine refused the state import");
            delete session;
            return nullptr;
        }
        // The imported state's handler set is known here, off the asset as
        // nextState() would set it. The import posts no state_entry — the
        // document moved the script, it did not start it (XMRInstCtor.cs
        // 1093-1105 posts no StateEntry) — and the region-start changed
        // posts only when the document's Running flag is set, as the pin's
        // `if(m_Running)` at 394-421 gates the post.
        session->has_changed =
            (session->script->getEventHandlers() & Luau::LSLEventBit::Changed) != 0;
        session->changed_owed = session->has_changed && running != 0;
        *queued_changed = session->changed_owed ? 1 : 0;
        if (run != 0 && running != 0) {
            DriveOutcome out;
            session->record.begin_drive();
            // The open drive is handed no posted head, as region_open's is:
            // the import's queue is the engine's own pending bits, which
            // importState cleared.
            HeadEvent head;
            int code = drive_region_start(*session, head, out, err, err_cap);
            // The dropped posts leave with the drive, as the say truncation
            // flags do.
            *url_dropped = session->record.url_dropped;
            session->record.url_dropped = 0;
            if (code != 0) {
                // The says the drive made before the fault leave the shim
                // with it, as the pin's llSay has already published them,
                // and the fault text stays in err, as it does in
                // ferroan_executor_region_open.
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
            *lane_parked = out.lane_parked ? 1 : 0;
        }
        // The engine's state register after the import and the drive: the
        // readout the recording's `state` line compares against.
        *current_state = session->script->getCurrentState();
        *ran_state_entry = session->ran_state_entry ? 1 : 0;
        *ran_changed = session->ran_changed ? 1 : 0;
        *timer_requested = session->record.timer_requested ? 1 : 0;
        *timer_seconds = session->record.timer_seconds;
        // The reset and state-change observations (Q245).
        *reset = session->record.reset ? 1 : 0;
        *timer_carried = session->record.timer_carried ? 1 : 0;
        *listens = session->record.active_listens;
        copy_ran(session->record.ran, ran_count, ran_kinds);
        fill_region_delay_outs(*session, min_delay_ms, start_count, start_events, start_floors,
                               state_changed);
        if (copy_region_record(*session, says, says_cap, says_len, truncated, trunc_says,
                               trunc_bytes, trunc_observed, err, err_cap) != 0) {
            delete session;
            return nullptr;
        }
        return reinterpret_cast<FerroanRegion *>(session);
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        delete session;
        return nullptr;
    } catch (...) {
        write_cstr(err, err_cap, "state import failed");
        delete session;
        return nullptr;
    }
}

extern "C" int ferroan_executor_region_continue(FerroanRegion *handle, float sim_fps, float time_dilation,
                                                int head_kind, int32_t head_channel,
                                                const uint8_t *head_name, size_t head_name_len,
                                                const uint8_t *head_key, const uint8_t *head_message,
                                                size_t head_message_len,
                                                int32_t head_rd_type,
                                                const uint8_t *head_rd_channel,
                                                size_t head_rd_channel_len,
                                                const uint8_t *head_rd_message,
                                                size_t head_rd_message_len, int32_t head_rd_idata,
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
                                                int *timer_requested,
                                                double *timer_seconds, int *ran_count,
                                                int *ran_kinds, int *lane_parked,
                                                int *reset, int *timer_carried, int *listens,
                                                char *err, size_t err_cap,
                                                uint64_t *url_dropped) {
    if (handle == nullptr || says_len == nullptr || truncated == nullptr || trunc_says == nullptr ||
        trunc_bytes == nullptr || trunc_observed == nullptr || queued_state_entry == nullptr ||
        queued_changed == nullptr || queued_on_rez == nullptr || ran_state_entry == nullptr ||
        ran_changed == nullptr || ran_on_rez == nullptr || sleep == nullptr ||
        finished == nullptr || min_delay_ms == nullptr || start_count == nullptr ||
        start_events == nullptr || start_floors == nullptr || state_changed == nullptr ||
        head_outcome == nullptr || timer_requested == nullptr || timer_seconds == nullptr ||
        ran_count == nullptr || ran_kinds == nullptr || lane_parked == nullptr ||
        reset == nullptr || timer_carried == nullptr || listens == nullptr ||
        url_dropped == nullptr) {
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
    *queued_on_rez = 0;
    *ran_state_entry = 0;
    *ran_changed = 0;
    *ran_on_rez = 0;
    *sleep = 0.0f;
    *finished = 0;
    *min_delay_ms = 0;
    *state_changed = 0;
    *head_outcome = FERROAN_HEAD_STAYS;
    *timer_requested = 0;
    *timer_seconds = 0.0;
    *url_dropped = 0;
    *reset = 0;
    *timer_carried = 0;
    *listens = 0;
    // *ran_count is not zeroed here: it arrives as the caller's array
    // capacity, and copy_ran writes the count written back over it.
    // The posted head is the boundary's input: its kind and lengths are
    // checked here, before anything copies or keeps them. The Rust side has
    // already refused a longer name or message and reported it under
    // script.chat-name / script.chat-bytes, a longer remote_data text under
    // script.remote-data-post-bytes (Q443) and a longer link_message text
    // under script.link-message-bytes (Q243); these are the same caps at the
    // C boundary.
    HeadEvent head;
    head.kind = head_kind;
    head.channel = head_channel;
    head.name = head_name;
    head.name_len = head_name_len;
    head.key = head_key;
    head.message = head_message;
    head.message_len = head_message_len;
    head.rd_type = head_rd_type;
    head.rd_channel = head_rd_channel;
    head.rd_channel_len = head_rd_channel_len;
    head.rd_message = head_rd_message;
    head.rd_message_len = head_rd_message_len;
    head.rd_idata = head_rd_idata;
    head.rd_sdata = head_rd_sdata;
    head.rd_sdata_len = head_rd_sdata_len;
    head.event = head_event;
    head.count = head_count;
    head.pos[0] = head_pos_x;
    head.pos[1] = head_pos_y;
    head.pos[2] = head_pos_z;
    head.ds_key = head_ds_key;
    head.ds_data = head_ds_data;
    head.ds_data_len = head_ds_data_len;
    head.change = head_change;
    head.ctrl_agent = head_ctrl_agent;
    head.ctrl_held = head_ctrl_held;
    head.ctrl_change = head_ctrl_change;
    head.email = head_email;
    head.email_len = head_email_len;
    head.lm_sender = head_lm_sender;
    head.lm_num = head_lm_num;
    head.lm_text = head_lm_text;
    head.lm_text_len = head_lm_text_len;
    head.lm_key = head_lm_key;
    head.oz_key = head_oz_key;
    if (head_kind != FERROAN_HEAD_NONE && head_kind != FERROAN_HEAD_TIMER &&
        head_kind != FERROAN_HEAD_LISTEN && head_kind != FERROAN_HEAD_REMOTE_DATA &&
        head_kind != FERROAN_HEAD_OBJECT_EVENT && head_kind != FERROAN_HEAD_DATASERVER &&
        head_kind != FERROAN_HEAD_CHANGED && head_kind != FERROAN_HEAD_CONTROL &&
        head_kind != FERROAN_HEAD_EMAIL && head_kind != FERROAN_HEAD_LINK_MESSAGE &&
        head_kind != FERROAN_HEAD_OBJECT_REZ) {
        write_cstr(err, err_cap, "unknown posted event kind");
        return 1;
    }
    // The object head's event index names one of the nine the row delivers
    // (Q272): an index past them is a caller fault refused at the boundary,
    // as an unknown kind is, before anything runs.
    if (head_kind == FERROAN_HEAD_OBJECT_EVENT &&
        (head_event < Luau::LSLEvent::TouchStart || head_event > Luau::LSLEvent::LandCollisionEnd)) {
        write_cstr(err, err_cap, "posted object event index is not one the row delivers");
        return 1;
    }
    if (head_kind == FERROAN_HEAD_LISTEN &&
        (head_name == nullptr || head_key == nullptr || head_message == nullptr ||
         head_name_len > FERROAN_EXECUTOR_POST_NAME_BYTES ||
         head_message_len > FERROAN_EXECUTOR_POST_MESSAGE_BYTES)) {
        write_cstr(err, err_cap, "posted listen event is not valid");
        return 1;
    }
    if (head_kind == FERROAN_HEAD_REMOTE_DATA &&
        (head_rd_channel == nullptr || head_rd_message == nullptr || head_rd_sdata == nullptr ||
         head_rd_channel_len > FERROAN_EXECUTOR_POST_KEY_BYTES ||
         head_rd_message_len > FERROAN_EXECUTOR_POST_KEY_BYTES ||
         head_rd_sdata_len > FERROAN_EXECUTOR_POST_DATA_BYTES)) {
        write_cstr(err, err_cap, "posted remote_data event is not valid");
        return 1;
    }
    if (head_kind == FERROAN_HEAD_DATASERVER &&
        (head_ds_key == nullptr || head_ds_data == nullptr ||
         head_ds_data_len > FERROAN_EXECUTOR_POST_DATASERVER_BYTES)) {
        write_cstr(err, err_cap, "posted dataserver event is not valid");
        return 1;
    }
    // A control head's agent is the fixed 16 bytes the pusher reads whole
    // (Q475): a null pointer is the only invalid shape — the length is the
    // type, not a parameter — and a changed head carries nothing but the
    // mask integer, which needs no check.
    if (head_kind == FERROAN_HEAD_CONTROL && head_ctrl_agent == nullptr) {
        write_cstr(err, err_cap, "posted control event is not valid");
        return 1;
    }
    if (head_kind == FERROAN_HEAD_EMAIL && !email_wire_fits(head_email, head_email_len)) {
        write_cstr(err, err_cap, "posted email event is not valid");
        return 1;
    }
    if (head_kind == FERROAN_HEAD_LINK_MESSAGE &&
        (head_lm_text == nullptr || head_lm_key == nullptr ||
         head_lm_text_len > FERROAN_EXECUTOR_POST_LINK_TEXT_BYTES)) {
        write_cstr(err, err_cap, "posted link_message event is not valid");
        return 1;
    }
    // An object_rez head's key is the fixed 16 bytes the pusher reads whole
    // (Q450c), as a control head's agent is: a null pointer is the only
    // invalid shape, the length being the type and not a parameter. The Rust
    // side borrows the bytes out of the session's posted queue
    // (`SessionPost::ObjectRez`), so the null is a caller fault and is refused
    // here before anything runs.
    if (head_kind == FERROAN_HEAD_OBJECT_REZ && head_oz_key == nullptr) {
        write_cstr(err, err_cap, "posted object_rez event is not valid");
        return 1;
    }
    *lane_parked = 0;
    auto *session = reinterpret_cast<RegionSession *>(handle);
    try {
        // The scheduler served the sleep: clear it before the window, the
        // same shape as the pin's resume (Script.h getSleep: the host
        // zeroes it once the sleep is served). The window is the drive's:
        // region_continue opens none of its own — both arms call
        // drive_region_start, whose every slice runs under that slice's
        // ClockUse (Q630a) — so a woken handler is cut by the same work
        // bound as a fresh one. A finished script's drive is a no-op that
        // reports finished. The marker goes with it (Q630a): the sleep it
        // stood for has been served.
        session->script->setSleep(0.0f);
        session->record.host_sleep = false;
        session->record.sim_fps = sim_fps;
        session->record.time_dilation = time_dilation;
        session->record.begin_drive();
        DriveOutcome out;
        int code = drive_region_start(*session, head, out, err, err_cap);
        session->finished = out.finished;
        session->more = out.more;
        *head_outcome = out.head_outcome;
        // The dropped posts leave with the drive, as the say truncation
        // flags do: the caller reports them and the record drains.
        *url_dropped = session->record.url_dropped;
        session->record.url_dropped = 0;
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
        *queued_on_rez = session->post_on_rez ? 1 : 0;
        *ran_state_entry = session->ran_state_entry ? 1 : 0;
        *ran_changed = session->ran_changed ? 1 : 0;
        *ran_on_rez = session->ran_on_rez ? 1 : 0;
        *timer_requested = session->record.timer_requested ? 1 : 0;
        *timer_seconds = session->record.timer_seconds;
        // The reset and state-change observations (Q245).
        *reset = session->record.reset ? 1 : 0;
        *timer_carried = session->record.timer_carried ? 1 : 0;
        *listens = session->record.active_listens;
        copy_ran(session->record.ran, ran_count, ran_kinds);
        fill_region_delay_outs(*session, min_delay_ms, start_count, start_events, start_floors,
                               state_changed);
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

extern "C" int ferroan_executor_region_post(FerroanRegion *handle, int32_t kind, int32_t arg,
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
                                            uint64_t *url_dropped) {
    if (handle == nullptr || says_len == nullptr || truncated == nullptr || trunc_says == nullptr ||
        trunc_bytes == nullptr || trunc_observed == nullptr || queued_state_entry == nullptr ||
        queued_changed == nullptr || queued_on_rez == nullptr || ran_state_entry == nullptr ||
        ran_changed == nullptr || ran_on_rez == nullptr || sleep == nullptr ||
        finished == nullptr || min_delay_ms == nullptr || start_count == nullptr ||
        start_events == nullptr || start_floors == nullptr || state_changed == nullptr ||
        timer_requested == nullptr || timer_seconds == nullptr || ran_count == nullptr ||
        reset == nullptr || timer_carried == nullptr || listens == nullptr ||
        ran_kinds == nullptr || lane_parked == nullptr || url_dropped == nullptr) {
        write_cstr(err, err_cap, "missing post record");
        return 1;
    }
    *says_len = 0;
    *truncated = 0;
    *trunc_says = 0;
    *trunc_bytes = 0;
    *trunc_observed = 0;
    *queued_state_entry = 0;
    *queued_changed = 0;
    *queued_on_rez = 0;
    *ran_state_entry = 0;
    *ran_changed = 0;
    *ran_on_rez = 0;
    *sleep = 0.0f;
    *finished = 0;
    *min_delay_ms = 0;
    *state_changed = 0;
    *timer_requested = 0;
    *timer_seconds = 0.0;
    *url_dropped = 0;
    *reset = 0;
    *timer_carried = 0;
    *listens = 0;
    // *ran_count is not zeroed here: it arrives as the caller's array
    // capacity, and copy_ran writes the count written back over it.
    *lane_parked = 0;
    // The two stimuli the region posts (P4.10). A state event is the load's
    // and a state change's own, never a post, and a kind the ran-event codes
    // do not carry is refused here rather than run.
    int event = region_event_for_code(kind);
    if (event != Luau::LSLEvent::TouchStart && event != Luau::LSLEvent::Changed) {
        write_cstr(err, err_cap, "unknown posted event kind");
        return 1;
    }
    auto *session = reinterpret_cast<RegionSession *>(handle);
    try {
        // The sleep is not cleared here: the scheduler delivers only to a
        // session it holds idle, and a sleep this drive finds parks the
        // script again instead of silently resuming it.
        session->posted_event = event;
        session->posted_arg = arg;
        session->posted_owed = true;
        session->record.sim_fps = sim_fps;
        session->record.time_dilation = time_dilation;
        session->record.begin_drive();
        DriveOutcome out;
        // The drive is handed no posted head: the posted event is this
        // drive's work, and the session's queue head (P4.6) waits for its
        // own drive.
        HeadEvent head;
        int code = drive_region_start(*session, head, out, err, err_cap);
        session->finished = out.finished;
        session->more = out.more;
        // The dropped posts leave with the drive, as the say truncation
        // flags do: the caller reports them and the record drains.
        *url_dropped = session->record.url_dropped;
        session->record.url_dropped = 0;
        if (code != 0) {
            // The says the drive made before the fault leave the shim with
            // it, as the pin's llSay has already published them
            // (LSLSystemAPI.cs 1542). The kill code (3) leaves as the drive
            // wrote it (Q336).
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
        *queued_on_rez = session->post_on_rez ? 1 : 0;
        *ran_state_entry = session->ran_state_entry ? 1 : 0;
        *ran_changed = session->ran_changed ? 1 : 0;
        *ran_on_rez = session->ran_on_rez ? 1 : 0;
        *timer_requested = session->record.timer_requested ? 1 : 0;
        *timer_seconds = session->record.timer_seconds;
        // The reset and state-change observations (Q245).
        *reset = session->record.reset ? 1 : 0;
        *timer_carried = session->record.timer_carried ? 1 : 0;
        *listens = session->record.active_listens;
        copy_ran(session->record.ran, ran_count, ran_kinds);
        fill_region_delay_outs(*session, min_delay_ms, start_count, start_events, start_floors,
                               state_changed);
        *sleep = out.sleep;
        *finished = out.finished ? 1 : 0;
        *lane_parked = out.lane_parked ? 1 : 0;
        return copy_region_record(*session, says, says_cap, says_len, truncated, trunc_says,
                                  trunc_bytes, trunc_observed, err, err_cap);
    } catch (const std::exception &ex) {
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "region post failed");
        return 1;
    }
}

extern "C" int ferroan_executor_region_handles(FerroanRegion *handle, int32_t kind) {
    if (handle == nullptr) {
        return -1;
    }
    int event = region_event_for_code(kind);
    if (event == 0) {
        return -1;
    }
    auto *session = reinterpret_cast<RegionSession *>(handle);
    if (session->script == nullptr) {
        return -1;
    }
    const uint64_t bit = Luau::lslEventBit(event);
    return (session->script->getEventHandlers() & bit) != 0 ? 1 : 0;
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

extern "C" int ferroan_executor_set_ossl_named_verdicts(const FerroanOsslNamedVerdict *entries,
                                                        int count) {
    if (count < 0 || count > FERROAN_EXECUTOR_OSSL_NAMED_MAX) {
        return 1;
    }
    if (count > 0 && entries == nullptr) {
        return 2;
    }
    // Built whole and swapped in last, so a refusal leaves the table the
    // thread already had.
    std::vector<OsslNamedVerdict> next;
    next.reserve(static_cast<size_t>(count));
    for (int i = 0; i < count; ++i) {
        const FerroanOsslNamedVerdict &entry = entries[i];
        if (entry.name_len > FERROAN_EXECUTOR_OSSL_NAME_BYTES ||
            (entry.name_len > 0 && entry.name == nullptr) ||
            entry.denial_len > FERROAN_EXECUTOR_OSSL_DENIAL_BYTES ||
            (entry.denial_len > 0 && entry.denial == nullptr)) {
            return 2;
        }
        std::string name(entry.name_len > 0 ? entry.name : "", entry.name_len);
        // Two entries for one name would leave `ossl_named_stop` answering
        // whichever came first. That is a bug on the Rust side rather than a
        // verdict, so it is refused.
        for (const OsslNamedVerdict &seen : next) {
            if (seen.name == name) {
                return 3;
            }
        }
        // A name the gate allows carries no denial and `ossl_named_stop` reads
        // an empty one as allowed, so it is dropped rather than carried.
        if (entry.denial_len == 0) {
            continue;
        }
        std::string denial(entry.denial_len > 0 ? entry.denial : "", entry.denial_len);
        next.emplace_back(OsslNamedVerdict{name, std::move(denial)});
    }
    t_ossl_named.swap(next);
    return 0;
}

extern "C" void ferroan_executor_region_close(FerroanRegion *handle) {
    if (handle == nullptr) {
        return;
    }
    delete reinterpret_cast<RegionSession *>(handle);
}

// The current state's handler mask (Q272), for the scheduler's touch posts:
// the pin's HandlesTouch asks whether the script's current state has a
// touch() handler (PhloxExecutionScheduler.cs 1630-1631), and Ferroan's
// session asks the same through the engine's own mask
// (`Script::getEventHandlers`, Script.h 150). The script thread is the
// caller, as it is of every region entry, so the read needs no lock; a state
// change only moves the mask inside a drive, and drives and this entry never
// interleave on one thread.
extern "C" uint64_t ferroan_executor_region_event_handlers(const FerroanRegion *handle) {
    if (handle == nullptr) {
        return 0;
    }
    const auto *session = reinterpret_cast<const RegionSession *>(handle);
    if (!session->script || !session->script->hasInstance()) {
        // No instance declares handlers: the empty mask is the answer, the
        // same guard the save entry takes.
        return 0;
    }
    return session->script->getEventHandlers();
}

// Whether the session has a handler in flight (Q494): the drive's delivery
// point runs only when no handler is active, and a drive that finds one
// active resumes it instead of delivering the posted head. The scheduler
// reads it between drives so the detect-array publication keys off the
// drive it is about to run: a resume drive delivers no head, and the pin's
// `RunningEvent` (`RuntimeState.cs` 468, set when a handler starts) still
// carries the parked event's records across the park, so the publication
// must leave the parked event's array standing. `Script::isHandlerActive`
// (`Script.h`) answers false with no instance, so the null-script guard
// below is the only one this entry needs; the script thread is the caller,
// as it is of every region entry, and a null pointer answers 0.
extern "C" int ferroan_executor_region_handler_active(const FerroanRegion *handle) {
    if (handle == nullptr) {
        return 0;
    }
    const auto *session = reinterpret_cast<const RegionSession *>(handle);
    if (!session->script) {
        return 0;
    }
    return session->script->isHandlerActive() ? 1 : 0;
}

// The test-only injection seam (Q630a): the drive's discrimination between
// the script's own park and the engine's sleep had no committed test that
// could feed it, because under the work clock nothing natural writes an
// unmarked sleep (docs/found/Q630a.md). This entry writes one — a sleep
// the host glue did not write, in the shape the engine's slowness
// punishment has at getSleep() — so a committed test can set it between
// drives and watch the next drive that does not clear the sleep first (the
// posted-event entry) drop it at the top of its first slice. Production
// never calls it. The script thread is the caller, as it is of every
// region entry, and the thread's command loop runs only between execute
// calls; the executing guard below is the second line, the same shape the
// save entry takes. setSleep is a plain field write between drives
// (Script.cpp 319-324: it installs an interrupt only with a run window
// open, and no window stands between drives).
extern "C" int ferroan_executor_region_inject_unmarked_sleep(FerroanRegion *handle, float seconds,
                                                             char *err, size_t err_cap) {
    if (handle == nullptr) {
        write_cstr(err, err_cap, "missing region start");
        return 1;
    }
    if (!std::isfinite(seconds) || seconds <= 0.0f) {
        write_cstr(err, err_cap, "the injected sleep is not a positive duration");
        return 1;
    }
    auto *session = reinterpret_cast<RegionSession *>(handle);
    if (!session->script) {
        write_cstr(err, err_cap, "the session holds no script");
        return 1;
    }
    if (session->executing) {
        write_cstr(err, err_cap, "the session is inside an execute call");
        return 1;
    }
    // The write itself, and the only one: the sleep stands unmarked, the
    // mark (HostRecord.host_sleep) being what tells the drive's
    // getSleep() reads the script's own park from the engine's. A marked
    // write here would be served as the park — the behavior under test,
    // not the injection — so this entry never calls mark_host_sleep.
    session->script->setSleep(seconds);
    return 0;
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
        // The region drive's work clock (Q630a): the slice windows bound
        // interpreter work, not charged wall time, and the drive installs
        // this clock's step per slice (StepClock above).
        callbacks.quantaClockProvider = StepClock::read;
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
        // A restored session's sleep came from its save payload, and a
        // payload's sleep is one the host glue wrote before the save: a
        // drive never leaves the engine's punishment standing (Q630a drops
        // it where it reads the sleep). Mark it the script's own, so the
        // first drive serves it as its park, as this entry's sleep readout
        // already reports it.
        if (session->script->getSleep() > 0.0f) {
            session->record.host_sleep = true;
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
// contract, or 2 when a piece is above the byte cap and nothing was stored. A
// failure to store the answer reports 1 with the reason in err and leaves the
// session parked, so the scheduler can answer it again.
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
    try {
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
    } catch (const std::exception &ex) {
        // The value assign and the event push_back above are this entry's
        // only allocations, and both carry a strong guarantee, so a throw
        // leaves the record consistent: the stored value may already be this
        // answer's, but lane_events, lane_event_bytes, lane_answered,
        // lane_parked and lane_request are as they were, the session stays
        // parked and the scheduler can answer it again. Reporting through err
        // keeps the exception from unwinding across the C boundary into the
        // unsafe call in executor.rs, which is not a defined path.
        write_cstr(err, err_cap, ex.what());
        return 1;
    } catch (...) {
        write_cstr(err, err_cap, "the lane answer could not be stored");
        return 1;
    }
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
// bytes; `*says` is the count. When `sleep_ms` is non-null it receives the
// milliseconds of the last ScriptSleep a pure function wrote during the run
// (0 when none did), on every return path (P4.F1.8). The recorded says are
// written even when the script faulted or the list cap stopped it, so the
// compare sees everything the script said before that. Returns 0 finished,
// 1 the script or a say failed (text in `err`), 2 the buffer is too small
// (`*out_len` is the size it needs), 3 a say passed the line cap, 4 a say
// passed the byte cap. Under 3 and 4 `*say_over` is the value that crossed:
// the line count including the say past the line cap, or the message-byte
// total including the say past the byte cap.
extern "C" int ferroan_executor_run_script_says(const uint8_t *source, size_t len, int is_lsl,
                                                float sim_fps, float time_dilation,
                                                size_t say_count_cap, size_t say_bytes_cap,
                                                uint8_t *out, size_t out_cap, size_t *out_len,
                                                size_t *says, uint64_t *say_over, int32_t *sleep_ms,
                                                char *err, size_t err_cap) {
    if (out_len == nullptr || says == nullptr) {
        write_cstr(err, err_cap, "missing say record");
        return 1;
    }
    if (sleep_ms != nullptr) {
        *sleep_ms = 0;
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
        // The last sleep a pure function wrote, on every path: a fault keeps
        // the says and the sleep the run recorded before it (P4.F1.8).
        if (sleep_ms != nullptr) {
            *sleep_ms = record.sleep_ms;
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

// StepClock and ClockUse live above the region drive (Q630a): the region
// sessions and the quanta runner install their work clocks through this
// one pair, and each ClockUse carries its own StepClock.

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
    // The print record is read back as strict UTF-8, so a lone surrogate a
    // pure function handed here becomes U+FFFD, the byte the pin writes.
    record->text.append(strict_utf8_text(text, text_len));
    return 0;
}

// A quanta script sees the memory functions, the F1.2, F1.3, F1.5, F1.6, F1.9, F1.11 and
// structural list and search families, the P4.F1.7 pure string bindings, the nine base64 and URL
// functions of P4.F1.8, the three list sorts of P4.F2.4 (Q357) and the five JSON functions of
// P4.F2.6 and P4.F2.7 (Q360, Q361), and the scene-call bindings of Q432c too: the
// scheduled scripts run the same pure functions on `ll` and the `iw` names
// the default script's environment carries (populate_say) — the nine of
// P4.F1.8 installed by the generated `register_pure` below like the rest —
// resolve `ll.Floor`, `ll.VecMag`, `ll.Rot2Axis` and the rest the same way
// (Q336, Q337, Q339), and resolve every JSON getter, setter and list sort the
// same way. Both quanta entries (`ferroan_executor_run_quanta` and
// `ferroan_executor_quanta_open`, which the scheduled `begin_script`/
// `resume_script` sessions build on) cover the scheduled entry from this one
// install. The say functions stay out: the quanta host context is the print
// record, not the say record `ll.Say` reads, and the hash family's shout path
// drops there the same way — a quanta script has no chat to shout into. A
// scene call there is refused with the entry's own text: a scheduled session
// has no part to answer from.
// The quanta environment is SLua's, so the list and search families land in
// `llcompat`, the compat table.
void populate_print(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    populate_intconv(environment, L);
    populate_vector(environment, L);
    populate_listaccess(environment, L);
    populate_numeric(environment, L);
    populate_listedit(environment, L);
    populate_listsearch(environment, L);
    populate_game_control(environment, L);
    populate_hashes(environment, L);
    populate_random(environment, L);
    register_list_stats(L, "ll");
    register_list_stats(L, "llcompat");
    register_list_text(L, "ll");
    register_list_text(L, "llcompat");
    lua_pushcfunction(L, capture_print, "capture_print");
    lua_setglobal(L, "print");
    register_pure(L, "ll");
    register_scene(L, "ll");
    register_iw(L);
    register_scene(L, "iw");
    populate_json(L);
    populate_colour(environment, L);
    register_formatstrings(L);
    populate_list_sort(L);
    register_ossl(L);
    register_regex(L);
    // Replaces the four `osAES` placeholders `register_ossl` wrote (Q353).
    register_pure(L, "ossl");
    // The scene-call entries the patched compiler imports from `ossl` under
    // their full names (D167): Q530's six inertia calls, Q531's four
    // engine-identity and volume detect calls (P4.G18.2), Q546's three
    // creation stamps and `osGetPSTWallclock`, and Q535's six inventory-name
    // getters (P4.G19.1). They replace the placeholders `register_ossl`
    // wrote the way the pure ones do, and a script the region did not start
    // on a part is refused by the Rust entry with its own text, so the
    // registration is the same here as it is on `ll` (D181). The frame
    // thread answers them (D39), like the `ll` scene calls registered above.
    register_scene(L, "ossl");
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
// Test-only conformance host (P4.28a1, P4.28a4, P4.28a5).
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
// headers of the pinned tree (VM/include), not test files. They carry the
// P4.28a4 Lyieldable and llparticle cases' and the P4.28a5
// ruleset_builder_collection case's test-only code below.
#include "llruleset_builder.h"
#include "lyieldablemacros.h"

// The pinned macros read the thread's status field directly, `(L)->status`,
// which needs the complete lua_State of the VM-internal lstate.h
// (SLConformance.test.cpp 26). The shim does not include VM internals, so
// the four status-touching macros are redefined below to read the same
// field through the engine's public lua_status (lua.h 363, whose body is
// `return L->status;`, lapi.cpp 1348-1351). Every other line of the four
// bodies is the pinned header's own. The closures copied below call the
// macros by name and are the pinned bodies apart from the exceptions
// each closure's own comment lists — the checked 32-bit arithmetic in the
// accumulations, the loop increment and the range end, and, in the
// recursive helper, the per-chain count check and the run-wide live-frame
// guard.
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
// gives a no-limit script the host's corpus limit at instantiation. The
// engine's public setMemoryLimit only lowers (it refuses a value above the
// current limit, Script.cpp 1163-1172), so the raised limit is the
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

// The two OoM cases run at the limit their pinned setup charged them
// (SLConformance.test.cpp 1213: Table Clone OoM at 200 bytes, 1251: Weak
// Table OoM at 48000), not at the corpus limit above: the bare VM installed
// its memoryLimitCallback against state->max_mem at exactly those values
// (1218, 1256), and here Script::memoryLimitCallback enforces the same
// values through the instantiation config, which the Script constructor
// takes directly (Script.cpp 118). The config path is also how a limit the
// public setMemoryLimit would refuse gets in: Table Clone OoM's charged
// bytecode is past 200 bytes (Script.cpp 1163-1172 refuses the value), but
// the callback only compares during the run. At those limits the cases
// produce the bare VM's own results: Table Clone OoM's refused clone is
// caught by the script's pcall and it returns OK, and Weak Table OoM's
// second fill is refused with nothing to catch it and it faults "not enough
// memory". Raising a limit to avoid either result would test a regime the
// pin never ran.
const int kTableCloneOomMemoryLimit = 200;
const int kWeakTableOomMemoryLimit = 48000;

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
// P4.28a5: the memory cases.
//
// Memory hygiene (1823) registers nothing: its pinned TEST_CASE passes no
// setup, and the row copies no C function for it. The two OoM cases
// (Table Clone OoM 1209, Weak Table OoM 1245) each register change_memcat
// (1215-1216, 1253-1254). Their rest of setup is not copied: max_mem
// (1213, 1251) is a RuntimeState field behind GL->userdata, which the shim
// does not set — each case's pinned limit travels instead through the
// instantiation config (kTableCloneOomMemoryLimit, kWeakTableOomMemoryLimit)
// — and the bare VM's beforeallocate assignment (1218, 1256) installed its
// own callback where the Executor installs its (Script.cpp 174-181); here
// the shim's allocation callback around the resume loop enforces the
// configured limit with the engine's own accounting (ConformanceMemoryGuard
// below), the refusal landing on the allocating growth as the engine's
// memory error exactly as the bare VM's callback made it land. Neither the
// memory bound's initial-charge refusal nor its code-4 readout applies to
// the two cases: the breach is the case's expected observable (the entry's
// pinned_memory_regime below). The Weak Table OoM case's ScopedFastFlag
// SLuaEagerWeakClear (1247) is not copied: the engine's default is false
// (the flag is declared with a false default at
// lgctraverse.cpp 24 and nothing in the library sets it), and flag-off is
// the regime the case faults in at its pinned 48000-byte limit — the
// script's own comment names it ("Before eager weak clearing this OOMs on
// the second fill"). Table Clone OoM's refused clone is caught by the
// script's pcall, so at its pinned 200-byte limit it returns OK, the bare
// VM's own result. ruleset_builder_collection (1870) calls
// slua_ruleset_fix_names (1886) and registers ruleset_apply and
// ruleset_serialize_rel (1892-1897, 1900-1905) through registerRulesetTestFn
// (1829-1834) over the synthetic descriptor table (1872-1883). Its
// REQUIRE(isfixed(gcvalue(luaA_toobject(...)))) (1888) is not copied,
// because it reads VM internals.
// ---------------------------------------------------------------------------

// change_memcat, 1215 and 1253, copied as shipped. It moves the thread's
// active memory category, so the allocations after it bill to that category
// and the memory limit sees only the user-memcat ones (lmem.cpp 658).
int conformance_change_memcat(lua_State *L) {
    lua_setmemcat(L, luaL_checkinteger(L, 1));
    return 0;
}

// The synthetic descriptor table and its def, 1872-1883. The def is built
// once and lives for the process, as the header asks (llruleset_builder.h:
// "Caller owns the returned pointer (process lifetime expected)"). The
// descriptor names are string literals, whose storage the header requires.
const RulesetBuilderDef *conformance_collection_def() {
    static const RulesetParamDescriptor kDescs[] = {
        // Synthetic descriptor table exercising the two collection semantics.
        // tag 5: 'C' string-csv   (like PRIM_MEDIA_WHITELIST)
        // tag 7: 'M' string-map   (like HTTP_CUSTOM_HEADER)
        // tag 9: 's' plain string (control: must be unaffected)
        {"whitelist", 'C', 5},
        {"custom_headers", 'M', 7},
        {"label", 's', 9},
    };
    static RulesetBuilderDef *s_def =
        ruleset_builder_def_build(kDescs, sizeof(kDescs) / sizeof(kDescs[0]));
    return s_def;
}

// The ruleset_apply body, 1892-1897, copied as shipped: coerce params
// (dict->list if needed) and return them.
int conformance_ruleset_apply(lua_State *L) {
    const auto *def = (const RulesetBuilderDef *)lua_tolightuserdata(L, lua_upvalueindex(1));
    slua_ruleset_coerce(L, 1, def);
    lua_settop(L, 1);
    return 1;
}

// The ruleset_serialize_rel body, 1900-1905, copied as shipped: serialize
// through a relative index.
int conformance_ruleset_serialize_rel(lua_State *L) {
    const auto *def = (const RulesetBuilderDef *)lua_tolightuserdata(L, lua_upvalueindex(1));
    lua_pushvalue(L, 1);
    slua_ruleset_serialize(L, -1, def);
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
// (1829-1834, 1837-1867). The interrupt-between-handlers case (1161) and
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
// and `+` on int32_t (SLConformance.test.cpp 1378-1431, 1433-1470,
// 1472-1509 and 1511-1553):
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
// 1472-1509, copied as shipped except the accumulation, which the checked
// helper makes defined (P4.28a4 third re-review).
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
// 1511-1553, copied as shipped except the accumulation, which the checked
// helper makes defined, and the depth bound the function above adds: the
// per-chain count at the read, and the run-wide live-frame guard the
// frame carries (P4.28a4 third re-review self-review; the nested-chain
// budget and the per-frame release are the fix-check review's).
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
// 1829-1834, copied as shipped. This is the one copy: the P4.28a5
// ruleset_builder_collection case's registrations go through it too.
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

// The two OoM cases (P4.28a5): the conformance environment plus
// change_memcat, the one registration each pinned setup makes that this
// shim copies (1215-1216, 1253-1254). The case's pinned memory limit
// travels through the instantiation config (the entry's switch sets it),
// and the allocation callback's refusals land on the allocating growth as
// the engine's memory error, as the bare VM's made them land (1218, 1256).
void populate_conformance_oom(IEnvironment &environment, lua_State *L) {
    populate_conformance_values(environment, L);
    lua_pushcfunction(L, conformance_change_memcat, "change_memcat");
    lua_setglobal(L, "change_memcat");
}

// ruleset_builder_collection (P4.28a5): the conformance environment, the
// def's names interned and fixed while the base state is still being set up
// (the header asks for the call during VM setup, before
// lua_fixallcollectable, and openVM's sandbox and fixing run after this
// callback), then the two test functions (1886, 1892-1897, 1900-1905),
// through the same registerRulesetTestFn port the llparticle case uses.
void populate_conformance_ruleset(IEnvironment &environment, lua_State *L) {
    populate_conformance_values(environment, L);
    const RulesetBuilderDef *def = conformance_collection_def();
    slua_ruleset_fix_names(L, def);
    register_ruleset_test_fn(L, "ruleset_apply", conformance_ruleset_apply, def);
    register_ruleset_test_fn(L, "ruleset_serialize_rel", conformance_ruleset_serialize_rel, def);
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
        conformance_case > FERROAN_CONFORMANCE_CASE_RULESET_BUILDER_COLLECTION) {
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
        // The case selects the test-only registrations its pinned setup
        // makes (P4.28a4, P4.28a5), and the memory limit its pinned setup
        // charged: the two OoM cases run at their own pinned limits
        // (1213, 1251), every other case at the corpus limit. Memory
        // hygiene's pinned TEST_CASE passes no setup, so it runs on the
        // values environment: the row copies no C function for it, and
        // everything it reads — ll.GetUsedMemory from the luaopen_ll
        // testing helpers, the base and coroutine libraries — the
        // environment already carries.
        int memory_limit = kConformanceMemoryLimit;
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
        case FERROAN_CONFORMANCE_CASE_VALUE:
        case FERROAN_CONFORMANCE_CASE_MEMORY_HYGIENE:
            callbacks.populateEnvironment = populate_conformance_values;
            break;
        case FERROAN_CONFORMANCE_CASE_TABLE_CLONE_OOM:
            callbacks.populateEnvironment = populate_conformance_oom;
            memory_limit = kTableCloneOomMemoryLimit;
            break;
        case FERROAN_CONFORMANCE_CASE_WEAK_TABLE_OOM:
            callbacks.populateEnvironment = populate_conformance_oom;
            memory_limit = kWeakTableOomMemoryLimit;
            break;
        case FERROAN_CONFORMANCE_CASE_RULESET_BUILDER_COLLECTION:
            callbacks.populateEnvironment = populate_conformance_ruleset;
            break;
        default:
            // Every in-range value is listed above. A value landing here
            // means the case defines and this switch have drifted apart,
            // and running the script under another case's environment is
            // worse than refusing it: the OoM environment is a superset of
            // the values one, so a script can return its expected result
            // under the wrong environment and the drift stays silent. The
            // text differs from the entry's range check above, which
            // refuses a caller's out-of-range value before this try block:
            // this arm guards internal drift, and the shared text would
            // leave the range check untested — deleting it would let a
            // refused value reach init_builtins and the compile first and
            // still read the same.
            write_cstr(err, err_cap, "unwired conformance case");
            return 1;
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
        script_config.memoryLimit = memory_limit;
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
        // The two OoM cases (P4.28a5) run at the memory limit their pinned
        // setup charged (1213, 1251), under the bare VM's own regime: the
        // allocation callback refuses the allocating growth the way the
        // bare VM's memoryLimitCallback refused it (1218, 1256), and the
        // refusal lands on the script as the engine's memory error — Table
        // Clone OoM's pcall catches it and the case passes with its OK,
        // Weak Table OoM's second fill faults with it. Neither the guard's
        // initial-charge refusal nor the bound's code-4 readout below
        // applies: Table Clone OoM's loaded chunk already sits past its
        // 200-byte charge, and a breach in these cases is the case's
        // expected observable, not a host-limit hit. Every other case runs
        // at the corpus limit under the host bound's own reporting.
        const bool pinned_memory_regime =
            conformance_case == FERROAN_CONFORMANCE_CASE_TABLE_CLONE_OOM ||
            conformance_case == FERROAN_CONFORMANCE_CASE_WEAK_TABLE_OOM;
        {
            ConformanceMemoryGuard memory_guard(handler, script.get(), *image);
            ConformanceDeadlineGuard guard(handler);
            // The guard's initial charge check runs before the first resume
            // (P4.28a4 third re-review): a run whose loaded chunk already
            // sits above the bound is refused without resuming, and the
            // breach reports below with the code the callback's refusals
            // use. The two OoM cases resume regardless (pinned_memory_regime
            // above): the bare VM's callback compared only during the run,
            // and a pinned limit the charged bytecode sits past is the
            // regime those cases were recorded in.
            if (!memory_guard.breached() || pinned_memory_regime) {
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
        if (memory_breached && !pinned_memory_regime) {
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
            // set. The two OoM cases are the exception (pinned_memory_regime
            // above): their refusal is the case's expected observable —
            // caught by the script's pcall in Table Clone OoM, the run's
            // fault in Weak Table OoM — and no host-limit readout applies to
            // them.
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

// llTakeControls (LSLSystemAPI.cs 3420-3442): the mask check first. With the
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
