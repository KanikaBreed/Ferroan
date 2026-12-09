// Q341 (P4.F1.7): the fifteen string functions of the pure-function
// plan, recorded on the pin. Non-ASCII strings are built at run time
// with llChar, so this source stays ASCII. Every result is one say on
// channel 7 as "label|value". The last statement throws on purpose.

default {
    state_entry() {
        string emoji = llChar(128512);                     // U+1F600, one surrogate pair
        string accented = "aBc" + llChar(231) + llChar(233);

        llSay(7, "length.empty|" + (string)llStringLength(""));
        llSay(7, "length.ascii|" + (string)llStringLength("abcdef"));
        llSay(7, "length.pair|" + (string)llStringLength(emoji));

        // The recording runs under the server's en-US culture
        // (Culture.cs 84). The pin's casing is the simple 1:1
        // mapping: the sharp s stays, where Unicode's full casing
        // expands it to SS (docs/found/Q341.md).
        llSay(7, "upper.plain|" + llToUpper(accented));
        llSay(7, "lower.plain|" + llToLower(accented));
        llSay(7, "lower.upper|" + llToLower("STRASSE"));
        // The two code points the invariant culture left alone and
        // the region's en-US maps: the dotless i up to I, the
        // dotted I down to i.
        llSay(7, "upper.dotless|" + llToUpper(llChar(305)));
        llSay(7, "lower.dotted|" + llToLower(llChar(304)));
        llSay(7, "upper.sharp|" + llToUpper("stra" + llChar(223) + "e"));

        llSay(7, "getsub.mid|" + llGetSubString("abcdef", 1, 3));
        llSay(7, "getsub.neg|" + llGetSubString("abcdef", -2, -1));
        llSay(7, "getsub.inv|" + llGetSubString("abcdef", 3, 1));
        llSay(7, "getsub.past|" + llGetSubString("abcdef", 4, 9));
        llSay(7, "getsub.wrap|" + llGetSubString("abcdef", 2, 1));

        llSay(7, "del.mid|" + llDeleteSubString("abcdef", 1, 2));
        llSay(7, "del.neg|" + llDeleteSubString("abcdef", -1, -1));
        llSay(7, "del.inv|" + llDeleteSubString("abcdef", 3, 1));
        llSay(7, "del.all|" + llDeleteSubString("abcdef", 0, 100));

        llSay(7, "insert.mid|" + llInsertString("abc", 1, "XY"));
        llSay(7, "insert.neg|" + llInsertString("abc", -1, "Z"));
        llSay(7, "insert.past|" + llInsertString("abc", 10, "Z"));

        llSay(7, "trim.none|" + llStringTrim("  hi  ", 0));
        llSay(7, "trim.head|" + llStringTrim("  hi  ", 1));
        llSay(7, "trim.tail|" + llStringTrim("  hi  ", 2));
        llSay(7, "trim.both|" + llStringTrim("  hi  ", 3));
        llSay(7, "trim.tab|" + llStringTrim("\t x \n", 3));

        llSay(7, "index.mid|" + (string)llSubStringIndex("abcabc", "c"));
        llSay(7, "index.miss|" + (string)llSubStringIndex("abc", "z"));
        llSay(7, "index.empty|" + (string)llSubStringIndex("abc", ""));
        llSay(7, "index.nosrc|" + (string)llSubStringIndex("", "x"));

        llSay(7, "repl.zero|" + llReplaceSubString("aXbXcX", "X", "__", 0));
        llSay(7, "repl.one|" + llReplaceSubString("aXbXcX", "X", "__", 1));
        llSay(7, "repl.end|" + llReplaceSubString("aXbXcX", "X", "__", -1));
        llSay(7, "repl.miss|" + llReplaceSubString("abc", "z", "__", 1));

        llSay(7, "char.neg|" + llChar(-1));
        llSay(7, "char.ascii|" + llChar(65));
        llSay(7, "char.nul|" + llChar(0));
        llSay(7, "char.pair|" + llChar(128512));

        llSay(7, "ord.pair|" + (string)llOrd(emoji, 0));
        llSay(7, "ord.neg|" + (string)llOrd(emoji, -1));
        llSay(7, "ord.out|" + (string)llOrd(emoji, 7));

        llSay(7, "rev.pair|" + iwReverseString(emoji));
        llSay(7, "rev.plain|" + iwReverseString("abc"));

        llSay(7, "c2i.pair|" + (string)iwChar2Int(emoji, 0));
        llSay(7, "c2i.neg|" + (string)iwChar2Int(emoji, -1));
        llSay(7, "c2i.out|" + (string)iwChar2Int(emoji, 9));
        llSay(7, "c2i.empty|" + (string)iwChar2Int("", 0));
        // The chain the review names: a lone unit survives
        // iwInt2Char, and iwChar2Int reads it back (15799, 15804).
        llSay(7, "c2i.surro|" + (string)iwChar2Int(iwInt2Char(55296), 0));

        llSay(7, "i2c.neg|" + iwInt2Char(-1));
        llSay(7, "i2c.big|" + iwInt2Char(65536));
        llSay(7, "i2c.surro|" + iwInt2Char(55296));
        llSay(7, "i2c.cjk|" + iwInt2Char(19968));

        llSay(7, "ssi.cs|" + (string)iwSubStringIndex("aBc", "B", 0, 1));
        llSay(7, "ssi.ci|" + (string)iwSubStringIndex("aBc", "b", 0, 0));
        llSay(7, "ssi.cimiss|" + (string)iwSubStringIndex("aBc", "b", 0, 1));
        // The zero flag selects ordinal-ignore-case (15632): É
        // holds é, and U+017F (long s) holds nothing but itself.
        llSay(7, "ssi.fold|" + (string)iwSubStringIndex(llChar(201) + "tage", llChar(233), 0, 0));
        llSay(7, "ssi.long1|" + (string)iwSubStringIndex("a" + llChar(383) + "b", "aSb", 0, 0));
        llSay(7, "ssi.long2|" + (string)iwSubStringIndex("aSb", "a" + llChar(383) + "b", 0, 0));
        llSay(7, "ssi.off|" + (string)iwSubStringIndex("abc", "c", 2, 0));
        llSay(7, "ssi.negoff|" + (string)iwSubStringIndex("abc", "b", -5, 0));
        llSay(7, "ssi.empty|" + (string)iwSubStringIndex("abc", "", 0, 0));
        // The second-pass review's fold: OrdinalIgnoreCase folds
        // supplementary pairs as the one code point they are —
        // Deseret U+10400 holds U+10428 at 0 and at 1 after a
        // unit, Adlam U+1E900 holds U+1E922, a different letter of
        // the script does not, and the unassigned region .NET's
        // comparison leaves folds with nothing but itself (probed
        // on .NET 10.0.14, docs/found/Q341.md). llChar builds the
        // characters: ConvertFromUtf32 carries supplementary
        // scalars, so this source stays ASCII.
        llSay(7, "ssi.deseret|" + (string)iwSubStringIndex(llChar(66560), llChar(66600), 0, 0));
        llSay(7, "ssi.deseret.off|" + (string)iwSubStringIndex("a" + llChar(66560), llChar(66600), 0, 0));
        llSay(7, "ssi.deseret.miss|" + (string)iwSubStringIndex(llChar(66560), llChar(66601), 0, 0));
        llSay(7, "ssi.adlam|" + (string)iwSubStringIndex(llChar(125184), llChar(125218), 0, 0));
        llSay(7, "ssi.unassigned|" + (string)iwSubStringIndex(llChar(93883), llChar(93856), 0, 0));

        llSay(7, "done|before-throw");
        // The kill: the offset is past the end. Phlox throws here,
        // the script dies, and the error is shouted on
        // DEBUG_CHANNEL. Nothing says after this line.
        iwSubStringIndex("abc", "z", 99, 0);
    }
}