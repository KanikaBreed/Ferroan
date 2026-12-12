default
{
    state_entry()
    {
        llSay(0, "before");
        string good = osAESEncryptTo("right-secret", "Hello, AES!", "lane-l-fixed-iv");
        string bad = osAESDecryptFrom("wrong1", good, "lane-l-fixed-iv");
        llSay(0, "after " + bad);
    }
}
