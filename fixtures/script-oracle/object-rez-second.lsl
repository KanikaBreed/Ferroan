// Q450c: the second object_rez handler of a prim.
default
{
    state_entry()
    {
        llSay(0, "entered");
    }
    object_rez(key id)
    {
        llSay(0, "b rez " + (string)id);
    }
}
