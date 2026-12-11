integer gTouches;
default
{
    state_entry()
    {
        llMinEventDelay(0.5);
        llSay(0, "entry");
    }
    touch_start(integer number)
    {
        gTouches = gTouches + 1;
        llSay(0, "touch " + (string)gTouches);
    }
    changed(integer mask)
    {
        llSay(0, "changed " + (string)mask);
    }
}
