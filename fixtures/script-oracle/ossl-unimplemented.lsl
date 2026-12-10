default
{
    state_entry()
    {
        llSay(0, "before");
        key k = iwRezPrim([], [], [], ZERO_VECTOR, ZERO_VECTOR, ZERO_ROTATION, 0);
        llSay(0, "after " + (string)k);
    }
}
