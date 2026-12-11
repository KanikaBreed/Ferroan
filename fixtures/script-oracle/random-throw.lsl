default
{
    state_entry()
    {
        llSay(0, "before");
        integer w = iwIntRandRange(0, 2147483647);
        llSay(0, "after");
    }
}