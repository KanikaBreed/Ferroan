default
{
    state_entry()
    {
        llSay(0, "before");
        list l = osMatchString("abc", "(a", 0);
        llSay(0, "after " + (string)llGetListLength(l));
    }
}
