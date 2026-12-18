// Q346 (P4.F1.12): the plain string helpers of the pure-function
// plan, recorded on the pin. Non-ASCII strings are built at run
// time with llChar, so this source stays ASCII. Every result is
// one say on channel 7 as "label|value". The last statement
// throws on purpose: Phlox kills the script there and shouts the
// error on DEBUG_CHANNEL, and that shout is part of the recording.

default {
    state_entry() {
        // osStringStartsWith and osStringEndsWith: ordinal and
        // ignore-case, and the empty-value guard of both.
        llSay(7, "sw.plain.cs|" + (string)osStringStartsWith("abc", "ab", 0));
        llSay(7, "sw.plain.ci|" + (string)osStringStartsWith("abc", "ab", 1));
        llSay(7, "sw.mid.cs|" + (string)osStringStartsWith("abc", "bc", 0));
        llSay(7, "sw.case.cs|" + (string)osStringStartsWith("ABC", "ab", 0));
        llSay(7, "sw.case.ci|" + (string)osStringStartsWith("ABC", "ab", 1));
        llSay(7, "sw.long.cs|" + (string)osStringStartsWith("ab", "abc", 0));
        llSay(7, "sw.emptyvalue.cs|" + (string)osStringStartsWith("abc", "", 0));
        llSay(7, "sw.emptyvalue.ci|" + (string)osStringStartsWith("", "", 1));
        llSay(7, "ew.suffix.cs|" + (string)osStringEndsWith("abc", "bc", 0));
        llSay(7, "ew.suffix.ci|" + (string)osStringEndsWith("ABC", "bc", 1));
        llSay(7, "ew.case.cs|" + (string)osStringEndsWith("ABC", "bc", 0));
        llSay(7, "ew.emptyvalue|" + (string)osStringEndsWith("abc", "", 0));

        // The collation edges, both arms where they differ.
        llSay(7, "sw.decomp.boundary|" + (string)osStringStartsWith("e" + llChar(769) + "c", "e", 0));
        llSay(7, "sw.egrave.ci|" + (string)osStringStartsWith(llChar(233) + "x", llChar(201) + "x", 1));
        llSay(7, "sw.egrave.vs.e.ci|" + (string)osStringStartsWith(llChar(233) + "x", "e", 1));
        llSay(7, "sw.markeda.vs.egrave.ci|" + (string)osStringStartsWith("a" + llChar(769) + "bc", llChar(233), 1));
        llSay(7, "sw.final.sigma.ci|" + (string)osStringStartsWith(llChar(962) + "B", llChar(963), 1));
        llSay(7, "sw.final.sigma.cs|" + (string)osStringStartsWith(llChar(962) + "B", llChar(963), 0));
        llSay(7, "sw.dottedI.ci|" + (string)osStringStartsWith(llChar(304) + "stanbul", "I", 1));
        llSay(7, "sw.longS.ci|" + (string)osStringStartsWith(llChar(383), "s", 1));
        llSay(7, "sw.sharpS.ci|" + (string)osStringStartsWith("a" + llChar(223), "ass", 1));
        llSay(7, "sw.sharpS.self.ci|" + (string)osStringStartsWith("a" + llChar(223), "a" + llChar(223), 1));
        llSay(7, "sw.circledA.ci|" + (string)osStringStartsWith(llChar(9398) + "x", "A", 1));
        llSay(7, "sw.fullwidthA.ci|" + (string)osStringStartsWith(llChar(65313) + "bc", "A", 1));
        llSay(7, "sw.fullwidth.self.cs|" + (string)osStringStartsWith(llChar(65313) + "bc", llChar(65313), 0));
        llSay(7, "sw.circled1.cs|" + (string)osStringStartsWith(llChar(9312) + "x", "1", 0));
        llSay(7, "sw.zwsp.value|" + (string)osStringStartsWith("abc", llChar(8203), 0));
        llSay(7, "sw.ligature.no.nfkd|" + (string)osStringStartsWith(llChar(64256) + "x", "fi", 0));
        llSay(7, "sw.reject.adlam|" + (string)osStringStartsWith("x" + llChar(125256), "x", 0));
        llSay(7, "sw.reject.skin|" + (string)osStringStartsWith("x" + llChar(127995), "x", 0));
        llSay(7, "sw.reject.mark|" + (string)osStringStartsWith("x" + llChar(769), "x", 0));
        llSay(7, "sw.reject.ligature|" + (string)osStringStartsWith("x" + llChar(64256), "x", 0));
        llSay(7, "ew.align.mark|" + (string)osStringEndsWith("x" + llChar(233) + "z", llChar(769) + "z", 0));
        llSay(7, "ew.align.mid|" + (string)osStringEndsWith("x" + llChar(233) + "z", llChar(233), 0));
        llSay(7, "ew.zwsp.value|" + (string)osStringEndsWith("zab", "ab" + llChar(8203), 0));

        // The two osStringIndexOf forms: the three-argument
        // whole-string search and the five-argument window under
        // the body's clamps. The plan's case: offset 0 and count 0
        // is a number here, because the body turns the count into
        // the remainder before the .NET call.
        llSay(7, "io.mid.cs|" + (string)osStringIndexOf("bacdb", "cd", 0));
        llSay(7, "io.mid.ci|" + (string)osStringIndexOf("bacDB", "DB", 1));
        llSay(7, "io.mid.cs.miss|" + (string)osStringIndexOf("bacDB", "DB", 0));
        llSay(7, "io.emptyvalue|" + (string)osStringIndexOf("abc", "", 0));
        llSay(7, "io.window.hit|" + (string)osStringIndexOf("abcabc", "bc", 1, 2, 0));
        llSay(7, "io.window.straddle|" + (string)osStringIndexOf("abcabc", "bc", 1, 1, 0));
        llSay(7, "io.window.negoffset|" + (string)osStringIndexOf("abcabc", "a", -1, 3, 0));
        llSay(7, "io.window.past|" + (string)osStringIndexOf("abc", "c", 5, 1, 0));
        llSay(7, "io.offset0.count0|" + (string)osStringIndexOf("abcabc", "b", 0, 0, 0));
        llSay(7, "io.window.clamped|" + (string)osStringIndexOf("abcabc", "c", 3, 10, 0));

        // The two osStringLastIndexOf forms. The window runs
        // backward from the offset, and the body's clamps decide
        // the rows the raw .NET call would answer differently.
        llSay(7, "li.mid.cs|" + (string)osStringLastIndexOf("bacdb", "b", 0));
        llSay(7, "li.mid.ci|" + (string)osStringLastIndexOf("bacDB", "DB", 1));
        llSay(7, "li.window.hit|" + (string)osStringLastIndexOf("bacdb", "a", 2, 3, 0));
        llSay(7, "li.window.clamped|" + (string)osStringLastIndexOf("bacdb", "a", 4, 5, 0));
        llSay(7, "li.emptyvalue|" + (string)osStringLastIndexOf("abc", "", 0));

        // osStringRemove: the plan's cases, offset 0 and count 0
        // (the count becomes the remainder, which is at least the
        // length, so the result is empty) and a middle offset; the
        // negative offset and the offset past the end with it.
        llSay(7, "rm.0.0|" + osStringRemove("abcdef", 0, 0));
        llSay(7, "rm.mid|" + osStringRemove("abcdef", 2, 2));
        llSay(7, "rm.neg|" + osStringRemove("abcdef", -1, 2));
        llSay(7, "rm.past|" + osStringRemove("abcdef", 99, 1));

        // osStringReplace: the plan's case, the empty old value
        // (the result is empty), a middle hit, the empty new value
        // (passed as null, which deletes) and a miss.
        llSay(7, "rp.emptyold|" + osStringReplace("abcabc", "", "x"));
        llSay(7, "rp.mid|" + osStringReplace("abcabc", "b", "B"));
        llSay(7, "rp.delete|" + osStringReplace("abcabc", "b", ""));
        llSay(7, "rp.miss|" + osStringReplace("abc", "z", "y"));

        // osStringSubString: the plan's cases. The two-argument
        // negative offset returns the whole string; the
        // three-argument negative offset with a shorter length
        // returns that prefix, and with the source's length
        // returns the whole string.
        llSay(7, "sb.2.neg|" + osStringSubString("abcdef", -1));
        llSay(7, "sb.2.mid|" + osStringSubString("abcdef", 2));
        llSay(7, "sb.2.past|" + osStringSubString("abcdef", 6));
        llSay(7, "sb.3.negprefix|" + osStringSubString("abcdef", -1, 3));
        llSay(7, "sb.3.negwhole|" + osStringSubString("abcdef", -1, 6));
        llSay(7, "sb.3.zeroeq|" + osStringSubString("abcdef", 0, 6));
        llSay(7, "sb.3.clamp|" + osStringSubString("abcdef", 4, 99));

        // iwReplaceString: the plan's cases. The pattern over 1024
        // with the empty replacement is still removed (the empty
        // check comes first). With a non-empty replacement the
        // original answers, but the original runs past the llSay
        // message cap, so the row confirms it by searching the
        // result for the original: osStringIndexOf answers 0 when
        // the result is the original and -1 when a replacement
        // overwrote the pattern. An over-long replacement answers
        // the original too.
        // Phlox's for-init is an expression, not a declaration
        // (grammar/LSL.g's exprStatement), so the loop variables
        // are declared before their for, the way json.lsl does.
        string pat = "";
        integer i;
        for (i = 0; i < 1025; i++)
        {
            pat = pat + "p";
        }
        string longsrc = "a" + pat + "b";
        llSay(7, "ir.empty|" + iwReplaceString(longsrc, pat, ""));
        llSay(7, "ir.full|" + (string)osStringIndexOf(iwReplaceString(longsrc, pat, "Z"), longsrc, 0));
        string big = "";
        integer j;
        for (j = 0; j < 1025; j++)
        {
            big = big + "y";
        }
        llSay(7, "ir.bigreplacement|" + iwReplaceString("abc", "b", big));

        // iwValidateURL: the plan's cases, https, ftp and a
        // relative string, with the rows the accept matrix turned
        // on (docs/found/Q346.md, rounds 7-9): the trim, the
        // userinfo, the IPv6 literal, the over-range port and the
        // missing double slash.
        llSay(7, "url.https|" + (string)iwValidateURL("https://example.com/x"));
        llSay(7, "url.http|" + (string)iwValidateURL("http://example.com"));
        llSay(7, "url.ftp|" + (string)iwValidateURL("ftp://example.com"));
        llSay(7, "url.relative|" + (string)iwValidateURL("/x/y"));
        llSay(7, "url.empty|" + (string)iwValidateURL(""));
        llSay(7, "url.trim|" + (string)iwValidateURL("  https://example.com  "));
        llSay(7, "url.userinfo|" + (string)iwValidateURL("https://u:p@example.com/"));
        llSay(7, "url.ipv6|" + (string)iwValidateURL("https://[::1]:8080/x"));
        llSay(7, "url.badport|" + (string)iwValidateURL("https://example.com:99999"));
        llSay(7, "url.noslash|" + (string)iwValidateURL("https:example.com"));

        llSay(7, "done|before-throw");
        // The kill: offset 0 and count 0 set the count to the whole
        // length, and the backward window would start before the
        // string. Phlox throws here, the script dies, and the error
        // is shouted on DEBUG_CHANNEL. Nothing says after this line.
        osStringLastIndexOf("abc", "c", 0, 0, 0);
    }
}