// Q346 (P4.F1.12): the master switch off. The ungated helpers
// answer; the gated osStringStartsWith stops the script and the
// stop's shout on DEBUG_CHANNEL is recorded.

default {
    state_entry() {
        llSay(0, "before");
        llSay(0, "remove|" + osStringRemove("abcdef", 1, 2));
        llSay(0, "replace|" + osStringReplace("abc", "b", "B"));
        llSay(0, "iwreplace|" + iwReplaceString("aXa", "X", "Y"));
        llSay(0, "url|" + (string)iwValidateURL("https://example.com"));
        integer sw = osStringStartsWith("abc", "ab", 0);
        llSay(0, "after|" + (string)sw);
    }
}