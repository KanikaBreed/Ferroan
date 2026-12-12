default
{
    state_entry()
    {
        llSay(0, "before");
        integer i = osRegexIsMatch("abc", "^a");
        llSay(0, "after " + (string)i);
    }
}
