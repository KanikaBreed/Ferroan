string L(list l)
{
    return "[" + llDumpList2String(l, ",") + "]";
}

default
{
    state_entry()
    {
        llSay(0, "name_all " + L(iwSearchLinksByName("", 0, 0)));
        llSay(0, "name_head " + L(iwSearchLinksByName("a", 0, 0)));
        llSay(0, "name_tail " + L(iwSearchLinksByName("root", 1, 0)));
        llSay(0, "name_equal " + L(iwSearchLinksByName("ba-leaf", -1, 0)));
        llSay(0, "name_include " + L(iwSearchLinksByName("b", -2, 0)));
        llSay(0, "name_regex " + L(iwSearchLinksByName("aa-root|ba-leaf", 2, 0)));
        llSay(0, "name_links_only " + L(iwSearchLinksByName("b", -2, 1)));
        llSay(0, "name_no_match " + L(iwSearchLinksByName("Q558z", -2, 0)));
        llSay(0, "name_refused_count " + L(iwSearchLinksByName("a", 3, 0)));
        llSay(0, "name_refused_above " + L(iwSearchLinksByName("a", 5, 0)));
        llSay(0, "desc_all " + L(iwSearchLinksByDesc("", 0, 0)));
        llSay(0, "desc_head " + L(iwSearchLinksByDesc("a", 0, 0)));
        llSay(0, "desc_tail " + L(iwSearchLinksByDesc("child", 1, 0)));
        llSay(0, "desc_equal " + L(iwSearchLinksByDesc("gamma leaf", -1, 0)));
        llSay(0, "desc_include " + L(iwSearchLinksByDesc("e", -2, 0)));
        llSay(0, "desc_regex " + L(iwSearchLinksByDesc("alpha root|beta child", 2, 0)));
        llSay(0, "desc_links_only " + L(iwSearchLinksByDesc("e", -2, 1)));
        llSay(0, "desc_no_match " + L(iwSearchLinksByDesc("Q558z", -2, 0)));
        llSay(0, "desc_refused_count_regex " + L(iwSearchLinksByDesc("a", 4, 0)));
    }
}
