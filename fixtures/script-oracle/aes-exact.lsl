default
{
    state_entry()
    {
        string t = osAESEncryptTo("secret", "Hello, AES!", "lane-l-fixed-iv");
        llSay(0, t);
        llSay(0, "back " + osAESDecryptFrom("secret", t, "lane-l-fixed-iv"));
        string u = osAESEncryptTo("other", "Second case, different bytes.", "iv-two");
        llSay(0, u);
        llSay(0, "back2 " + osAESDecryptFrom("other", u, "iv-two"));
    }
}
