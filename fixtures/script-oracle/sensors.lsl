default
{
    state_entry()
    {
        llListen(7, "", NULL_KEY, "");
        llSensorRepeat("", NULL_KEY, AGENT, 20.0, PI, 3600.0);
        llSay(0, "armed");
    }
    listen(integer channel, string name, key id, string message)
    {
        if (message == "d:rearm")
        {
            llSensorRepeat("", NULL_KEY, AGENT, 30.0, PI, 3600.0);
            llSay(0, "rearmed");
        }
        else if (message == "d:rate0")
        {
            llSensorRepeat("", NULL_KEY, AGENT, 20.0, PI, 0.0);
            llSay(0, "rate0");
        }
        else if (message == "d:hit")
        {
            llSensorRepeat("", NULL_KEY, AGENT, 20.0, PI, 2.0);
            llSay(0, "hit-armed");
        }
        else if (message == "d:miss")
        {
            llSensorRepeat("", NULL_KEY, AGENT, 2.0, PI, 2.0);
            llSay(0, "miss-armed");
        }
    }
    sensor(integer number)
    {
        llSay(0, "sensor " + (string)number);
        integer i;
        for (i = 0; i < number; i++)
            llSay(0, "detect " + (string)i + " " + llDetectedKey(i) + " " + llDetectedName(i) + " " + (string)llDetectedType(i));
        llSensorRemove();
        llSay(0, "removed");
    }
    no_sensor()
    {
        llSay(0, "no_sensor");
        llSensorRemove();
        llSay(0, "removed");
    }
}
