detects(string what)
{
    integer n = 0;
    while (n < 8 && llDetectedName(n) != "")
        n = n + 1;
    llSay(0, what + " detect " + (string)n);
    integer i;
    for (i = 0; i < n; i = i + 1)
    {
        vector p = llDetectedPos(i);
        vector v = llDetectedVel(i);
        vector g = llDetectedGrab(i);
        rotation r = llDetectedRot(i);
        llSay(0, what + " rec " + (string)i
            + " key " + (string)llDetectedKey(i)
            + " name " + (string)llDetectedName(i)
            + " owner " + (string)llDetectedOwner(i)
            + " type " + (string)llDetectedType(i)
            + " link " + (string)llDetectedLinkNumber(i)
            + " pos " + (string)p
            + " vel " + (string)v
            + " grab " + (string)g
            + " rot " + (string)r);
    }
}

default
{
    state_entry() { llSay(0, "entry"); }
    touch_start(integer count) { detects("touch_start " + (string)count); }
    no_sensor() { detects("no_sensor"); }
    sensor(integer count) { detects("sensor " + (string)count); }
    on_rez(integer start) { detects("on_rez " + (string)start); }
    changed(integer mask) { detects("changed " + (string)mask); }
}
