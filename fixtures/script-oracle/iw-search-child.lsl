string L(list l)
{
    return "[" + llDumpList2String(l, ",") + "]";
}

default
{
    state_entry()
    {
        llSay(0, "child_forward " + L(iwSearchInventory(7, "", -2)));
        llSay(0, "child_forward_root_pattern " + L(iwSearchInventory(7, "root", -2)));
        llSay(0, "child_forward_set " + L(iwSearchLinkInventory(LINK_SET, 7, "", -2)));
    }
}
