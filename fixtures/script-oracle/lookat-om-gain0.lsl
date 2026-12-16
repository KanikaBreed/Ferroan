default
{
    state_entry()
    {
        llTargetOmega(<1.0, 0.0, 0.0>, 3.0, 1.0);
        llTargetOmega(<1.0, 0.0, 0.0>, 3.0, 0.0);
        llSay(0, "om-gain0");
    }
}
