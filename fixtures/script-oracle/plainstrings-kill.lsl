// Q346 (P4.F1.12): the row's kill. The five-argument
// osStringLastIndexOf with offset 0 and count 0 sets the count to
// the whole length, and the backward window would start before the
// string: Phlox throws here, the script dies, and the error is
// shouted on DEBUG_CHANNEL. Nothing says after the throw.

default {
    state_entry() {
        llSay(0, "before");
        integer i = osStringLastIndexOf("abc", "c", 0, 0, 0);
        llSay(0, "after|" + (string)i);
    }
}