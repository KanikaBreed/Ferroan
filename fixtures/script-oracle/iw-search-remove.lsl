string L(list l)
{
    return "[" + llDumpList2String(l, ",") + "]";
}

default
{
    state_entry()
    {
        llSay(0, "before_all " + L(iwSearchLinkInventory(LINK_SET, 7, "", -2)));
        llSay(0, "before_a " + L(iwSearchLinkInventory(2, 7, "", -2)));
        llSay(0, "before_b " + L(iwSearchLinkInventory(3, 7, "", -2)));
        iwRemoveLinkInventory(2, "card"); llSay(0, "remove_link_a []");
        llSay(0, "after_a " + L(iwSearchLinkInventory(2, 7, "", -2)));
        llSay(0, "after_b_untouched " + L(iwSearchLinkInventory(3, 7, "", -2)));
        iwRemoveLinkInventory(LINK_SET, "card"); llSay(0, "remove_set []");
        llSay(0, "after_all " + L(iwSearchLinkInventory(LINK_SET, 7, "", -2)));
        llSay(0, "after_b " + L(iwSearchLinkInventory(3, 7, "", -2)));
        llSay(0, "root_own " + L(iwSearchInventory(7, "", -2)));
        iwRemoveLinkInventory(LINK_SET, "card"); llSay(0, "remove_set_again []");
        llSay(0, "after_set_again " + L(iwSearchLinkInventory(LINK_SET, 7, "", -2)));
        iwRemoveLinkInventory(LINK_SET, "Q558Nope"); llSay(0, "remove_missing []");
        llSay(0, "after_missing " + L(iwSearchLinkInventory(LINK_SET, 7, "", -2)));
        iwRemoveLinkInventory(9, "keep-a"); llSay(0, "remove_absent_link []");
        llSay(0, "after_absent_link " + L(iwSearchLinkInventory(2, 7, "", -2)));
    }
}
