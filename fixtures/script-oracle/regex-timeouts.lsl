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
        string run = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        llSay(0, "match=" + items(osMatchString(run, "(a+)+b", 0)));
        llSay(0, "is-match=" + (string)osRegexIsMatch(run, "(a+)+b"));
        llSay(0, "replace=" + osReplaceString(run, "(a+)+b", "y", -1, 0));
        llSay(0, "iw=" + (string)iwMatchString(run, "(a+)+b", 4));
        llSay(0, "iw-escaped=" + (string)iwMatchString(run, "(a+)+b", 3));
        string split = "abbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        llSay(0, "iw-one-match=" + (string)iwMatchString(split, "a|(b+)+c", 2));
        llSay(0, "iw-walk-count=" + (string)iwMatchString(split, "a|(b+)+c", 4));
        llSay(0, "done");
    }
}
