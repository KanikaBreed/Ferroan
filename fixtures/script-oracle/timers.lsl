default
{
    state_entry()
    {
        llListen(7, "", NULL_KEY, "");
        llSay(0, "entry");
    }
    timer()
    {
        llSay(0, "tick");
    }
    listen(integer c, string n, key k, string m)
    {
        if (m == "t:ten")
        {
            llSetTimerEvent(0.1);
            llSay(0, "ten");
        }
        else if (m == "t:floor")
        {
            llSetTimerEvent(0.01);
            llSay(0, "floor");
        }
        else if (m == "t:half")
        {
            llSetTimerEvent(0.5);
            llSay(0, "half");
        }
        else if (m == "t:zero")
        {
            llSetTimerEvent(0.0);
            llSay(0, "zero");
        }
        else if (m == "t:neg")
        {
            llSetTimerEvent(-1.0);
            llSay(0, "neg");
        }
        else if (m == "t:busy")
        {
            llSay(0, "busy");
            llSleep(5.0);
        }
        else if (m == "t:busy-rearm")
        {
            llSay(0, "busy");
            llSleep(5.0);
            llSetTimerEvent(0.5);
            llSay(0, "rearmed");
        }
    }
}
