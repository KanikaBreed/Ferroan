// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// bot.txt: Q548's `bot` table routing recording (P4.G26.0), the pin's Phlox
// compiler's verdict and nothing else. The row routes the 58 declared `bot*`
// names to the SLua `bot` table and binds no body, so what the recording holds
// is whether the pin's compiler accepts one call of each declared signature:
// the 58 signatures of Defaults.cs RawMethods in table order, each one call
// with an argument of every declared parameter type and the answer assigned to
// a variable of the declared return type, then the cases a wrong routing or a
// wrong declaration would answer differently. bot-cases.txt holds the same
// case names and bodies, tab separated, which the Rust replay reads, and
// bot.sha256 is the SHA-256 of bot.txt alone, which the tool writes beside
// every set (Q432).
//
// There is no harness section and no runtime answer here. PhloxCompiler.Compile
// takes a listener and a template path it stores but never reads, so a compile
// needs no scene, no region and no disk. The pin's `bot*` bodies answer through
// IBotManager (LSLSystemAPI.cs 18558 onward), which is Phase 5 (P5.45 to
// P5.47c), and Ferroan answers every declared name with the OSSL row's
// placeholder until Q549 to Q556 bind each body, so a runtime recording would
// compare two different things. What the pin's compiler says of a call is the
// row's pass rule.

namespace Ferroan.ScriptOracle;

internal static partial class Program
{
    private sealed class BotSet : RecordingSet
    {
        public override string Name => "bot";

        public override string Record(string revision, bool yengine) => RunBot(revision);

        public override IEnumerable<(string Name, string Text)> Inputs =>
            new[] { ("bot-cases.txt", BotCompileText()) };
    }

    // One call of each declared `bot*` signature, in Defaults.cs RawMethods
    // order, then the discriminating cases.
    private static readonly (string Name, string Body)[] BotCompileCases =
    {
        ("botCreateBot", "key v = botCreateBot(\"\", \"\", \"\", ZERO_VECTOR, 0);"),
        ("botAddTag", "botAddTag(NULL_KEY, \"\");"),
        ("botRemoveTag", "botRemoveTag(NULL_KEY, \"\");"),
        ("botGetBotsWithTag", "list v = botGetBotsWithTag(\"\");"),
        ("botRemoveBotsWithTag", "botRemoveBotsWithTag(\"\");"),
        ("botRemoveBot", "botRemoveBot(NULL_KEY);"),
        ("botPauseMovement", "botPauseMovement(NULL_KEY);"),
        ("botResumeMovement", "botResumeMovement(NULL_KEY);"),
        ("botWhisper", "botWhisper(NULL_KEY, 0, \"\");"),
        ("botSay", "botSay(NULL_KEY, 0, \"\");"),
        ("botShout", "botShout(NULL_KEY, 0, \"\");"),
        ("botStartTyping", "botStartTyping(NULL_KEY);"),
        ("botStopTyping", "botStopTyping(NULL_KEY);"),
        ("botSendInstantMessage", "botSendInstantMessage(NULL_KEY, NULL_KEY, \"\");"),
        ("botSitObject", "botSitObject(NULL_KEY, NULL_KEY);"),
        ("botStandUp", "botStandUp(NULL_KEY);"),
        ("botGetOwner", "key v = botGetOwner(\"\");"),
        ("botIsBot", "integer v = botIsBot(NULL_KEY);"),
        ("botTouchObject", "botTouchObject(NULL_KEY, NULL_KEY);"),
        ("botSetMovementSpeed", "botSetMovementSpeed(NULL_KEY, 0.0);"),
        ("botGetPos", "vector v = botGetPos(NULL_KEY);"),
        ("botGetName", "string v = botGetName(NULL_KEY);"),
        ("botStartAnimation", "botStartAnimation(NULL_KEY, \"\");"),
        ("botStopAnimation", "botStopAnimation(NULL_KEY, \"\");"),
        ("botTeleportTo", "botTeleportTo(NULL_KEY, ZERO_VECTOR);"),
        ("botChangeOwner", "botChangeOwner(NULL_KEY, NULL_KEY);"),
        ("botGetAllBotsInRegion", "list v = botGetAllBotsInRegion();"),
        ("botGetAllMyBotsInRegion", "list v = botGetAllMyBotsInRegion();"),
        ("botFollowAvatar", "integer v = botFollowAvatar(NULL_KEY, NULL_KEY, []);"),
        ("botStopMovement", "botStopMovement(NULL_KEY);"),
        ("botSetNavigationPoints", "botSetNavigationPoints(NULL_KEY, [], [], []);"),
        ("botRegisterForNavigationEvents", "botRegisterForNavigationEvents(NULL_KEY);"),
        ("botSetProfile", "botSetProfile(NULL_KEY, \"\", \"\", \"\", \"\", \"\", \"\");"),
        ("botSetRotation", "botSetRotation(NULL_KEY, ZERO_ROTATION);"),
        ("botGiveInventory", "botGiveInventory(NULL_KEY, NULL_KEY, \"\");"),
        ("botSensor", "botSensor(NULL_KEY, \"\", NULL_KEY, 0, 0.0, 0.0);"),
        ("botSensorRepeat", "botSensorRepeat(\"\", \"\", \"\", 0, 0.0, 0.0, 0.0);"),
        ("botSensorRemove", "botSensorRemove();"),
        ("botListen", "integer v = botListen(NULL_KEY, 0, \"\", NULL_KEY, \"\");"),
        ("botRegisterForCollisionEvents", "botRegisterForCollisionEvents(NULL_KEY);"),
        ("botDeregisterFromCollisionEvents", "botDeregisterFromCollisionEvents(NULL_KEY);"),
        ("botDeregisterFromNavigationEvents", "botDeregisterFromNavigationEvents(NULL_KEY);"),
        ("botSetOutfit", "botSetOutfit(\"\");"),
        ("botRemoveOutfit", "botRemoveOutfit(\"\");"),
        ("botChangeOutfit", "botChangeOutfit(NULL_KEY, \"\");"),
        ("botGetBotOutfits", "list v = botGetBotOutfits();"),
        ("botWanderWithin", "botWanderWithin(NULL_KEY, ZERO_VECTOR, 0.0, 0.0, []);"),
        ("botMessageLinked", "botMessageLinked(NULL_KEY, 0, \"\", NULL_KEY);"),
        ("botSetProfileParams", "botSetProfileParams(NULL_KEY, []);"),
        ("botGetProfileParams", "list v = botGetProfileParams(NULL_KEY, []);"),
        ("botSearchBotOutfits", "list v = botSearchBotOutfits(\"\", 0, 0, 0);"),
        ("botHasTag", "integer v = botHasTag(NULL_KEY, \"\");"),
        ("botGetBotTags", "list v = botGetBotTags(NULL_KEY);"),
        ("botSetPersistent", "integer v = botSetPersistent(\"\", 0);"),
        ("botRemovePersistent", "integer v = botRemovePersistent(\"\");"),
        ("botIsPersistent", "integer v = botIsPersistent(\"\");"),
        ("botGetPersistentData", "string v = botGetPersistentData(\"\", \"\");"),
        ("botSetPersistentData", "integer v = botSetPersistentData(\"\", \"\", \"\");"),
        // The cases that tell a wrong routing or a wrong declaration apart.
        // LSL widens an integer to a float and a key to a string or back and
        // nothing else (Defaults.cs CanWiden, 7127-7130), so these are its
        // edges: an arity the declaration does not have, a conversion it does
        // not allow, one it does, a return type that does not assign, a name
        // the table does not declare, and a name with the `bot` prefix cut.
        ("too_few_arguments", "key v = botGetOwner();"),
        ("too_many_arguments", "key v = botGetOwner(\"\", \"\");"),
        ("integer_does_not_widen_to_key", "botRemoveBot(0);"),
        ("integer_widens_to_float", "botSetMovementSpeed(NULL_KEY, 1);"),
        ("string_coerces_to_key", "botRemoveBot(\"name\");"),
        ("key_coerces_to_string", "list v = botGetBotsWithTag(NULL_KEY);"),
        ("list_does_not_assign_to_integer", "integer v = botGetAllBotsInRegion();"),
        ("vector_does_not_assign_to_rotation", "rotation v = botGetPos(\"\");"),
        ("undeclared_name", "botNotAFunction(NULL_KEY);"),
        ("name_with_the_prefix_cut", "key v = GetOwner(NULL_KEY);"),
    };

    private static string BotCompileSource(string body)
        => "default\n{\n    state_entry()\n    {\n        " + body + "\n    }\n}\n";

    /// <summary>bot-cases.txt: the case name and body of every compile line, tab separated.</summary>
    private static string BotCompileText()
    {
        var sb = new StringBuilder();
        foreach (var (name, body) in BotCompileCases)
            sb.Append(name).Append('\t').Append(body).Append('\n');
        return sb.ToString();
    }

    private static string RunBot(string revision)
    {
        var sb = new StringBuilder();
        Line(sb, "pin " + revision);
        Line(sb, "section compile");
        foreach (var (name, body) in BotCompileCases)
        {
            var result = PhloxCompiler.Compile(BotCompileSource(body));
            Line(sb, "case " + name + " " + (result.HasErrors() ? "refused" : "compiled"));
        }
        return sb.ToString();
    }
}
