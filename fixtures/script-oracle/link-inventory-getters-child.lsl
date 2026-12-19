default
{
    state_entry()
    {
        llSay(0, "child_prim_last_owner " + "[" + (string)iwGetLastOwner() + "]");
        llSay(0, "this_number " + "[" + (string)iwGetLinkInventoryNumber(LINK_THIS, -1) + "]");
        llSay(0, "set_number " + "[" + (string)iwGetLinkInventoryNumber(LINK_SET, -1) + "]");
        llSay(0, "others_type " + "[" + (string)iwGetLinkInventoryType(LINK_ALL_OTHERS, "Q557RootOnly") + "]");
        llSay(0, "this_type " + "[" + (string)iwGetLinkInventoryType(LINK_THIS, "Q557RootOnly") + "]");
        llSay(0, "child_name " + "[" + iwGetLinkInventoryName(LINK_THIS, -1, 0) + "]");
    }
}
