default
{
    state_entry()
    {
        llSay(0, "before");
        integer m = (integer)(llGetTime() * 0.0);
        llModPow(1, 0, m);
        llSay(0, "after");
    }
}
