default
{
    state_entry()
    {
        llRotLookAt(<0.0, 0.0, 0.7071067811865476, 0.7071067811865476>, 1.0, 0.25);
        llTargetOmega(<0.0, 0.0, 1.0>, 2.0, 1.0);
        llStopLookAt();
        llSay(0, "ph-stop");
    }
}
