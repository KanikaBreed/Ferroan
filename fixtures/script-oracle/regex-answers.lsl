string items(list v)
{
    integer n = llGetListLength(v);
    string s = "";
    integer i;
    for (i = 0; i < n; i++)
    {
        if (i > 0) s = s + ", ";
        s = s + llList2String(v, i);
    }
    return s;
}

default
{
    state_entry()
    {
        string zw = llChar(8203);
        string mk = llChar(769);
        string e9 = llChar(233);
        string ed = "e" + mk;
        llSay(0, "match=" + items(osMatchString("hello world", "o", 0)));
        llSay(0, "groups=" + items(osMatchString("abc", "(b)(c)", 0)));
        llSay(0, "group-skip=" + items(osMatchString("abc", "(b)|q(z)?", 0)));
        llSay(0, "nomatch=" + items(osMatchString("abc", "z", 0)));
        llSay(0, "start=" + items(osMatchString("abcabc", "b", -3)));
        llSay(0, "outside=" + items(osMatchString("abcabc", "b", 6)));
        llSay(0, "empty-src=" + items(osMatchString("", "a", 0)));
        llSay(0, "replace=" + osReplaceString("abcabc", "b", "X", 2, 0));
        llSay(0, "replace-all=" + osReplaceString("abcabc", "b", "X", -1, 0));
        llSay(0, "replace-none=" + osReplaceString("abcabc", "b", "X", 0, 0));
        llSay(0, "replace-empty=" + osReplaceString("abcabc", "b", "", 2, 0));
        llSay(0, "replace-start=" + osReplaceString("abcabc", "b", "X", 1, -3));
        llSay(0, "replace-outside=" + osReplaceString("abcabc", "b", "X", 1, 99));
        llSay(0, "iw-head=" + (string)iwMatchString("abc", "ab", 0));
        llSay(0, "iw-tail=" + (string)iwMatchString("abc", "bc", 1));
        llSay(0, "iw-equal=" + (string)iwMatchString("abc", "abc", -1));
        llSay(0, "iw-equal-case=" + (string)iwMatchString("AB", "ab", -1));
        llSay(0, "iw-include=" + (string)iwMatchString("abc", "b", -2));
        llSay(0, "iw-include-miss=" + (string)iwMatchString("abc", "z", -2));
        llSay(0, "iw-regex=" + (string)iwMatchString("abc", "a.c", 2));
        llSay(0, "iw-regex-whole=" + (string)iwMatchString("aaa", "a*", 2));
        llSay(0, "iw-regex-newline=" + (string)iwMatchString("\n", "a*", 2));
        llSay(0, "iw-regex-alt=" + (string)iwMatchString("ay", "x|y", 2));
        llSay(0, "iw-regex-alt-miss=" + (string)iwMatchString("a", "x|y", 2));
        llSay(0, "iw-regex-alt-last=" + (string)iwMatchString("b", "a|b", 2));
        llSay(0, "iw-regex-alt-first=" + (string)iwMatchString("abc", "a|c", 2));
        llSay(0, "iw-regex-alt-both=" + (string)iwMatchString("xy", "x|y", 2));
        llSay(0, "iw-count=" + (string)iwMatchString("aaa", "a", 4));
        llSay(0, "iw-count-overlap=" + (string)iwMatchString("aaa", "aa", 4));
        llSay(0, "iw-escaped=" + (string)iwMatchString("a.c xac", "a.c", 3));
        llSay(0, "iw-default=" + (string)iwMatchString("abc", "b", 7));
        llSay(0, "iw-empty-both=" + (string)iwMatchString("", "", 1));
        llSay(0, "iw-empty-one=" + (string)iwMatchString("", "a", 4));
        llSay(0, "iw-head-e9=" + (string)iwMatchString(e9 + "X", "e", 0));
        llSay(0, "iw-head-ed=" + (string)iwMatchString(ed + "X", "e", 0));
        llSay(0, "iw-head-ed-whole=" + (string)iwMatchString(ed, "e", 0));
        llSay(0, "iw-tail-mark=" + (string)iwMatchString(ed, mk, 1));
        llSay(0, "iw-tail-e9-mark=" + (string)iwMatchString(e9, mk, 1));
        llSay(0, "iw-tail-zw=" + (string)iwMatchString("ab" + zw, "abc", 1));
        llSay(0, "iw-tail-lead-zw=" + (string)iwMatchString(zw + "abc", "abc", 1));
        llSay(0, "iw-tail-e9-zw=" + (string)iwMatchString(e9 + zw, "e", 1));
        llSay(0, "iw-include-vacuous=" + (string)iwMatchString("abc", zw, -2));
        llSay(0, "iw-include-zw=" + (string)iwMatchString(zw, zw, -2));
        llSay(0, "iw-include-inner=" + (string)iwMatchString("a" + zw + "bc", "ab", -2));
        llSay(0, "done");
    }
}
