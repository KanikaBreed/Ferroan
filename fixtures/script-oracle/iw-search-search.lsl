string L(list l)
{
    return "[" + llDumpList2String(l, ",") + "]";
}

default
{
    state_entry()
    {
        llSay(0, "all_lsl_order " + L(iwSearchLinkInventory(LINK_SET, 7, "", -2)));
        llSay(0, "link_a_only " + L(iwSearchLinkInventory(2, 7, "", -2)));
        llSay(0, "link_b_only " + L(iwSearchLinkInventory(3, 7, "", -2)));
        llSay(0, "root_forward " + L(iwSearchInventory(7, "", -2)));
        llSay(0, "link_past_count " + L(iwSearchLinkInventory(9, 7, "", -2)));
        llSay(0, "type_texture " + L(iwSearchLinkInventory(LINK_SET, 0, "", -2)));
        llSay(0, "type_all " + L(iwSearchLinkInventory(3, -1, "", -2)));
        llSay(0, "type_absent " + L(iwSearchLinkInventory(LINK_SET, 999, "", -2)));
        llSay(0, "mode_include " + L(iwSearchLinkInventory(LINK_SET, 7, "1", -2)));
        llSay(0, "mode_equal " + L(iwSearchLinkInventory(LINK_SET, 7, "A", -1)));
        llSay(0, "mode_head " + L(iwSearchLinkInventory(LINK_SET, 7, "b", 0)));
        llSay(0, "mode_tail " + L(iwSearchLinkInventory(LINK_SET, 7, "a", 1)));
        llSay(0, "mode_regex " + L(iwSearchLinkInventory(LINK_SET, 7, "[ab]", 2)));
        llSay(0, "no_match " + L(iwSearchLinkInventory(LINK_SET, 7, "Q558z", -2)));
        llSay(0, "refused_count " + L(iwSearchLinkInventory(LINK_SET, 7, "a", 3)));
        llSay(0, "refused_count_regex " + L(iwSearchLinkInventory(LINK_SET, 7, "a", 4)));
        llSay(0, "refused_above " + L(iwSearchLinkInventory(LINK_SET, 7, "a", 5)));
        llSay(0, "refused_above_empty " + L(iwSearchLinkInventory(LINK_SET, 7, "", 5)));
    }
}
