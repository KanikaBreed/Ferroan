default
{
    state_entry()
    {
        string a = osAESEncrypt("lane-lane", "shape case");
        string b = osAESEncrypt("lane-lane", "shape case");
        string back = osAESDecrypt("lane-lane", a);
        integer c = llSubStringIndex(a, ":");
        string iv = llGetSubString(a, 0, c - 1);
        string ct = llGetSubString(a, c + 1, -1);
        llSay(0, "len " + (string)llStringLength(a));
        llSay(0, "colon " + (string)c);
        llSay(0, "ivlen " + (string)llStringLength(iv));
        llSay(0, "ctlen " + (string)llStringLength(ct));
        llSay(0, "distinct " + (string)(a != b));
        llSay(0, "roundtrip " + (string)(back == "shape case"));
    }
}
