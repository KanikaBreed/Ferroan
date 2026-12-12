default
{
    state_entry()
    {
        llSay(0, "before");
        string s = osFormatString("hi {0}", ["x"]);
        llSay(0, "after " + s);
    }
}
