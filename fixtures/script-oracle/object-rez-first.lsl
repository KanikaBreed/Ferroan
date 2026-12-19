// Q450c: the first object_rez handler of a prim.
default
{
    state_entry()
    {
        llSay(0, "entered");
    }
    object_rez(key id)
    {
        llSay(0, "a rez " + (string)id);
    }
}
