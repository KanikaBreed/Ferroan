default
{
    state_entry()
    {
        llSay(0, "is-match=" + (string)osRegexIsMatch("abc", "^a"));
        llSay(0, "is-match-miss=" + (string)osRegexIsMatch("abc", "^b"));
        llSay(0, "is-match-anywhere=" + (string)osRegexIsMatch("abc", "b"));
        llSay(0, "is-match-bad=" + (string)osRegexIsMatch("abc", "(a"));
        llSay(0, "is-match-quantifier=" + (string)osRegexIsMatch("abc", "*"));
        llSay(0, "done");
    }
}
