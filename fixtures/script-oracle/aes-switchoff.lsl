default
{
    state_entry()
    {
        string t = osAESEncryptTo("secret", "Hello, AES!", "lane-l-fixed-iv");
        llSay(0, t);
    }
}
