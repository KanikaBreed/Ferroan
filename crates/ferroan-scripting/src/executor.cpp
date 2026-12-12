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

/// The argument block, mirroring `FerroanPureArgs` in executor.rs. Up to
/// four string arguments and up to two integer arguments, in call order
/// within each kind; the function id says which slots the call uses. Q344
/// raised the string count from three to four for `llVerifyRSA`, which takes
/// `(data, signature, publicKeyPem, algorithm)`.
struct FerroanPureArgs {
    const uint8_t *str[4];
    size_t str_len[4];
    int32_t str_count;
    int32_t ints[2];
    int32_t int_count;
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
// print records below, the hash family's digest inputs and the shout text
// (Q590) — must not carry it: each such encoding becomes U+FFFD, the byte
// .NET's UTF-8 encoder writes for a lone surrogate, so the recorded chat,
// print, digest and shout bytes match the pin's. A high surrogate immediately
// followed by a low one is the second departure and the seventh self-review
// round of 11 December found it here too: the pin's VM holds an LSL string as
// a .NET string and concatenates with .NET's + (`Op_Concat`,
// Interpreter.Actions.cs 1747-1756), so the pair is one valid pair and the
// encoder writes its four bytes, while the engine hands the two units'
// three-byte encodings over. The pair is joined into those four bytes, the
// way `pin_data_bytes` in `functions/rsa.rs` joins it before hashing. The
// conversion never grows — three bytes to three for a lone unit, six to four
// for a joined pair — so the caps above are unchanged, and no recording says
// a pair, so no recorded byte moves.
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

// Calls one Rust entry and pushes the result. A throw, an internal error, a
// shout or a kill each leave their own way: a throw or an internal error
// raises a Lua error, which stops the script the way the pin's kill stops
// it; a shout speaks its text and answers the empty string with the script
// going on; a kill marks the fault as the pin's TerminateWithError stop. The
// string block is freed after the push copied its bytes - on the push's
// success and on the VM's refusal of it both - so the Lua string owns its
// own copy and nothing Rust-owned outlives the call; a block is never even
// allocated before the protected call is in place.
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
        luaL_error(L, "%s", err);
        return 0;
    }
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

/// One element of a scene list, mirroring `FerroanSceneElement` in
/// executor.rs. `kind` is the engine's own `LSLIType` number; a list
/// element's children are the `child_span` slots that follow it in preorder,
/// `child_count` of them. The text pointers are the VM's for the duration of
/// the call, as the pure path's string slots are.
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
    int32_t ints[4];
    int32_t int_count;
    float floats[2];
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
};

/// The status codes `ferroan_scene_call` returns, matching `SCENE_*` in
/// executor.rs. A throw or an internal error carries its text in `err`.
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
/// after the push copied its bytes.
int32_t ferroan_scene_call(int32_t func, const FerroanSceneArgs *args,
                           FerroanSceneResult *result, char *err, size_t err_cap);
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

// The text and integer readers are the pure path's own (`pure_string`,
// `pure_int`): the same chunk cap and the same refusal shape. The key
// reader takes the engine's key object as its text — `luaSL_checkuuid`
// answers a UUID userdata's string, and the length it does not report is
// the NUL-terminated text's own — and refuses a key past the cap on its
// limit id before it raises. No binding carries a key argument today, and
// this reader has no caller; note that `luaSL_checkuuid` answers a
// compressed key's 16 binary bytes, which `strlen` truncates at the first
// zero byte — the walk's LST_KEY arm below renders those as the canonical
// UUID text instead, and the first binding to carry a key argument owes
// it the same rendering (a nil or leading-zero key must not cross as the
// empty key `(key)""` is).
const uint8_t *scene_key(lua_State *L, int idx, size_t *len) {
    bool compressed = false;
    const char *text = luaSL_checkuuid(L, idx, &compressed);
    size_t text_len = std::strlen(text);
    if (text_len > FERROAN_SCENE_KEY_BYTES) {
        ferroan_scene_key_refuse(text_len);
        luaL_error(L, "scene function: argument %d is not a usable key", idx);
    }
    *len = text_len;
    return reinterpret_cast<const uint8_t *>(text);
}

float scene_float(lua_State *L, int idx) {
    int is_number = 0;
    double value = lua_tonumberx(L, idx, &is_number);
    if (is_number == 0) {
        luaL_error(L, "scene function: argument %d is not a number", idx);
    }
    return static_cast<float>(value);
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
// - the raises this file controls — `scene_list_refuse`, `scene_invoke`'s
//   push-refusal re-raise and its throw/internal raise — drain the registry
//   before raising, freeing every registered arena's buffer. A later
//   argument's refusal therefore frees an earlier argument's built arena
//   too (D181's first surface).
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
// The arena carries the walk's elements and the bytes the walk renders for
// them: a compressed key's canonical UUID text, whose pointer an element
// carries and the Rust side reads during `scene_invoke`, so it must outlive
// the walk. The deque keeps every rendered byte's address stable across
// later renders — a vector's reallocation would move the buffer out from
// under an element already written.
struct SceneArena {
    std::vector<FerroanSceneElement> elements;
    std::deque<uint8_t> texts;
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

size_t walk_scene_list(lua_State *L, int idx, SceneArena &arena,
                       uint64_t *entries, uint64_t *text, int depth) {
    std::vector<FerroanSceneElement> &out = arena.elements;
    int len = lua_objlen(L, idx);
    if (len < 0) {
        scene_list_refuse(L, "scene function: the list argument is past the index cap");
    }
    if (lua_checkstack(L, 4) == 0) {
        scene_list_refuse(L, "scene function: the list argument is past the stack");
    }
    size_t span = 0;
    for (int i = 0; i < len; i++) {
        lua_rawgeti(L, idx, i + 1);
        uint8_t type = luaSL_lsl_type(L, -1);
        *entries += 1;
        if (!ferroan_scene_charge(*entries, *text, depth)) {
            lua_pop(L, 1);
            scene_list_refuse(L, "scene function: the list argument is past its budget");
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
                scene_list_refuse(L, "scene function: the list argument is past its budget");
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
            // A compressed key crosses as its canonical UUID text, rendered
            // into the arena whose deque keeps the address stable; an
            // uncompressed key crosses as its own string, the VM's for the
            // call — `(key)""` is that empty string, the clear.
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
                scene_list_refuse(L, "scene function: the list argument is past its budget");
            }
            if (compressed) {
                size_t first = arena.texts.size();
                arena.texts.insert(arena.texts.end(), rendered, rendered + crossed_len);
                crossed = &arena.texts[first];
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
                scene_list_refuse(L, "scene function: the list argument is past its budget");
            }
            int child_count = lua_objlen(L, -1);
            if (child_count < 0) {
                lua_pop(L, 1);
                scene_list_refuse(L, "scene function: the list argument is past the index cap");
            }
            int top = lua_gettop(L);
            child_span = static_cast<int>(walk_scene_list(L, top, arena, entries, text, depth + 1));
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
            scene_list_refuse(L, "scene function: the list argument carries a value with no LSL type");
        }
        lua_pop(L, 1);
        span += 1 + (type == static_cast<uint8_t>(LSLIType::LST_LIST) ? child_span : 0);
    }
    return span;
}

void scene_list(lua_State *L, int idx, FerroanSceneArgs &args, int slot, SceneArena &arena) {
    if (slot < 0 || slot >= 2) {
        luaL_error(L, "scene function: list slot %d is past the block", slot);
    }
    if (lua_type(L, idx) != LUA_TTABLE) {
        luaL_error(L, "scene function: argument %d is not a list", idx);
    }
    uint64_t entries = 0;
    uint64_t text = 0;
    size_t tops = static_cast<size_t>(lua_objlen(L, idx));
    size_t slots = walk_scene_list(L, idx, arena, &entries, &text, 0);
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
    int32_t status = ferroan_scene_call(func, &args, &result, err, sizeof(err));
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
    default:
        // THROW and INTERNAL: the script dies with the text. The slot
        // carries no block on these statuses; the free is the shape's
        // defense, as it is a no-op there. The drain covers a list
        // argument's arena the raise would otherwise cross.
        ferroan_scene_free_result(&result);
        scene_arena_drain();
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

// The format row's kill marker (Q348): the text of the last pin throw a
// bound format body raised on this thread — the gate's denial
// (`OsslGate.cs` 121-128) or the composite format's `FormatException`
// message. The text is the signal and the payload the way `t_ossl_denial`
// is for the placeholder's kill: every producer of these texts is a kill,
// so a later Unknown fault whose text equals the last one is that kill's
// own producer again. The binding sets it beside `setFault`, before the
// raise.
thread_local std::string t_format_kill;

// `t_host_kill` is declared above `pure_invoke`, which sets it on the `osAES`
// kill (Q353); `handler_killed` below reads it back off the fault beside the
// divide-by-zero constant and the gate denial.
bool handler_killed(Script *script) {
    if (script == nullptr || script->getFaultKind() != Luau::Executor::FaultKind::Unknown) {
        return false;
    }
    const auto &fault = script->getFaultString();
    return fault == kModPowDivideByZero || (!t_ossl_denial.empty() && fault == t_ossl_denial) ||
           (!t_format_kill.empty() && fault == t_format_kill) ||
           (!t_host_kill.empty() && fault == t_host_kill);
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
// the four `iw` functions of P4.F1.7 and the three local-time functions of
// P4.G27.11, each under two keys: the cut name SLua scripts call
// (`iw.ReverseString`, `iw.FormatTime`), and the full name the patched LSL
// compiler imports (`iw.iwReverseString`, `iw.iwFormatTime`, D167), so an
// LSL call reaches the body and not register_ossl's placeholder.
// `SubStringIndex` is the same arity-dispatch entry the `ll` table carries.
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
    say_on_debug_channel(L, text.c_str());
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

// A script run here sees the memory functions, the pure string functions of
// P4.F1.7, the F1.2, F1.3, F1.5, F1.6, F1.9 and structural list families and the five JSON functions
// of P4.F2.6 and P4.F2.7 (Q360, Q361) too, so LSL `llGetMemoryLimit` and SLua
// `ll.GetMemoryLimit` work beside `Say`, `GetRegionFPS` and
// `GetRegionTimeDilation`, and every JSON function and the hashes work beside
// them all. The pure string functions join on `ll` for the LSL scripts and on
// `iw` for the SLua ones. The scene-call bindings join on `ll` in all three
// environments (Q432c): a script the region did not start on a part is
// refused by the Rust entry with its own text, so the registration is the
// same everywhere and the refusal is where the difference reads.
void populate_say(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    register_say(L, "ll");
    register_say(L, "llcompat");
    register_pure(L, "ll");
    register_scene(L, "ll");
    register_iw(L);
    populate_intconv(environment, L);
    populate_vector(environment, L);
    populate_game_control(environment, L);
    populate_json(L);
    populate_listedit(environment, L);
    populate_hashes(environment, L);
    populate_colour(environment, L);
    register_formatstrings(L);
    populate_random(environment, L);
    register_ossl(L);
    // Replaces the four `osAES` placeholders `register_ossl` wrote (Q353).
    register_pure(L, "ossl");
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
    // manager hands the lowest free handle (PhloxListenManager Add); without
    // removal this counter is that handle. The filters, caps and rate are
    // the listen row's (P4.7's manager, P4.F3.3's builtins); this binding
    // records the registration only, so the recording's script runs.
    int32_t listen_handles = 0;
    // The events this drive ran to completion, as ran-event codes, in order:
    // the recording's event trace. At most one per slice, so at most
    // FERROAN_EXECUTOR_RAN_EVENTS.
    std::vector<int> ran;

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
        timer_requested = false;
        ran.clear();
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
    default: return 0;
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
    }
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

// llListen (P4.6's seam for the recording's script): the registration, the
// handle, and nothing else. The pin's llListen hands the registration to the
// listen manager and returns the lowest free handle
// (LSLSystemAPI.cs, PhloxListenManager Add); the filters, the caps, the rate
// and the self-mute are P4.7's (Q241's manager, Q366's builtins). This
// binding exists so `timers.lsl` runs: the recording's drives are posted to
// the session the way the region's chat delivery would post them once the
// wiring rows land.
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
    int32_t handle = record->listen_handles;
    if (handle < std::numeric_limits<int32_t>::max()) {
        record->listen_handles = handle + 1;
        handle += 1;
    }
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

// A region-start script sees the say pair, the sleep binding, the memory
// functions, the region clock pair, the P4.F1.7 string bindings, the F1.2,
// F1.3, F1.5, F1.6, F1.9 and structural list families, the five JSON functions of P4.F2.6 and
// P4.F2.7 and the scene-call bindings of Q432c — the same bindings the
// default-script run installs beside the sleep — plus the timer row's two
// bindings the region-start environment adds and the service-call lane's
// host functions. The scene calls are the only ones this environment
// answers from the region frame: the start's session carries its part
// (D39), so a `state_entry` that reads or writes scene state is answered
// here. The region start is the production path for a loaded prim's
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
    register_pure(L, "ll");
    register_scene(L, "ll");
    register_iw(L);
    register_start_timer(L, "ll");
    register_start_timer(L, "llcompat");
    populate_intconv(environment, L);
    populate_vector(environment, L);
    populate_game_control(environment, L);
    populate_json(L);
    populate_listedit(environment, L);
    populate_hashes(environment, L);
    populate_colour(environment, L);
    register_formatstrings(L);
    populate_random(environment, L);
    register_ossl(L);
    // Replaces the four `osAES` placeholders `register_ossl` wrote (Q353).
    register_pure(L, "ossl");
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
    // A kill marker from an earlier drive does not carry over: this drive's
    // `handler_killed` reads only a kill this drive raised (Q353).
    t_host_kill.clear();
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
            } else if (head.kind != FERROAN_HEAD_NONE) {
                // The posted event: the fired timer's TIMER or the region's
                // LISTEN (P4.6). A timer request recorded during this drive
                // already removed it — SetTimer's RemovePendingTimerEvent
                // (PhloxExecutionScheduler.cs 1248) runs while the handler
                // is in flight, before this delivery point — and a state
                // without the handler drops it, as the pin's delivery does
                // (ProcessEventQueue's FindEventHandler null, 1811).
                if (head.kind == FERROAN_HEAD_TIMER && session.record.timer_requested) {
                    out.head_outcome = FERROAN_HEAD_REPLACED;
                    // The drive ends only when nothing is left: a dataserver
                    // event a lane answer queued still waits (P4.21).
                    out.finished = session.record.lane_events.empty();
                    return 0;
                }
                const uint64_t bit = head.kind == FERROAN_HEAD_TIMER
                                         ? Luau::LSLEventBit::Timer
                                         : Luau::LSLEventBit::Listen;
                if ((script->getEventHandlers() & bit) == 0) {
                    out.head_outcome = FERROAN_HEAD_DROPPED;
                    out.finished = session.record.lane_events.empty();
                    return 0;
                }
                event = head.kind == FERROAN_HEAD_TIMER ? Luau::LSLEvent::Timer
                                                        : Luau::LSLEvent::Listen;
                out.head_outcome = FERROAN_HEAD_DELIVERED;
                head.kind = FERROAN_HEAD_NONE;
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
            if (event == Luau::LSLEvent::StateExit || event == Luau::LSLEvent::StateEntry ||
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
        }
        RunWindow window(*script, kRegionStartQuanta);
        RunResult result;
        if (event == Luau::LSLEvent::Changed) {
            result = script->callEventHandler(event, push_start_change, &session.change);
        } else if (event == Luau::LSLEvent::Listen) {
            result = script->callEventHandler(event, push_listen_args, &head);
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
            // The completed event joins this drive's ran list, in order, as
            // the recording's event trace. A resumed handler keeps the event
            // it started, so its completion lands on the drive that finished
            // it (Phlox's completion callback, ProcessEventQueue).
            session.record.ran.push_back(ran_code(session.last_event));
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
               (session.changed_owed && session.has_changed) || head.kind != FERROAN_HEAD_NONE ||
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
    // The pin shouts its .NET string's chat encoding: ShoutError's
    // CapChatBytes UTF-8-encodes the detail (1573-1582), so a lone half it
    // carries leaves as U+FFFD's EF BF BD here too, the way the say and
    // print records do (Q590). The conversion is length-preserving, so the
    // cap below cuts the same bytes at the same place.
    std::string text =
        cap_chat_bytes("Script error: " + strict_utf8_text(detail.data(), detail.size()));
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
                                                       int run, float sim_fps, float time_dilation,
                                                       uint8_t *says, size_t says_cap, size_t *says_len,
                                                       int *truncated, int *trunc_says, int *trunc_bytes,
                                                       size_t *trunc_observed, int *queued_state_entry,
                                                       int *queued_changed, int *ran_state_entry,
                                                       int *ran_changed, float *sleep, int *finished,
                                                       int *killed, int *timer_requested,
                                                       double *timer_seconds, int *ran_count,
                                                       int *ran_kinds, int *compile_refused,
                                                       int *lane_parked, char *err, size_t err_cap) {
    if (says_len == nullptr || truncated == nullptr || trunc_says == nullptr || trunc_bytes == nullptr ||
        trunc_observed == nullptr || queued_state_entry == nullptr || queued_changed == nullptr ||
        ran_state_entry == nullptr || ran_changed == nullptr || sleep == nullptr || finished == nullptr ||
        killed == nullptr || timer_requested == nullptr || timer_seconds == nullptr ||
        ran_count == nullptr || ran_kinds == nullptr || compile_refused == nullptr ||
        lane_parked == nullptr) {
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
    *timer_requested = 0;
    *timer_seconds = 0.0;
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
            // The open drive is handed no posted head: a fresh start's queue
            // is the engine's own pending bits.
            HeadEvent head;
            int code = drive_region_start(*session, head, out, err, err_cap);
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
        *timer_requested = session->record.timer_requested ? 1 : 0;
        *timer_seconds = session->record.timer_seconds;
        copy_ran(session->record.ran, ran_count, ran_kinds);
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
                                                char *err, size_t err_cap) {
    if (handle == nullptr || says_len == nullptr || truncated == nullptr || trunc_says == nullptr ||
        trunc_bytes == nullptr || trunc_observed == nullptr || queued_state_entry == nullptr ||
        queued_changed == nullptr || ran_state_entry == nullptr || ran_changed == nullptr ||
        sleep == nullptr || finished == nullptr || head_outcome == nullptr ||
        timer_requested == nullptr || timer_seconds == nullptr || ran_count == nullptr ||
        ran_kinds == nullptr || lane_parked == nullptr) {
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
    *head_outcome = FERROAN_HEAD_STAYS;
    *timer_requested = 0;
    *timer_seconds = 0.0;
    // *ran_count is not zeroed here: it arrives as the caller's array
    // capacity, and copy_ran writes the count written back over it.
    // The posted head is the boundary's input: its kind and lengths are
    // checked here, before anything copies or keeps them. The Rust side has
    // already refused a longer name or message and reported it under
    // script.chat-name / script.chat-bytes; these are the same caps at the
    // C boundary.
    HeadEvent head;
    head.kind = head_kind;
    head.channel = head_channel;
    head.name = head_name;
    head.name_len = head_name_len;
    head.key = head_key;
    head.message = head_message;
    head.message_len = head_message_len;
    if (head_kind != FERROAN_HEAD_NONE && head_kind != FERROAN_HEAD_TIMER &&
        head_kind != FERROAN_HEAD_LISTEN) {
        write_cstr(err, err_cap, "unknown posted event kind");
        return 1;
    }
    if (head_kind == FERROAN_HEAD_LISTEN &&
        (head_name == nullptr || head_key == nullptr || head_message == nullptr ||
         head_name_len > FERROAN_EXECUTOR_POST_NAME_BYTES ||
         head_message_len > FERROAN_EXECUTOR_POST_MESSAGE_BYTES)) {
        write_cstr(err, err_cap, "posted listen event is not valid");
        return 1;
    }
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
        int code = drive_region_start(*session, head, out, err, err_cap);
        session->finished = out.finished;
        session->more = out.more;
        *head_outcome = out.head_outcome;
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
        *timer_requested = session->record.timer_requested ? 1 : 0;
        *timer_seconds = session->record.timer_seconds;
        copy_ran(session->record.ran, ran_count, ran_kinds);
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
    // The print record is read back as strict UTF-8, so a lone surrogate a
    // pure function handed here becomes U+FFFD, the byte the pin writes.
    record->text.append(strict_utf8_text(text, text_len));
    return 0;
}

// A quanta script sees the memory functions, the F1.2, F1.3, F1.5, F1.6, F1.9 and
// structural list families, the P4.F1.7 pure string bindings, the nine base64 and URL
// functions of P4.F1.8 and the five JSON functions of P4.F2.6 and
// P4.F2.7 (Q360, Q361), and the scene-call bindings of Q432c too: the
// scheduled scripts run the same functions on `ll` and the four `iw`
// names the default script's environment carries (populate_say) — the
// nine of P4.F1.8 installed by the generated `register_pure` below like
// the rest — resolve `ll.Floor`, `ll.VecMag`, `ll.Rot2Axis` and the rest
// the same way (Q336, Q337, Q339), and resolve every JSON getter and
// setter the same way. Both quanta entries (`ferroan_executor_run_quanta`
// and `ferroan_executor_quanta_open`, which the scheduled
// `begin_script`/`resume_script` sessions build on) cover the scheduled
// entry from this one install. The say functions stay out: the quanta host
// context is the print record, not the say record `ll.Say` reads, and the
// hash family's shout path drops there the same way — a quanta script has
// no chat to shout into. A scene call there is refused with the entry's own
// text: a scheduled session has no part to answer from.
// The quanta environment is SLua's, so the list family lands in
// `llcompat`, the compat table.
void populate_print(IEnvironment &environment, lua_State *L) {
    populate_memory(environment, L);
    populate_intconv(environment, L);
    populate_vector(environment, L);
    populate_listedit(environment, L);
    populate_game_control(environment, L);
    populate_hashes(environment, L);
    populate_random(environment, L);
    lua_pushcfunction(L, capture_print, "capture_print");
    lua_setglobal(L, "print");
    register_pure(L, "ll");
    register_scene(L, "ll");
    register_iw(L);
    populate_json(L);
    populate_colour(environment, L);
    register_formatstrings(L);
    register_ossl(L);
    // Replaces the four `osAES` placeholders `register_ossl` wrote (Q353).
    register_pure(L, "ossl");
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
