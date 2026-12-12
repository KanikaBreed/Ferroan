default
{
    state_entry()
    {
        llSay(0, "e[" + osAESEncrypt("", "x") + "]");
        llSay(0, "d[" + osAESDecrypt("s", "") + "]");
        llSay(0, "et[" + osAESEncryptTo("s", "x", "") + "]");
        llSay(0, "df[" + osAESDecryptFrom("s", "00000000000000000000000000000000:00", "") + "]");
    }
}
