// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Console-render probe for the Q633 console test's literals — a fixture of
// measurement, not an oracle input: nothing builds this file and no gate runs
// it. Run it from the repository root with the .NET 10 SDK:
//
//     dotnet run fixtures/bot-persistence/console-render-probe.cs
//
// It runs the pin's console format expressions verbatim —
// Source/OpenSim.Region.OptionalModules/World/NPC/BotManager.cs (Tranquillity,
// MPL-2.0), HandleListPersistentBots (1836–1867): the count header 1851, the
// column header 1852–1853, the 140-dash rule 1854, the expiry and position
// fields 1858–1861 and the row 1863–1865 — at Pin10
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a, with the values
// crates/ferroan-scene/src/bot.rs's the_console_commands_render_the_pins_lines
// feeds the port. Each line prints between the >> and << markers; the literals
// in that test are the marker contents transcribed unchanged, so a pin move or
// a runtime change regenerates them here and the test's exact asserts follow.
// The F0 tie rounding the test relies on (128.5f.ToString("F0") is "128", ties
// to even) is the runtime's own answer here. The culture is pinned to invariant
// so the digits and separators are the ASCII the literals carry.
using System.Globalization;

CultureInfo.CurrentCulture = CultureInfo.InvariantCulture;

string BotID = "00000632-0000-4000-8000-000000b00001";
string OwnerID = "00000632-0000-4000-8000-000000c00001";
string BotFirstName = "Bot";
string BotLastName = "Resident";
DateTime? Expires = new DateTime(2026, 3, 4, 5, 6, 0, DateTimeKind.Utc);

void Emit(string label, float x, float y, float z, DateTime? expires)
{
    // 1858–1860.
    string expiresText = expires.HasValue
        ? expires.Value.ToString("yyyy-MM-dd HH:mm")
        : "never";
    // 1861.
    string pos = $"<{x:F0},{y:F0},{z:F0}>";
    // 1863–1865; the pin splits the row across two interpolated strings,
    // which concatenate to one string at run time.
    string row = $"{BotID,-38} {BotFirstName + " " + BotLastName,-25} " +
        $"{OwnerID,-38} {pos,-20} {expiresText}";
    Console.WriteLine($"ROW[{label}]>>{row}<<");
}

// 1851, with the test's single bot.
Console.WriteLine($"LINE[0]>>{$"Active persistent bots: 1"}<<");
// 1852–1853.
Console.WriteLine($"LINE[1]>>{$"{"Bot ID",-38} {"Name",-25} {"Owner",-38} {"Position",-20} {"Expires"}"}<<");
// 1854.
Console.WriteLine($"LINE[2]>>{new string('-', 140)}<<");
Emit("main", 128.0f, 256.0f, 300.0f, Expires);
Emit("tie", 128.5f, 2.5f, 0.5f, Expires);
Emit("never", 128.0f, 256.0f, 300.0f, null);