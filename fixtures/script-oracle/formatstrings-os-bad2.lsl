default
{
    state_entry()
    {
        llSay(0, "before");
        string s = osFormatString("{0", ["a"]);
        llSay(0, "after " + s);
    }
}
