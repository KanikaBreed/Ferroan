// Q342 (P4.F1.8): the nine base64 and URL functions of the
// pure-function plan, recorded on the pin. Non-ASCII strings are
// built at run time with llChar, so this source stays ASCII. Every
// result is one say on channel 7 as "label|value". The
// llXorBase64Strings calls each park the script 300 ms and the
// harness steps the frozen clock past each wake. The last statement
// throws on purpose.

default {
    state_entry() {
        string emoji = llChar(128512);              // U+1F600, one surrogate pair
        string accented = llChar(233);              // e-acute, two UTF-8 bytes

        llSay(7, "enc.ascii|" + llStringToBase64("abcdef"));
        llSay(7, "enc.empty|" + llStringToBase64(""));
        llSay(7, "enc.uni|" + llStringToBase64(accented));
        llSay(7, "enc.pair|" + llStringToBase64(emoji));
        // The lone surrogate leaves through the pin's encoder as the
        // U+FFFD bytes: the same base64 a valid U+FFFD payload gets.
        llSay(7, "enc.lone|" + llStringToBase64(iwInt2Char(55296)));

        llSay(7, "dec.ascii|" + llBase64ToString("YWJjZGVm"));
        llSay(7, "dec.empty|" + llBase64ToString(""));
        llSay(7, "dec.uni|" + llBase64ToString("w6k="));
        llSay(7, "dec.pair|" + llBase64ToString("8J+YgA=="));

        // Bad payloads are "" with no shout. The strict decoder
        // skips four whitespace characters and needs the padding.
        llSay(7, "dec.bad.bang|" + llBase64ToString("!!!!"));
        llSay(7, "dec.bad.nopad|" + llBase64ToString("QQ"));
        llSay(7, "dec.bad.pad3|" + llBase64ToString("A==="));
        llSay(7, "dec.bad.midpad|" + llBase64ToString("AB=+"));
        llSay(7, "dec.ws.space|" + llBase64ToString(" YWJj "));
        llSay(7, "dec.ws.tab|" + llBase64ToString("YW\tJj\n"));
        // Each invalid byte leaves as its own "?", and a valid
        // U+FFFD in the payload is replaced too.
        llSay(7, "dec.fffd.byte|" + llBase64ToString("//8="));
        llSay(7, "dec.fffd.valid|" + llBase64ToString("77+9"));

        // The table form: always eight characters, the last two "=".
        llSay(7, "i2b.zero|" + llIntegerToBase64(0));
        llSay(7, "i2b.one|" + llIntegerToBase64(1));
        llSay(7, "i2b.neg|" + llIntegerToBase64(-1));
        llSay(7, "i2b.min|" + llIntegerToBase64(-2147483647 - 1));

        // The decode table: 0 for empty, for a negative digit and
        // for a string over eight; the partial value at "=" and at
        // a character at or above 128.
        llSay(7, "b2i.empty|" + (string)llBase64ToInteger(""));
        llSay(7, "b2i.star|" + (string)llBase64ToInteger("*"));
        llSay(7, "b2i.long|" + (string)llBase64ToInteger("AAAAAAAAA"));
        llSay(7, "b2i.eq|" + (string)llBase64ToInteger("AB=="));
        llSay(7, "b2i.eq2|" + (string)llBase64ToInteger("QQ=="));
        llSay(7, "b2i.hi|" + (string)llBase64ToInteger("AB" + llChar(200)));
        llSay(7, "b2i.hi0|" + (string)llBase64ToInteger(llChar(200)));
        llSay(7, "b2i.full|" + (string)llBase64ToInteger("YWJjZGVm"));

        // Escape keeps the unreserved set and escapes everything
        // else; the lone surrogate leaves as the U+FFFD bytes
        // .NET's encoder writes, escaped the same way.
        llSay(7, "esc.space|" + llEscapeURL(" "));
        llSay(7, "esc.words|" + llEscapeURL("a b"));
        llSay(7, "esc.uni|" + llEscapeURL(accented));
        llSay(7, "esc.lone|" + llEscapeURL(iwInt2Char(55296)));
        llSay(7, "esc.set|" + llEscapeURL("-_.~!"));
        llSay(7, "esc.sym|" + llEscapeURL("/:?&=+"));

        // Unescape on .NET 10: a bad "%" sequence comes back
        // unchanged and the script keeps running after it.
        llSay(7, "unesc.bad|" + llUnescapeURL("a%zzb%"));
        llSay(7, "unesc.keep|" + llUnescapeURL("100%"));
        llSay(7, "unesc.sp|" + llUnescapeURL("a%20b"));
        llSay(7, "unesc.uni|" + llUnescapeURL("%C3%A9"));
        llSay(7, "unesc.ff|" + llUnescapeURL("%FF"));
        llSay(7, "unesc.plus|" + llUnescapeURL("a+b"));
        // The review's probe: an undecodable byte leaves with the
        // spelling the script wrote, while the adjacent valid escape
        // decodes.
        llSay(7, "unesc.spelling|" + llUnescapeURL("%aF%65"));
        llSay(7, "unesc.spelling2|" + llUnescapeURL("%65%aF"));
        llSay(7, "unesc.spelling3|" + llUnescapeURL("%c3"));

        // The no-sleep xors: the same inputs on both Correct forms.
        llSay(7, "cor.two|" + llXorBase64StringsCorrect("YWJj", "YWJk"));
        llSay(7, "cor.empty1|" + llXorBase64StringsCorrect("", "zz"));
        llSay(7, "cor.empty2|" + llXorBase64StringsCorrect("YWJj", ""));
        // llChar refuses the surrogate code point (its
        // ConvertFromUtf32 throws into the catch), so the second
        // payload is "" and the Correct form returns the first.
        llSay(7, "cor.surro|" + llXorBase64StringsCorrect(llStringToBase64(llChar(256)), llStringToBase64(llChar(55552))));
        // The payloads decode to U+8000 and U+5900; their XOR is
        // the unpaired U+D900, which the result string holds, and
        // the Correct form's llStringToBase64 ending encodes it
        // through the lossy UTF-8 encoder as the U+FFFD bytes.
        llSay(7, "cor.xorsurr|" + llXorBase64StringsCorrect("6ICA", "5aSA"));
        llSay(7, "new.two|" + llXorBase64("YWJj", "YWJk"));
        llSay(7, "new.empty1|" + llXorBase64("", "zz"));
        llSay(7, "new.empty2|" + llXorBase64("zz", ""));
        llSay(7, "new.bad|" + llXorBase64("!!!!", "YWJj"));

        // The sleeping call: each llXorBase64Strings parks the
        // script 300 ms before its body, and the harness records
        // the wake at each step of the frozen clock.
        llSay(7, "sleep.start|begin");
        string x1 = llXorBase64Strings(llStringToBase64("abc"), llStringToBase64("abd"));
        llSay(7, "sleep.two|" + x1);
        string x2 = llXorBase64Strings("", "zz");
        llSay(7, "sleep.empty1|" + x2);
        string x3 = llXorBase64Strings("zz", "");
        llSay(7, "sleep.empty2|" + x3);
        // The review's probe: the repair strip is the
        // culture-sensitive EndsWith("="), so the soft hyphen in the
        // key is skipped and the padding it uncovers comes off.
        string x4 = llXorBase64Strings("YQ==", "YQ=" + llChar(173) + "=");
        llSay(7, "sleep.repair|" + x4);
        // The review's second probe: the key ends with the
        // supplementary ignorable (U+1D189) above the padding. The
        // pin's loop takes one unit off per test, so the pair's low
        // unit comes off and the lone high surrogate stops it; the
        // payload then fails validation and the call returns "".
        string x5 = llXorBase64Strings("YQ==", "YQ=" + llChar(119177));
        llSay(7, "sleep.repair.pair|" + x5);
        llSay(7, "sleep.end|done");

        llSay(7, "done|before-throw");
        // The kill: a valid first payload and a non-empty second
        // payload that decodes to "". Phlox reads src2[0] of the
        // empty string, throws IndexOutOfRangeException, and the
        // scheduler kills the script here. Nothing says after this.
        llXorBase64StringsCorrect(llStringToBase64("abc"), "!!!!");
    }
}