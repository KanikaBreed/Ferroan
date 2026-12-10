default
{
    state_entry()
    {
        llSay(0, "before");
        integer i = iwMatchString("abc", "(a", 4);
        llSay(0, "after " + (string)i);
    }
}
