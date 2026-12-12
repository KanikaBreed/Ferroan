default
{
    state_entry()
    {
        llSay(0, "over-before");
        integer i = 0;
        string v = "";
        for (i = 0; i < 1023; i++) v += "a";
        string f = "";
        list vals = [];
        for (i = 0; i < 33; i++)
        {
            f += "{" + (string)i + "}";
            vals = vals + [v];
        }
        string r = iwFormatString(f, vals);
        llSay(0, "over-after|" + (string)llStringLength(r));
    }
}
