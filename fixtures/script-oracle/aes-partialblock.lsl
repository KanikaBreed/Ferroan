default
{
    state_entry()
    {
        llSay(0, "before");
        string t = osAESDecrypt("s", "00000000000000000000000000000000:0000000000000000");
        llSay(0, "after " + t);
    }
}
