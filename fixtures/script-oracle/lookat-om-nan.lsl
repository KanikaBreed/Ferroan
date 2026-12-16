default
{
    state_entry()
    {
        llTargetOmega(<llSqrt(-1.0), 0.0, 0.0>, 1.0, 1.0);
        llSay(0, "om-nan");
    }
}
