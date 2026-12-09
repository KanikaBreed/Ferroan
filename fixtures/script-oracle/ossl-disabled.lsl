default
{
    state_entry()
    {
        llSay(0, "before");
        string v = osGetSimulatorVersion();
        llSay(0, "after " + v);
    }
}
