default
{
    state_entry()
    {
        llSay(0, "child_type " + "[" + (string)iwGetLinkInventoryType(2, "Q557ChildNote") + "]");
        llSay(0, "child_desc " + "[" + iwGetLinkInventoryDesc(2, "Q557ChildNote") + "]");
        llSay(0, "child_last_owner " + "[" + (string)iwGetLinkInventoryLastOwner(2, "Q557ChildNote") + "]");
        llSay(0, "set_number " + "[" + (string)iwGetLinkInventoryNumber(LINK_SET, -1) + "]");
        llSay(0, "this_number " + "[" + (string)iwGetLinkInventoryNumber(LINK_THIS, -1) + "]");
        llSay(0, "child_number " + "[" + (string)iwGetLinkInventoryNumber(2, -1) + "]");
        llSay(0, "mask_and " + "[" + (string)iwGetLinkInventoryPermMask(LINK_SET, "Q557Shared", 1) + "]");
        llSay(0, "mask_root " + "[" + (string)iwGetLinkInventoryPermMask(0, "Q557Shared", 1) + "]");
        llSay(0, "mask_child " + "[" + (string)iwGetLinkInventoryPermMask(2, "Q557Shared", 1) + "]");
        llSay(0, "mask_set_missing " + "[" + (string)iwGetLinkInventoryPermMask(LINK_SET, "Q557Nope", 1) + "]");
        llSay(0, "set_last_owner " + "[" + (string)iwGetLinkInventoryLastOwner(LINK_SET, "Q557Shared") + "]");
        llSay(0, "name_merged_0 " + "[" + iwGetLinkInventoryName(LINK_SET, 0, 0) + "]");
        llSay(0, "name_merged_1 " + "[" + iwGetLinkInventoryName(LINK_SET, 0, 1) + "]");
        llSay(0, "name_merged_2 " + "[" + iwGetLinkInventoryName(LINK_SET, 0, 2) + "]");
        llSay(0, "name_merged_3 " + "[" + iwGetLinkInventoryName(LINK_SET, 0, 3) + "]");
        llSay(0, "name_root_1 " + "[" + iwGetLinkInventoryName(0, 0, 1) + "]");
        llSay(0, "name_child_0 " + "[" + iwGetLinkInventoryName(2, 0, 0) + "]");
        llSay(0, "oob_number " + "[" + (string)iwGetLinkInventoryNumber(5, -1) + "]");
        llSay(0, "oob_type " + "[" + (string)iwGetLinkInventoryType(5, "Q557ChildNote") + "]");
        llSay(0, "oob_desc " + "[" + iwGetLinkInventoryDesc(5, "Q557ChildNote") + "]");
        llSay(0, "oob_last_owner " + "[" + (string)iwGetLinkInventoryLastOwner(5, "Q557ChildNote") + "]");
        llSay(0, "oob_mask " + "[" + (string)iwGetLinkInventoryPermMask(5, "Q557Shared", 1) + "]");
        llSay(0, "oob_name " + "[" + iwGetLinkInventoryName(5, -1, 0) + "]");
        llSay(0, "oob_prim_last_owner " + "[" + (string)iwGetLastOwner() + "]");
    }
}
