default
{
    state_entry()
    {
        llTargetOmega(<0.0, 0.0, 1.0>, 2.0, 1.0);
        llStopLookAt();
        llSay(0, "stop-noop");
    }
}
