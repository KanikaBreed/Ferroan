default
{
    state_entry()
    {
        llSay(0, "plain|" + iwFormatString("{0}|{1}", ["a", "b"]));
        llSay(0, "repeat|" + iwFormatString("{0}-{0}", ["x"]));
        llSay(0, "empty-value|" + iwFormatString("{0}|{1}", ["", "b"]));
        llSay(0, "missing|" + iwFormatString("{1}", ["a"]));
        llSay(0, "extra-values|" + iwFormatString("{0}", ["a", "b"]));
        llSay(0, "no-hole|" + iwFormatString("text", ["a"]));
        llSay(0, "empty-format|" + iwFormatString("", ["a"]));
        llSay(0, "empty-values|" + iwFormatString("{0}", []));
        integer i = 0;
        string v1024 = "";
        string v1025 = "";
        string vAstral = "";
        for (i = 0; i < 512; i++)
        {
            v1024 += "ab";
            v1025 += "ab";
            if (i < 511) vAstral += "ab";
        }
        v1025 += "z";
        vAstral += llChar(128512);
        vAstral += "x";
        string cut = iwFormatString("{0}", [v1024]);
        llSay(0, "cut1024|" + (string)llStringLength(cut)
            + "|" + llGetSubString(cut, 1018, 1023) + "|" + llGetSubString(cut, -2, -1));
        string cut2 = iwFormatString("{0}", [v1025]);
        llSay(0, "cut1025|" + (string)llStringLength(cut2)
            + "|" + llGetSubString(cut2, 1018, 1024) + "|" + llGetSubString(cut2, -2, -1));
        string astral = iwFormatString("{0}", [vAstral]);
        llSay(0, "astral|" + (string)llStringLength(astral)
            + "|" + llGetSubString(astral, 1020, 1027));
        llSay(0, "done");
    }
}
