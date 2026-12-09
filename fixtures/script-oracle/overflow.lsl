// Q341 (review fix): llReplaceSubString at the count edges, recorded
// on the pin. Every result is one say on channel 7 as
// "label|value". The last statement throws on purpose.

default {
    state_entry() {
        // Both counts are past the two matches, so each result
        // replaces every match: the negative from the end.
        llSay(7, "repl.min1|" + llReplaceSubString("aba", "a", "x", -2147483647));
        llSay(7, "repl.max|" + llReplaceSubString("aba", "a", "x", 2147483647));

        llSay(7, "done|before-throw");
        // The kill: the count is i32::MIN. The pin's Math.Abs throws
        // before the search, so the pattern missing changes nothing.
        // Phlox kills the script there and shouts the error on
        // DEBUG_CHANNEL. Nothing says after this line.
        llReplaceSubString("abc", "z", "x", -2147483647 - 1);
    }
}