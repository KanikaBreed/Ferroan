default
{
    state_entry()
    {
        llTargetOmega(<llPow(0.0, -1.0), 0.0, 0.0>, 2.0, 1.0);
        llSay(0, "om-inf");
    }
}
