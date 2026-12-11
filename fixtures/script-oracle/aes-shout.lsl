default
{
    state_entry()
    {
        llSay(0, "before");
        string a = osAESDecrypt("s", "nocolon");
        llSay(0, "a[" + a + "]");
        string b = osAESDecrypt("s", "00000000000000000000000000000000:000g0000");
        llSay(0, "b[" + b + "]");
        string c = osAESDecrypt("s", "00000000000000000000000000000000:");
        llSay(0, "c[" + c + "]");
    }
}
