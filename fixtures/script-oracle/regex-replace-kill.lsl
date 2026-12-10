default
{
    state_entry()
    {
        llSay(0, "before");
        string s = osReplaceString("abc", "a", "y", -2, 0);
        llSay(0, "after " + s);
    }
}
